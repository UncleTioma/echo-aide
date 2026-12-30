//! Win32 tray host: hidden `Shell_TrayWnd` window, Explorer forwarding, DPI coordinate
//! translation, and click delivery.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use echo_core::screen_side::Rect;
use windows::core::{w, Error, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
use windows::Win32::Storage::Packaging::Appx::GetPackageFamilyName;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{
    GetAwarenessFromDpiAwarenessContext, GetDpiForMonitor, GetWindowDpiAwarenessContext,
    PhysicalToLogicalPointForPerMonitorDPI, DPI_AWARENESS_UNAWARE, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Shell::{SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, FindWindowExW, GetDesktopWindow, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId,
    IsHungAppWindow, KillTimer, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
    SendMessageTimeoutW, SendNotifyMessageW, SetTimer, SetWindowLongPtrW, SetWindowPos, TranslateMessage, ASFW_ANY,
    CREATESTRUCTW, EVENT_OBJECT_REORDER, EVENT_SYSTEM_FOREGROUND, GWLP_USERDATA, HICON, HWND_BROADCAST, HWND_TOPMOST,
    MSG, MSGFLT_ALLOW, SMTO_ABORTIFHUNG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WINEVENT_OUTOFCONTEXT, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_COPYDATA, WM_DESTROY, WM_NCCREATE, WM_NCDESTROY, WM_SYSCOMMAND, WM_TIMER, WM_USER,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::icons::bitmap::from_hicon;
use crate::icons::IconBitmap;

use super::clicks::{self, Click, ClickMemory, IconId};
use super::find;
use super::missing::{Asker, Running};
use super::popups;
use super::protocol::{
    build_click_messages, pack_xy, parse_icon_rect_query, parse_notify_data, NotifyOp, TrayClick, APPBAR_BLOCK,
    APPBAR_DATA_SIZE, APPBAR_OWNER, COPYDATA_APPBAR, COPYDATA_ICON_POS, COPYDATA_NOTIFY, NIF_MESSAGE,
};
use super::snapshot::{OwnedHicon, Recorded, SnapshotCache};
use super::state::{AnchorState, TrayBus, TrayEvent, TrayIcon, TrayPlatform, TrayState};
use super::{TrayConfig, TrayError};

const ERROR_CLASS_ALREADY_EXISTS_CODE: u32 = 1410;
const FORWARD_TIMEOUT_MS: u32 = 3000;
const NOTIFY_DEBOUNCE_MS: u32 = 120;
const CLEANUP_INTERVAL_MS: u32 = 5000;
const RELAY_DELAY_MS: u32 = 400;
const RETRY_RAISE_MS: u32 = 1500;
const RELAY_COOLDOWN: Duration = Duration::from_secs(3);

const TIMER_NOTIFY: usize = 1;
const TIMER_CLEANUP: usize = 2;
const TIMER_RELAY: usize = 3;
const TIMER_RAISE: usize = 4;
const TIMER_KEEP: usize = 5;
const TIMER_CHECK: usize = 6;
const TIMER_REMEMBER: usize = 7;
/// A program names its version right after the icon, and several start at once.
const REMEMBER_MS: u32 = 1000;
/// Explorer may have gone first in z-order; one check this long after the event.
const KEEP_DELAY_MS: u32 = 300;
/// Ours had to be put back in front, so an icon may have gone past it: look this long after.
const RECHECK_MS: u32 = 1000;
/// The class of Echo's own icon window, the only one of ours that is asked for an icon.
const OWN_ICON_CLASS: &str = "Echo.TrayIcon";
/// Posted by `TrayHost::refresh`.
const WM_REFRESH: u32 = WM_APP + 1;
/// Posted at the end of a search at Explorer: whether icons were added, whether to search again.
const WM_FOUND: u32 = WM_APP + 2;
/// Searches in a row that Explorer may leave without an answer.
const MAX_RETRIES: u8 = 5;

thread_local! {
    /// The tray window of this thread and whether its z-order check is armed.
    static KEEP: Cell<(isize, bool)> = const { Cell::new((0, false)) };
    /// Our own `TaskbarCreated` is on its way out: it reaches this thread's window inside the call.
    static BROADCASTING: Cell<bool> = const { Cell::new(false) };
}

/// Times that tests shorten.
#[derive(Clone)]
pub(crate) struct Tuning {
    /// After start-up, how long the programs get to send their icons before the first look.
    pub settle: Duration,
    pub ask_gap: Duration,
    /// Exe paths and icons taken for known besides those Windows has on record.
    pub known: Vec<(String, Vec<Recorded>)>,
}

impl Default for Tuning {
    fn default() -> Self {
        Self { settle: Duration::from_secs(6), ask_gap: Duration::from_secs(20), known: Vec::new() }
    }
}

/// Z-order or foreground changed somewhere: programs find the tray by class name, so ours
/// has to stay the first `Shell_TrayWnd`. The first event of a burst checks at once, the rest
/// arm a one-shot timer.
unsafe extern "system" fn on_order_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    // SAFETY: plain handle query.
    if event == EVENT_OBJECT_REORDER && hwnd != unsafe { GetDesktopWindow() } {
        return;
    }
    let (own, armed) = KEEP.get();
    if own != 0 && !armed {
        KEEP.set((own, true));
        keep_first(HWND(own as *mut c_void));
        // SAFETY: one-shot timer on the window of this thread.
        unsafe {
            SetTimer(Some(HWND(own as *mut c_void)), TIMER_KEEP, KEEP_DELAY_MS, None);
        }
    }
}

fn watch_order() -> Vec<HWINEVENTHOOK> {
    [EVENT_SYSTEM_FOREGROUND, EVENT_OBJECT_REORDER]
        .into_iter()
        .map(|event| {
            // SAFETY: out-of-context hook; the callback runs on this thread's message loop.
            unsafe { SetWinEventHook(event, event, None, Some(on_order_event), 0, 0, WINEVENT_OUTOFCONTEXT) }
        })
        .filter(|hook| !hook.is_invalid())
        .collect()
}

/// A picture without a single visible pixel is as good as none.
fn visible(bmp: &IconBitmap) -> bool {
    bmp.bgra.as_chunks::<4>().0.iter().any(|p| p[3] != 0)
}

pub(crate) struct Win32Platform {
    owned_icons: HashMap<String, OwnedHicon>,
    snapshots: Mutex<SnapshotCache>,
}

impl Win32Platform {
    pub(crate) fn new() -> Self {
        Self { owned_icons: HashMap::new(), snapshots: Mutex::new(SnapshotCache::default()) }
    }
}

impl TrayPlatform for Win32Platform {
    fn process_info(&self, hwnd: isize) -> (u32, String) {
        if hwnd == 0 {
            return (0, String::new());
        }
        let pid = crate::windows::info::window_pid(hwnd as u64);
        let exe = crate::windows::info::process_image_path(pid).unwrap_or_default();
        (pid, exe)
    }

    fn file_description(&self, exe: &str) -> String {
        if exe.is_empty() {
            return String::new();
        }
        crate::windows::info::file_description(exe)
    }

    fn copy_icon(&mut self, key: &str, raw_hicon: isize) -> Option<Arc<IconBitmap>> {
        if raw_hicon == 0 {
            self.owned_icons.remove(key);
            return None;
        }
        if let Some(owned) = OwnedHicon::copy_from(raw_hicon) {
            let bmp = owned.to_bitmap().filter(visible).map(Arc::new);
            self.owned_icons.insert(key.to_string(), owned);
            return bmp;
        }
        self.owned_icons.remove(key);
        from_hicon(HICON(raw_hicon as *mut c_void)).filter(visible).map(Arc::new)
    }

    fn drop_icon(&mut self, key: &str) {
        self.owned_icons.remove(key);
    }

    fn snapshot_icon(&self, exe: &str) -> Option<Arc<IconBitmap>> {
        self.snapshots.lock().ok()?.get(exe)
    }

    fn is_window(&self, hwnd: isize) -> bool {
        hwnd != 0 && crate::windows::actions::exists(hwnd as u64)
    }
}

pub(crate) struct TrayInner {
    pub(crate) state: TrayState,
    pub(crate) platform: Win32Platform,
    pub(crate) anchor: AnchorState,
    pub(crate) fallback_override: Option<Rect>,
    pub(crate) packaged: HashMap<u32, bool>,
    pub(crate) bus: TrayBus,
    pub(crate) last_click: Option<Instant>,
    /// Running programs that Explorer has no icon of, written to the log once; lower case.
    pub(crate) absent: HashSet<String>,
}

pub(crate) struct TrayShared {
    pub(crate) inner: Mutex<TrayInner>,
    pub(crate) hwnd: AtomicIsize,
    pub(crate) config: TrayConfig,
    pub(crate) popups: popups::Shared,
    tuning: Tuning,
    clicks: Mutex<ClickMemory>,
    /// Held while the file is written, so the last one written is the newest.
    writing: Mutex<()>,
    /// A search at Explorer is on its way.
    pub(crate) finding: AtomicBool,
}

impl TrayShared {
    pub(crate) fn new(config: TrayConfig, tuning: Tuning) -> Self {
        Self {
            inner: Mutex::new(TrayInner {
                state: TrayState::new(),
                platform: Win32Platform::new(),
                anchor: AnchorState::default(),
                fallback_override: None,
                packaged: HashMap::new(),
                bus: TrayBus::default(),
                last_click: None,
                absent: HashSet::new(),
            }),
            hwnd: AtomicIsize::new(0),
            config,
            popups: Default::default(),
            tuning,
            clicks: Default::default(),
            writing: Mutex::new(()),
            finding: AtomicBool::new(false),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, TrayInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn clicks(&self) -> MutexGuard<'_, ClickMemory> {
        self.clicks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The recorded icons of a program and whether Windows has a picture of it.
    pub(crate) fn records(&self, inner: &TrayInner, exe: &str) -> (Vec<Recorded>, bool) {
        let mut snapshots = inner.platform.snapshots.lock().unwrap_or_else(|e| e.into_inner());
        let known = self.tuning.known.iter().filter(|k| k.0.eq_ignore_ascii_case(exe)).flat_map(|k| k.1.clone());
        (known.chain(snapshots.records(exe)).collect(), snapshots.get(exe).is_some())
    }

    fn save_clicks(self: &Arc<Self>) {
        let shared = self.clone();
        let spawned = std::thread::Builder::new().name("echo-tray-clicks".into()).spawn(move || {
            let _one = shared.writing.lock().unwrap_or_else(|e| e.into_inner());
            let Some((file, text)) = shared.clicks().contents() else { return };
            if let Err(e) = clicks::write(&file, &text) {
                crate::warn!("tray: clicks not saved: {e}");
            }
        });
        if let Err(e) = spawned {
            crate::warn!("tray: clicks not saved: {e}");
        }
    }

    pub(crate) fn icons(&self) -> Vec<TrayIcon> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let TrayInner { state, platform, .. } = &mut *guard;
        state.icons(platform)
    }

    pub(crate) fn subscribe(&self) -> mpsc::Receiver<TrayEvent> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.bus.subscribe()
    }

    pub(crate) fn click(&self, id: &str, from_phys: Rect, click: TrayClick) -> Result<(), TrayError> {
        let (hwnd, uid, callback, version, pid) = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = guard.state.entry(id) else {
                return Err(TrayError::IconGone);
            };
            (entry.hwnd, entry.uid, entry.callback, entry.version, entry.pid)
        };

        if hwnd == 0 || !crate::windows::actions::exists(hwnd as u64) {
            let changed = {
                let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
                let TrayInner { state, platform, .. } = &mut *guard;
                state.remove_one(id, platform)
            };
            if changed {
                self.emit_now();
            }
            return Err(TrayError::IconGone);
        }
        let target = HWND(hwnd as *mut c_void);
        // Explorer has the icon, but nobody knows what the program wants to hear.
        // SAFETY: plain query.
        if callback == 0 || unsafe { IsHungAppWindow(target) }.as_bool() {
            return Err(TrayError::NotResponding);
        }
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).anchor.set(from_phys, Instant::now());
        // SAFETY: plain query.
        let ours = pid == unsafe { GetCurrentProcessId() };
        // Of Echo itself only the menu counts: its chat and settings are not popups of an icon.
        let pid = if ours { 0 } else { pid };
        let before = popups::before(pid);

        // SAFETY: allows the tray icon owner to open its menu or window in the foreground.
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }

        let center = ((from_phys.left + from_phys.right) / 2, (from_phys.top + from_phys.bottom) / 2);
        let scale = self.scale_at(center);
        let (x, y) = to_app_logical_point(target, center, scale);
        // SAFETY: plain queries.
        let same_thread = unsafe { GetWindowThreadProcessId(target, None) == GetCurrentThreadId() };
        for m in build_click_messages(uid, version, x, y, click) {
            let (wp, lp) = (WPARAM(m.wparam), LPARAM(m.lparam));
            // SAFETY: asynchronous delivery to the owning window; target does not block us.
            unsafe {
                if same_thread {
                    // Echo's own icon: sending would open its menu right here, inside this call.
                    PostMessageW(Some(target), callback, wp, lp)
                } else {
                    SendNotifyMessageW(target, callback, wp, lp)
                }
                .map_err(TrayError::SendFailed)?;
            }
        }
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).last_click = Some(Instant::now());
        let wake = self.config.wake_uiloop;
        popups::watch(&self.popups, pid, before, move || {
            if wake {
                crate::uiloop::post(crate::uiloop::Event::WorkerReady);
            }
        });
        Ok(())
    }

    fn scale_at(&self, pt: (i32, i32)) -> f64 {
        if let Some(cb) = &self.config.scale {
            let s = cb();
            if s > 0.0 {
                return s;
            }
        }
        dpi_scale_at(pt.0, pt.1)
    }

    fn emit_now(&self) {
        {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let TrayInner { state, platform, bus, .. } = &mut *guard;
            let list = state.icons(platform);
            bus.emit(list);
        }
        if self.config.wake_uiloop {
            crate::uiloop::post(crate::uiloop::Event::WorkerReady);
        }
    }
}

struct WindowCtx {
    shared: Arc<TrayShared>,
    created_msg: u32,
    /// Explorer's tray window as last seen; another one means Explorer restarted.
    explorer: Option<HWND>,
    asker: Asker,
    /// The first look after start-up is over.
    settled: bool,
    /// Skipped icons already written to the log.
    told: HashSet<(String, &'static str)>,
    last_relay: Instant,
    notify_armed: bool,
    cleanup_armed: bool,
    remember_armed: bool,
    /// Searches in a row that Explorer did not answer.
    retries: u8,
    created_flag: Arc<AtomicBool>,
}

struct DoneGuard(mpsc::Sender<()>);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

pub(crate) fn run_tray_thread(
    shared: Arc<TrayShared>,
    ready: mpsc::Sender<Result<isize, TrayError>>,
    done: mpsc::Sender<()>,
) {
    let _done_guard = DoneGuard(done);
    *shared.clicks() = ClickMemory::load(shared.config.clicks_file.clone());
    let created_flag = Arc::new(AtomicBool::new(false));
    let ctx_ptr = Box::into_raw(Box::new(WindowCtx {
        shared: shared.clone(),
        created_msg: 0,
        explorer: None,
        asker: Asker::new(shared.tuning.settle, shared.tuning.ask_gap),
        settled: false,
        told: HashSet::new(),
        last_relay: Instant::now(),
        notify_armed: false,
        cleanup_armed: false,
        remember_armed: false,
        retries: 0,
        created_flag: created_flag.clone(),
    }));

    let hwnd = match create_tray_window(ctx_ptr) {
        Ok(h) => h,
        Err(e) => {
            if !created_flag.load(Ordering::Acquire) {
                // SAFETY: `WM_NCCREATE` never ran, so `ctx_ptr` was not handed to the window.
                drop(unsafe { Box::from_raw(ctx_ptr) });
            }
            let _ = ready.send(Err(e));
            return;
        }
    };

    shared.hwnd.store(hwnd.0 as isize, Ordering::Release);
    // SAFETY: allow elevated apps to deliver `WM_COPYDATA` to our tray window.
    unsafe {
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None);
    }
    // SAFETY: registers a system-wide broadcast message by static name.
    let created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    // SAFETY: as above, for the message of a restarted Explorer when we run elevated.
    unsafe {
        let _ = ChangeWindowMessageFilterEx(hwnd, created_msg, MSGFLT_ALLOW, None);
    }
    raise_above_explorer(hwnd);
    // SAFETY: `ctx_ptr` belongs to this window on this thread until `WM_NCDESTROY`; no message
    // is handled while the reference lives.
    unsafe {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowCtx;
        if let Some(ctx) = p.as_mut() {
            ctx.created_msg = created_msg;
            ctx.explorer = find_explorer_tray(hwnd);
        }
    }
    ask_everyone(created_msg);
    arm(hwnd, TIMER_CHECK, shared.tuning.settle.as_millis() as u32);

    let _ = ready.send(Ok(hwnd.0 as isize));
    KEEP.set((hwnd.0 as isize, false));
    let hooks = watch_order();

    let mut msg = MSG::default();
    // SAFETY: standard Win32 message loop for the hidden `Shell_TrayWnd` window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    KEEP.set((0, false));
    for hook in hooks {
        // SAFETY: hooks set on this thread above.
        unsafe {
            let _ = UnhookWinEvent(hook);
        }
    }
    shared.hwnd.store(0, Ordering::Release);
}

pub(crate) fn post_refresh(hwnd: isize) {
    if hwnd != 0 {
        // SAFETY: posts to our own window; invalid handles just fail.
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_REFRESH, WPARAM(0), LPARAM(0));
        }
    }
}

pub(crate) fn post_found(hwnd: isize, found: bool, again: bool) {
    if hwnd != 0 {
        // SAFETY: posts to our own window; invalid handles just fail.
        unsafe {
            let (wp, lp) = (WPARAM(found.into()), LPARAM(again.into()));
            let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_FOUND, wp, lp);
        }
    }
}

pub(crate) fn post_close(hwnd: isize) {
    if hwnd != 0 {
        // SAFETY: posts `WM_CLOSE` to our own window; invalid handles just fail.
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut c_void)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn create_tray_window(ctx_ptr: *mut WindowCtx) -> Result<HWND, TrayError> {
    // SAFETY: class name is a static string; `ctx_ptr` outlives `CreateWindowExW`.
    unsafe {
        let hinst = GetModuleHandleW(None).map_err(TrayError::CreateWindow)?;
        let class = w!("Shell_TrayWnd");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            let err = Error::from_thread();
            if err.code() != HRESULT::from_win32(ERROR_CLASS_ALREADY_EXISTS_CODE) {
                return Err(TrayError::CreateWindow(err));
            }
        }
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            Some(ctx_ptr as *const c_void),
        )
        .map_err(TrayError::CreateWindow)
    }
}

unsafe extern "system" fn tray_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            if lp.0 != 0 {
                // SAFETY: for `WM_NCCREATE`, `lParam` points to `CREATESTRUCTW`.
                let cs = unsafe { &*(lp.0 as *const CREATESTRUCTW) };
                let ctx_ptr = cs.lpCreateParams as *mut WindowCtx;
                if !ctx_ptr.is_null() {
                    // SAFETY: `ctx_ptr` came from `Box::into_raw` in `run_tray_thread`.
                    unsafe {
                        (*ctx_ptr).created_flag.store(true, Ordering::Release);
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);
                    }
                }
            }
        }
        WM_NCDESTROY => {
            // SAFETY: take back the `Box<WindowCtx>` once and clear `GWLP_USERDATA`.
            let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut WindowCtx;
            if !p.is_null() {
                // SAFETY: allocated by `Box::into_raw` in `run_tray_thread`.
                drop(unsafe { Box::from_raw(p) });
            }
        }
        WM_CLOSE => {
            // SAFETY: our own window on its owning thread.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            // SAFETY: stops timers and ends this thread's message loop.
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_NOTIFY);
                let _ = KillTimer(Some(hwnd), TIMER_CLEANUP);
                let _ = KillTimer(Some(hwnd), TIMER_RELAY);
                let _ = KillTimer(Some(hwnd), TIMER_RAISE);
                let _ = KillTimer(Some(hwnd), TIMER_KEEP);
                let _ = KillTimer(Some(hwnd), TIMER_CHECK);
                let _ = KillTimer(Some(hwnd), TIMER_REMEMBER);
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        _ => {
            let handled = catch_unwind(AssertUnwindSafe(|| handle_message(hwnd, msg, wp, lp)));
            if let Ok(Some(res)) = handled {
                return res;
            }
        }
    }
    // SAFETY: default Win32 message handling.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Runs `f` with the window's state. `f` must not send messages: waiting for an answer lets
/// other messages in, which need the state too.
fn with_ctx<R>(hwnd: HWND, f: impl FnOnce(&mut WindowCtx) -> R) -> Option<R> {
    // SAFETY: `GWLP_USERDATA` holds `WindowCtx` between `WM_NCCREATE` and `WM_NCDESTROY`, only
    // this thread touches it, and `f` does not come back here (see above).
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowCtx).as_mut() }.map(f)
}

fn arm(hwnd: HWND, timer: usize, ms: u32) {
    // SAFETY: timer on our own window; setting it again only restarts it.
    unsafe {
        SetTimer(Some(hwnd), timer, ms, None);
    }
}

fn disarm(hwnd: HWND, timer: usize) {
    // SAFETY: our own timer.
    unsafe {
        let _ = KillTimer(Some(hwnd), timer);
    }
}

/// Asks every program to send its icons again. Only at start-up and after Explorer restarted.
fn ask_everyone(created_msg: u32) {
    if created_msg == 0 {
        return;
    }
    BROADCASTING.set(true);
    // SAFETY: asks running programs to re-register their tray icons.
    unsafe {
        let _ = SendNotifyMessageW(HWND_BROADCAST, created_msg, WPARAM(0), LPARAM(0));
    }
    BROADCASTING.set(false);
}

fn handle_message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_COPYDATA => return Some(handle_copydata(hwnd, wp, lp)),
        WM_TIMER => {
            on_timer(hwnd, wp.0);
            return Some(LRESULT(0));
        }
        WM_REFRESH => {
            keep_first(hwnd);
            look_for_missing(hwnd);
            return Some(LRESULT(0));
        }
        WM_FOUND => {
            with_ctx(hwnd, |ctx| {
                if wp.0 != 0 {
                    schedule_notify(ctx, hwnd);
                    arm_cleanup(ctx, hwnd);
                }
                ctx.retries = if lp.0 != 0 { ctx.retries.saturating_add(1) } else { 0 };
                if (1..=MAX_RETRIES).contains(&ctx.retries) {
                    arm(hwnd, TIMER_CHECK, ctx.shared.tuning.settle.as_millis() as u32);
                }
            });
            return Some(LRESULT(0));
        }
        WM_COMMAND | WM_SYSCOMMAND => {}
        _ if (WM_USER..WM_APP).contains(&msg) => {}
        _ => {
            if msg == 0 || with_ctx(hwnd, |ctx| ctx.created_msg) != Some(msg) {
                return None;
            }
            if !BROADCASTING.get() {
                explorer_restarted(hwnd);
            }
            return Some(LRESULT(0));
        }
    }
    Some(forward_to_explorer(hwnd, msg, wp, lp).unwrap_or(LRESULT(0)))
}

/// `TaskbarCreated` that is not ours: from Explorer, or from another Echo beside this one. The
/// pause keeps two Echos from answering each other for ever; a new Explorer never waits for it.
fn explorer_restarted(hwnd: HWND) {
    let explorer = find_explorer_tray(hwnd);
    let relay = with_ctx(hwnd, |ctx| {
        let new = explorer != ctx.explorer;
        ctx.explorer = explorer;
        let relay = new || ctx.last_relay.elapsed() > RELAY_COOLDOWN;
        if relay {
            ctx.last_relay = Instant::now();
        }
        relay
    });
    if relay == Some(true) {
        raise_above_explorer(hwnd);
        // What was sent before that went to Explorer's new tray: everybody is asked once more.
        arm(hwnd, TIMER_RELAY, RELAY_DELAY_MS);
        arm(hwnd, TIMER_RAISE, RETRY_RAISE_MS);
    }
}

fn on_timer(hwnd: HWND, timer: usize) {
    if timer != TIMER_CLEANUP {
        disarm(hwnd, timer);
    }
    match timer {
        TIMER_NOTIFY => {
            let shared = with_ctx(hwnd, |ctx| {
                ctx.notify_armed = false;
                if ctx.settled {
                    tell_skipped(ctx);
                }
                ctx.shared.clone()
            });
            if let Some(shared) = shared {
                shared.emit_now();
            }
        }
        TIMER_CLEANUP => {
            // A slow second look at the order, for a change that no event told of.
            keep_first(hwnd);
            with_ctx(hwnd, |ctx| {
                let (changed, empty, lost) = {
                    let mut guard = ctx.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let TrayInner { state, platform, .. } = &mut *guard;
                    let lost = state.lost_recovered(platform);
                    let changed = state.drop_dead(platform);
                    (changed, state.is_empty(), lost)
                };
                if lost {
                    arm(hwnd, TIMER_CHECK, RECHECK_MS);
                }
                if empty {
                    ctx.cleanup_armed = false;
                    disarm(hwnd, TIMER_CLEANUP);
                }
                if changed {
                    schedule_notify(ctx, hwnd);
                }
            });
        }
        TIMER_RELAY => {
            raise_above_explorer(hwnd);
            let created = with_ctx(hwnd, |ctx| {
                ctx.asker.reset();
                ctx.created_msg
            });
            ask_everyone(created.unwrap_or(0));
            let settle = with_ctx(hwnd, |ctx| ctx.shared.tuning.settle.as_millis() as u32);
            arm(hwnd, TIMER_CHECK, settle.unwrap_or(RECHECK_MS));
        }
        TIMER_RAISE => {
            keep_first(hwnd);
        }
        TIMER_KEEP => {
            KEEP.set((hwnd.0 as isize, false));
            keep_first(hwnd);
        }
        TIMER_CHECK => look_for_missing(hwnd),
        TIMER_REMEMBER => {
            with_ctx(hwnd, |ctx| {
                ctx.remember_armed = false;
                remember_clicks(&ctx.shared);
            });
        }
        _ => {}
    }
}

/// Our window back in front of Explorer's; if it was not, an icon may have gone past it.
fn keep_first(hwnd: HWND) {
    if raise_above_explorer(hwnd) {
        crate::debug!("tray: put back in front of Explorer's");
        // The first look comes by itself, once everybody had time to answer the broadcast.
        if with_ctx(hwnd, |ctx| ctx.settled) == Some(true) {
            arm(hwnd, TIMER_CHECK, RECHECK_MS);
        }
    }
}

/// Programs known for a tray icon that run without one here are asked for it, each on its own,
/// and Explorer about them.
fn look_for_missing(hwnd: HWND) {
    // SAFETY: plain query.
    let me = unsafe { GetCurrentProcessId() };
    let shell = crate::taskbar::explorer::explorer_pid();
    let mut windows: Vec<(u32, u64)> = Vec::new();
    for w in crate::windows::info::enum_top_level() {
        let pid = crate::windows::info::window_pid(w);
        // Of our own windows only the icon's: the others take the message for a new Explorer.
        if pid != 0 && pid != shell && (pid != me || crate::windows::info::class_name(w) == OWN_ICON_CLASS) {
            windows.push((pid, w));
        }
    }
    let pids: HashSet<u32> = windows.iter().map(|w| w.0).collect();
    let now = crate::windows::now_ms();
    let running: Vec<Running> = pids
        .into_iter()
        .filter_map(|pid| {
            let exe = crate::windows::info::process_image_path(pid)?;
            let age = Duration::from_millis(now.saturating_sub(crate::windows::info::started_ms(pid)));
            Some(Running { pid, exe, age })
        })
        .collect();
    let Some((plan, created, settle)) = with_ctx(hwnd, |ctx| {
        let guard = ctx.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        let known = &ctx.shared.tuning.known;
        let mut snapshots = guard.platform.snapshots.lock().unwrap_or_else(|e| e.into_inner());
        let lacks = |r: &Running| {
            !guard.state.has_icon_of(&r.exe)
                && (r.pid == me || known.iter().any(|k| k.0.eq_ignore_ascii_case(&r.exe)) || snapshots.recorded(&r.exe))
        };
        let plan = ctx.asker.plan(&running, lacks, Instant::now());
        drop(snapshots);
        drop(guard);
        if !std::mem::replace(&mut ctx.settled, true) {
            let shown = ctx.shared.icons().len();
            let received = ctx.shared.inner.lock().unwrap_or_else(|e| e.into_inner()).state.len();
            crate::info!("tray: {received} icons received after start-up, {shown} shown");
        }
        tell_skipped(ctx);
        (plan, ctx.created_msg, ctx.shared.tuning.settle)
    }) else {
        return;
    };
    for r in running.iter().filter(|r| plan.ask.contains(&r.pid)) {
        crate::info!("tray: no icon from {}, asking it again", file_name(&r.exe));
        for (_, w) in windows.iter().filter(|w| w.0 == r.pid) {
            // SAFETY: posts nothing but the shell's own message; a dead window just fails.
            unsafe {
                let _ = SendNotifyMessageW(HWND(*w as usize as *mut c_void), created, WPARAM(0), LPARAM(0));
            }
        }
    }
    let mut programs: Vec<find::Program> = Vec::new();
    // Echo's own icon answers.
    for r in running.iter().filter(|r| r.pid != me && plan.lack.contains(&r.pid)) {
        match programs.iter_mut().find(|p| p.exe.eq_ignore_ascii_case(&r.exe)) {
            Some(p) => {
                p.pids.insert(r.pid);
            }
            None => programs.push(find::Program { exe: r.exe.clone(), pids: HashSet::from([r.pid]) }),
        }
    }
    let shared = with_ctx(hwnd, |ctx| ctx.shared.clone());
    let started = programs.is_empty() || shared.is_none_or(|s| find::start(&s, programs, !plan.ask.is_empty()));
    if !started {
        arm(hwnd, TIMER_CHECK, RECHECK_MS);
    } else if plan.later {
        arm(hwnd, TIMER_CHECK, settle.as_millis() as u32);
    }
}

pub(super) fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Writes down which icons are not shown and why, each once.
fn tell_skipped(ctx: &mut WindowCtx) {
    let skipped = {
        let guard = ctx.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.state.skipped(&guard.platform)
    };
    for (key, exe, why) in skipped {
        if ctx.told.insert((key, why)) {
            crate::info!("tray: icon of {} is not shown: {why}", file_name(&exe));
        }
    }
}

/// Keeps what the programs said of their clicks for the next run.
fn remember_clicks(shared: &Arc<TrayShared>) {
    let mut seen: Vec<(Click, isize)> = shared
        .lock()
        .state
        .added()
        .map(|e| {
            let (exe, id) = (e.exe.to_lowercase(), e.id());
            let click = Click { exe, id, callback: e.callback, version: e.version, uid: e.uid, class: String::new() };
            (click, e.hwnd)
        })
        .collect();
    for (click, hwnd) in seen.iter_mut().filter(|c| matches!(c.0.id, IconId::Guid(_))) {
        let class = crate::windows::info::class_name(*hwnd as u64);
        if !class.contains(char::is_control) {
            click.class = class;
        }
    }
    if shared.clicks().note(seen.into_iter().map(|c| c.0).collect()) {
        shared.save_clicks();
    }
}

fn arm_cleanup(ctx: &mut WindowCtx, hwnd: HWND) {
    if !ctx.cleanup_armed {
        ctx.cleanup_armed = true;
        arm(hwnd, TIMER_CLEANUP, CLEANUP_INTERVAL_MS);
    }
}

fn schedule_notify(ctx: &mut WindowCtx, hwnd: HWND) {
    if !ctx.notify_armed {
        ctx.notify_armed = true;
        arm(hwnd, TIMER_NOTIFY, NOTIFY_DEBOUNCE_MS);
    }
}

fn handle_copydata(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if lp.0 == 0 {
        return LRESULT(0);
    }
    // SAFETY: during `WM_COPYDATA`, `lParam` points to a valid `COPYDATASTRUCT`.
    let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
    let bytes: &[u8] = if cds.lpData.is_null() || cds.cbData == 0 {
        &[]
    } else {
        // SAFETY: `lpData` points to `cbData` readable bytes for the duration of `WM_COPYDATA`.
        unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }
    };

    match cds.dwData {
        COPYDATA_NOTIFY => {
            if let Some(parsed) = parse_notify_data(bytes) {
                with_ctx(hwnd, |ctx| {
                    let (changed, has_entries) = {
                        let mut guard = ctx.shared.inner.lock().unwrap_or_else(|e| e.into_inner());
                        let TrayInner { state, platform, .. } = &mut *guard;
                        let changed = state.apply(&parsed, platform);
                        (changed, !state.is_empty())
                    };
                    if changed {
                        schedule_notify(ctx, hwnd);
                    }
                    if has_entries {
                        arm_cleanup(ctx, hwnd);
                    }
                    let told = parsed.flags & NIF_MESSAGE != 0 || parsed.op == NotifyOp::SetVersion;
                    if told && !ctx.remember_armed {
                        ctx.remember_armed = true;
                        arm(hwnd, TIMER_REMEMBER, REMEMBER_MS);
                    }
                });
            }
        }
        COPYDATA_ICON_POS => {
            let shared = with_ctx(hwnd, |ctx| ctx.shared.clone());
            if let Some(pos) = shared.and_then(|s| answer_icon_pos(&s, bytes)) {
                return LRESULT(pos as isize);
            }
        }
        COPYDATA_APPBAR => {
            if let Some(res) = forward_own_appbar(hwnd, wp, bytes) {
                return res;
            }
        }
        _ => {}
    }

    if let Some(res) = forward_to_explorer(hwnd, WM_COPYDATA, wp, lp) {
        return res;
    }
    // Explorer is missing or restarting: tell the sender `NIM_*` succeeded so it keeps its icon.
    if cds.dwData == COPYDATA_NOTIFY && find_explorer_tray(hwnd).is_none() {
        return LRESULT(1);
    }
    LRESULT(0)
}

/// The shell makes the block for an app bar answer for the process of the first `Shell_TrayWnd`,
/// us. A block another program makes is a handle in our process, which Explorer can open from the
/// payload as it is. For a call of our own it is plain memory of ours: that one gets a second
/// block, made for Explorer, and the answer is copied back. `None`: hand the message on unchanged.
fn forward_own_appbar(own: HWND, wp: WPARAM, bytes: &[u8]) -> Option<LRESULT> {
    let block = u64::from_le_bytes(bytes.get(APPBAR_BLOCK)?.try_into().ok()?);
    let caller = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
    // SAFETY: plain query.
    let me = unsafe { GetCurrentProcessId() };
    // Handles are small numbers.
    if block <= u64::from(u32::MAX) || crate::windows::info::window_pid(u64::from(caller)) != me {
        return None;
    }
    let explorer = crate::windows::info::window_pid(crate::windows::info::id_of(find_explorer_tray(own)?));
    let ours = HANDLE(block as usize as *mut c_void);
    // SAFETY: `ours` is the block `SHAppBarMessage` made in this process and waits on; both blocks
    // hold `APPBAR_DATA_SIZE` bytes, and each lock is undone before the block is freed.
    unsafe {
        let data = SHLockShared(ours, me);
        if data.is_null() {
            return None;
        }
        let theirs = SHAllocShared(Some(data), APPBAR_DATA_SIZE as u32, explorer);
        if theirs.is_invalid() {
            let _ = SHUnlockShared(data);
            return None;
        }
        let mut copy = bytes.to_vec();
        copy[APPBAR_BLOCK].copy_from_slice(&(theirs.0 as usize as u64).to_le_bytes());
        copy[APPBAR_OWNER].copy_from_slice(&explorer.to_le_bytes());
        let cds =
            COPYDATASTRUCT { dwData: COPYDATA_APPBAR, cbData: copy.len() as u32, lpData: copy.as_mut_ptr().cast() };
        let res = forward_to_explorer(own, WM_COPYDATA, wp, LPARAM(&cds as *const COPYDATASTRUCT as isize));
        let answer = SHLockShared(theirs, explorer);
        if !answer.is_null() {
            std::ptr::copy_nonoverlapping(answer.cast::<u8>(), data.cast::<u8>(), APPBAR_DATA_SIZE);
            let _ = SHUnlockShared(answer);
        }
        let _ = SHFreeShared(theirs, explorer);
        let _ = SHUnlockShared(data);
        Some(res.unwrap_or(LRESULT(0)))
    }
}

fn answer_icon_pos(shared: &TrayShared, bytes: &[u8]) -> Option<usize> {
    let query = parse_icon_rect_query(bytes)?;
    let fallback = shared.config.fallback_anchor.as_ref().and_then(|f| f());
    let (rect, scale, packaged) = {
        let mut guard = shared.inner.lock().unwrap_or_else(|e| e.into_inner());
        let rect = guard.anchor.current(Instant::now(), guard.fallback_override.or(fallback))?;
        let center = ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
        let scale = shared.scale_at(center);
        let pid = if query.owner_hwnd != 0 { crate::windows::info::window_pid(query.owner_hwnd as u64) } else { 0 };
        let packaged = pid != 0 && is_packaged_pid(pid, &mut guard.packaged);
        (rect, scale, packaged)
    };
    let place = |pt: (i32, i32)| {
        if packaged && scale > 1.0 {
            ((f64::from(pt.0) / scale).round() as i32, (f64::from(pt.1) / scale).round() as i32)
        } else {
            to_app_logical_point(HWND(query.owner_hwnd as *mut c_void), pt, scale)
        }
    };
    let (left, top) = place((rect.left, rect.top));
    let (right, bottom) = place((rect.right, rect.bottom));
    // The shell asks twice: 1 for the corner, 2 for the size, which it adds to the corner.
    let (x, y) = if query.which == 1 { (left, top) } else { (right - left, bottom - top) };
    Some(pack_xy(x, y))
}

pub(super) fn find_first_tray() -> Option<HWND> {
    // SAFETY: static class name string.
    unsafe { FindWindowExW(None, None, w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()
}

pub(super) fn find_explorer_tray(own: HWND) -> Option<HWND> {
    // SAFETY: plain process id query.
    let me = unsafe { GetCurrentProcessId() };
    // Another Echo has such a window too, and two of them must not hand messages back and forth.
    let shell = crate::taskbar::explorer::explorer_pid();
    let mut prev: Option<HWND> = None;
    for _ in 0..64 {
        // SAFETY: static class name; `prev` is `None` or a previously found `Shell_TrayWnd`.
        let Ok(h) = (unsafe { FindWindowExW(None, prev, w!("Shell_TrayWnd"), PCWSTR::null()) }) else {
            break;
        };
        prev = Some(h);
        if h == own {
            continue;
        }
        let mut pid = 0u32;
        // SAFETY: `pid` is a valid out pointer.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid != me && (shell == 0 || pid == shell) {
            return Some(h);
        }
    }
    None
}

/// True when ours was not the first.
fn raise_above_explorer(own: HWND) -> bool {
    let behind = find_first_tray() != Some(own);
    if behind {
        // SAFETY: keeps our hidden `Shell_TrayWnd` first in Z-order above Explorer's tray.
        unsafe {
            let _ = SetWindowPos(own, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    behind
}

fn forward_to_explorer(own: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let explorer = find_explorer_tray(own)?;
    let mut res = 0usize;
    // SAFETY: synchronous forward with timeout; `wp` and `lp` remain valid for the call.
    let ok =
        unsafe { SendMessageTimeoutW(explorer, msg, wp, lp, SMTO_ABORTIFHUNG, FORWARD_TIMEOUT_MS, Some(&mut res)) };
    (ok.0 != 0).then_some(LRESULT(res as isize))
}

fn dpi_scale_at(x: i32, y: i32) -> f64 {
    // SAFETY: standard monitor DPI lookup.
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
            return f64::from(dx) / 96.0;
        }
    }
    1.0
}

fn to_app_logical_point(hwnd: HWND, pt: (i32, i32), fallback_scale: f64) -> (i32, i32) {
    if !hwnd.0.is_null() {
        let mut p = POINT { x: pt.0, y: pt.1 };
        // SAFETY: converts physical screen coordinates to `hwnd`'s logical coordinate space.
        if unsafe { PhysicalToLogicalPointForPerMonitorDPI(Some(hwnd), &mut p) }.as_bool() {
            return (p.x, p.y);
        }
        // SAFETY: plain DPI awareness query on a window handle.
        let awareness = unsafe { GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd)) };
        if awareness == DPI_AWARENESS_UNAWARE && fallback_scale > 1.0 {
            return (
                (f64::from(pt.0) / fallback_scale).round() as i32,
                (f64::from(pt.1) / fallback_scale).round() as i32,
            );
        }
    }
    pt
}

fn is_packaged_pid(pid: u32, cache: &mut HashMap<u32, bool>) -> bool {
    if let Some(&cached) = cache.get(&pid) {
        return cached;
    }
    let mut packaged = false;
    // SAFETY: opens process with limited query rights and closes handle before returning.
    if let Ok(proc_handle) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        let mut buf = [0u16; 80];
        let mut len = buf.len() as u32;
        // SAFETY: buffer and length are valid out params for `GetPackageFamilyName`.
        let r = unsafe { GetPackageFamilyName(proc_handle, &mut len, Some(PWSTR(buf.as_mut_ptr()))) };
        packaged = r == ERROR_SUCCESS || r == ERROR_INSUFFICIENT_BUFFER;
        // SAFETY: closes the handle opened above.
        unsafe {
            let _ = CloseHandle(proc_handle);
        }
    }
    cache.insert(pid, packaged);
    packaged
}
