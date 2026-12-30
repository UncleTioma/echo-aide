//! The window pair of one screen (docs/architecture.md, One screen): a click-through window that only
//! shows the visual tree, and an invisible input window cut to the islands by its region.
//! Window procedures only record events.

use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use echo_core::keyboard_lease::Lease;
use echo_core::screen_side::Rect;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, ScreenToClient, SetWindowRgn, RGN_OR};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, CANDIDATEFORM, CFS_CANDIDATEPOS,
    GCS_COMPSTR, GCS_CURSORPOS, GCS_RESULTSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_SHIFT, RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, UnregisterHotKey, MOD_NOREPEAT, TME_LEAVE,
    TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, RegisterClassExW, RegisterWindowMessageW,
    GetForegroundWindow, GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WM_CHAR, WM_KEYDOWN,
    SetLayeredWindowAttributes, SetPropW, SetWindowPos, ShowWindow, HWND_TOPMOST, IDC_ARROW, LWA_ALPHA,
    MA_NOACTIVATE, SC_MINIMIZE, SPI_SETWORKAREA, SWP_HIDEWINDOW, SWP_NOACTIVATE, SW_SHOWNOACTIVATE, WA_INACTIVE,
    WINDOWPOS, WINDOW_EX_STYLE, WM_ACTIVATE, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_HOTKEY, WM_KILLFOCUS,
    WM_LBUTTONDOWN, CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSLLHOOKSTRUCT, WH_MOUSE_LL,
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_STARTCOMPOSITION, GetPropW, RemovePropW, WM_SYSCOLORCHANGE, WM_SYSCOMMAND, WM_THEMECHANGED, WM_TIMECHANGE,
    WM_WINDOWPOSCHANGING, WM_DESTROY, WM_GETOBJECT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SET_WINDOW_POS_FLAGS, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WM_MOUSEHWHEEL,
};

use crate::appbar;
use crate::focus;
use crate::windows::info;
use crate::uiloop::{post, Event, MouseButton, MouseKind};

const CLASS: PCWSTR = w!("Echo.Overlay");

/// The app's screen reader support: `WM_GETOBJECT` and `WM_DESTROY` of the input window.
type GetObject = fn(HWND, WPARAM, LPARAM) -> Option<LRESULT>;
static UIA: OnceLock<(GetObject, fn(HWND))> = OnceLock::new();

pub fn set_uia(get_object: GetObject, destroyed: fn(HWND)) {
    let _ = UIA.set((get_object, destroyed));
}

const ESCAPE_ID: i32 = 1;

/// Set on an input window that draws the IME's composition itself.
const INLINE_IME: PCWSTR = w!("EchoInlineIme");

/// One step of an inline composition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeText {
    /// `cursor` counts UTF-16 units.
    Update { text: String, cursor: usize },
    Commit(String),
    Cancel,
}

thread_local! {
    static IME: RefCell<Vec<ImeText>> = const { RefCell::new(Vec::new()) };
    /// Where the candidate list goes, client pixels.
    static IME_AT: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    static HIGH_SURROGATE: Cell<Option<u16>> = const { Cell::new(None) };
    /// The window in front when the bar was last clicked: the one the click takes the focus from.
    static CLICKED_FROM: Cell<isize> = const { Cell::new(0) };
}

/// The composition steps behind the `OverlayIme` events.
pub fn take_ime() -> Vec<ImeText> {
    IME.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

fn post_ime(steps: impl IntoIterator<Item = ImeText>) {
    IME.with(|q| q.borrow_mut().extend(steps));
    post(Event::OverlayIme);
}

/// Reads what changed in the composition of `hwnd`.
fn composition(hwnd: HWND, changed: u32) {
    // SAFETY: the context is borrowed from our window and released before returning; the
    // buffer is as large as the length the first call reports.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.0.is_null() {
            return;
        }
        let mut steps = Vec::new();
        for flag in [GCS_RESULTSTR, GCS_COMPSTR] {
            let bytes = ImmGetCompositionStringW(context, flag, None, 0);
            if changed & flag.0 == 0 || !(0..=65536).contains(&bytes) {
                continue;
            }
            let mut buffer = vec![0u16; bytes as usize / 2];
            let read = ImmGetCompositionStringW(context, flag, Some(buffer.as_mut_ptr().cast()), bytes as u32);
            if read < 0 {
                continue;
            }
            buffer.truncate(read as usize / 2);
            let text = String::from_utf16_lossy(&buffer);
            steps.push(if flag == GCS_RESULTSTR {
                ImeText::Commit(text)
            } else {
                let cursor = ImmGetCompositionStringW(context, GCS_CURSORPOS, None, 0).max(0) as usize;
                ImeText::Update { text, cursor }
            });
        }
        if changed == 0 {
            steps.push(ImeText::Cancel);
        }
        let _ = ImmReleaseContext(hwnd, context);
        post_ime(steps);
    }
}

fn place_candidates(hwnd: HWND) {
    let (x, y) = IME_AT.get();
    // SAFETY: context of our window, released right after; the form is a plain struct.
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.0.is_null() {
            return;
        }
        let form = CANDIDATEFORM { dwStyle: CFS_CANDIDATEPOS, ptCurrentPos: POINT { x, y }, ..Default::default() };
        let _ = ImmSetCandidateWindow(context, &form);
        let _ = ImmReleaseContext(hwnd, context);
    }
}
const ORDER_ONLY: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(SWP_NOMOVE.0 | SWP_NOSIZE.0 | SWP_NOACTIVATE.0);

pub struct Overlay {
    show: HWND,
    input: HWND,
    /// Who has the keyboard, and who gets it back.
    lease: Cell<Lease>,
    /// The low-level mouse hook that sees clicks outside an open menu.
    outside_hook: Cell<Option<HHOOK>>,
}

impl Overlay {
    /// Both windows cover `monitor` (physical pixels). The input region starts empty.
    pub fn create(monitor: Rect) -> Result<Overlay> {
        register_class()?;
        let base = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        // Only LAYERED + TRANSPARENT passes clicks through to other processes' windows.
        let show = create_window(base | WS_EX_LAYERED | WS_EX_TRANSPARENT, monitor)?;
        // SAFETY: our own layered window; without attributes a layered window is not shown.
        unsafe { SetLayeredWindowAttributes(show, COLORREF(0), 255, LWA_ALPHA)? };
        // No redirection bitmap and not layered: nothing to see, but hit testing still works.
        let input = create_window(base, monitor)?;
        let overlay = Overlay {
            show,
            input,
            lease: Default::default(),
            outside_hook: Cell::new(None),
        };
        overlay.set_input_region(&[]);
        for hwnd in [show, input] {
            // SAFETY: our own windows. The property tells the shell this is not a fullscreen app.
            unsafe {
                let _ = SetPropW(hwnd, w!("NonRudeHWND"), Some(HANDLE(std::ptr::without_provenance_mut(1))));
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
        }
        Ok(overlay)
    }

    /// Takes Esc while on: the bar never has keyboard focus, so it cannot see the key otherwise.
    pub fn capture_escape(&self, on: bool) {
        // SAFETY: registers or frees a hot key of our own window; a failure leaves Esc alone.
        unsafe {
            let _ = if on {
                RegisterHotKey(Some(self.input), ESCAPE_ID, MOD_NOREPEAT, u32::from(VK_ESCAPE.0))
            } else {
                UnregisterHotKey(Some(self.input), ESCAPE_ID)
            };
        }
    }

    /// The bar never takes the focus, except while something in it is typed into.
    /// False when the keyboard was wanted and Windows would not give it.
    pub fn set_keyboard(&self, on: bool) -> bool {
        let mut lease = self.lease.get();
        if on && lease.refused() {
            return false;
        }
        if on == lease.held() && !lease.refused() {
            return true;
        }
        // SAFETY: style and focus of our own window; other windows are only remembered.
        unsafe {
            let style = GetWindowLongPtrW(self.input, GWL_EXSTYLE);
            let none = WS_EX_NOACTIVATE.0 as isize;
            let front = GetForegroundWindow();
            let clicked_from = CLICKED_FROM.replace(0);
            if on {
                lease.take(front.0 as isize, self.owns(front.0 as isize));
                // Stored first: activation sends messages before the call returns.
                self.lease.set(lease);
                SetWindowLongPtrW(self.input, GWL_EXSTYLE, style & !none);
                if focus::take(self.input) {
                    let _ = SetFocus(Some(self.input));
                } else {
                    SetWindowLongPtrW(self.input, GWL_EXSTYLE, style | none);
                    lease.refuse();
                    self.lease.set(lease);
                }
            } else {
                SetWindowLongPtrW(self.input, GWL_EXSTYLE, style | none);
                // After Alt+Tab and a click back on the bar, that window is the newer owner.
                lease.front(clicked_from, self.owns(clicked_from));
                let owner = lease.release(front == self.input);
                self.lease.set(lease);
                if let Some(owner) = owner {
                    focus::give_back(owner);
                }
            }
        }
        !lease.refused()
    }

    /// A click outside the bar at a screen pixel: the window under it takes over.
    pub fn clicked_outside(&self, x: i32, y: i32) {
        if let Some(window) = focus::activated_by_click(x, y) {
            self.note_front(window);
        }
    }

    fn note_front(&self, window: isize) {
        // The Win+Space language picker is up for a moment; it owns nothing, nor does our own popup.
        if info::is_language_picker(window as _) || info::is_clipboard_popup(window as _) {
            return;
        }
        let mut lease = self.lease.get();
        lease.front(window, self.owns(window));
        self.lease.set(lease);
    }

    /// Composition is reported as `OverlayIme` while `at` (client pixels, the candidate
    /// list's corner) is set; otherwise Windows shows its own composition window.
    pub fn set_inline_ime(&self, at: Option<(i32, i32)>) {
        // SAFETY: a marker property of our own window; the handle is never dereferenced.
        unsafe {
            match at {
                Some(at) => {
                    IME_AT.set(at);
                    let _ = SetPropW(self.input, INLINE_IME, Some(HANDLE(std::ptr::without_provenance_mut(1))));
                }
                None => {
                    let _ = RemovePropW(self.input, INLINE_IME);
                }
            }
        }
    }

    /// Back above the other topmost windows, so that the edge strip of a hidden bar catches the
    /// pointer. `below` keeps the bar under one of our own windows.
    pub fn raise(&self, below: Option<isize>) {
        let anchor = below.map_or(HWND_TOPMOST, |w| HWND(w as *mut _));
        for hwnd in [self.show, self.input] {
            // SAFETY: our own windows; `below` is only used as a z-order anchor.
            let _ = unsafe { SetWindowPos(hwnd, Some(anchor), 0, 0, 0, 0, ORDER_ONLY) };
        }
    }

    /// One of this pair's windows.
    pub fn owns(&self, window: isize) -> bool {
        [self.show, self.input].iter().any(|w| w.0 as isize == window)
    }

    /// Where the keyboard was handed back to, until the focus moves on from there.
    pub fn returned_to(&self, front: isize) -> bool {
        self.note_front(front);
        self.lease.get().returned_to(front)
    }

    /// Watches for pointer-down clicks anywhere on screen while an app context menu is open.
    pub fn capture_outside_click(&self, on: bool) {
        if on && self.outside_hook.get().is_none() {
            // SAFETY: low-level mouse hook installed on the UI message-loop thread and removed on close/drop.
            if let Ok(hook) = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0) } {
                self.outside_hook.set(Some(hook));
            }
        } else if !on {
            if let Some(hook) = self.outside_hook.take() {
                // SAFETY: `hook` came from `SetWindowsHookExW` on this thread.
                let _ = unsafe { UnhookWindowsHookEx(hook) };
            }
        }
    }

    /// The window to attach the compositor to.
    pub fn show_window(&self) -> HWND {
        self.show
    }

    pub fn input_window(&self) -> HWND {
        self.input
    }

    /// The input window holds the keyboard.
    pub fn has_keyboard(&self) -> bool {
        self.lease.get().held()
    }

    /// Id carried by this pair's mouse events.
    pub fn id(&self) -> isize {
        self.input.0 as isize
    }

    pub fn set_bounds(&self, r: Rect) {
        for hwnd in [self.show, self.input] {
            let flags = SWP_NOACTIVATE | SWP_NOZORDER;
            // SAFETY: our own windows.
            let _ = unsafe { SetWindowPos(hwnd, None, r.left, r.top, r.width(), r.height(), flags) };
        }
    }

    /// Cuts the input window to the union of `rects` (client pixels).
    pub fn set_input_region(&self, rects: &[Rect]) {
        // SAFETY: regions are created here; the union is handed to the system, the parts are deleted.
        unsafe {
            let union = CreateRectRgn(0, 0, 0, 0);
            for r in rects.iter().filter(|r| !r.is_empty()) {
                let part = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                CombineRgn(Some(union), Some(union), Some(part), RGN_OR);
                let _ = DeleteObject(part.into());
            }
            if SetWindowRgn(self.input, Some(union), false) == 0 {
                let _ = DeleteObject(union.into());
            }
        }
    }

    /// Pointer in client pixels of the input window, wherever it is.
    pub fn pointer(&self) -> Option<(i32, i32)> {
        let mut p = POINT::default();
        // SAFETY: valid out pointer, own window.
        unsafe {
            GetCursorPos(&mut p).ok()?;
            ScreenToClient(self.input, &mut p).as_bool().then_some((p.x, p.y))
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.capture_outside_click(false);
        self.capture_escape(false);
        // SAFETY: our windows, destroyed on the thread that made them.
        unsafe {
            let _ = DestroyWindow(self.input);
            let _ = DestroyWindow(self.show);
        }
    }
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let msg = wp.0 as u32;
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | 0x020B) {
            // SAFETY: Windows passes a valid MSLLHOOKSTRUCT for WH_MOUSE_LL when code >= 0.
            let info = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
            post(Event::OutsideClick { x: info.pt.x, y: info.pt.y });
        }
    }
    // SAFETY: untouched hook arguments are forwarded to the next hook.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn register_class() -> Result<()> {
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.get().is_some() {
        return Ok(());
    }
    // SAFETY: class with a static name and a procedure of the right signature.
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    let _ = DONE.set(());
    Ok(())
}

fn create_window(ex: WINDOW_EX_STYLE, r: Rect) -> Result<HWND> {
    // SAFETY: registered class, no create parameter.
    unsafe {
        CreateWindowExW(
            ex,
            CLASS,
            w!("Echo"),
            WS_POPUP,
            r.left,
            r.top,
            r.width(),
            r.height(),
            None,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )
    }
}

fn taskbar_created() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    // SAFETY: registers a system-wide message name.
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

fn client_point(lp: LPARAM) -> (i32, i32) {
    (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16))
}

fn mouse(hwnd: HWND, lp: LPARAM, kind: MouseKind) {
    let (x, y) = client_point(lp);
    post(Event::Mouse { window: hwnd.0 as isize, x, y, kind });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use MouseButton::{Left, Middle, Right};
    if msg == WM_MOUSEACTIVATE {
        // SAFETY: no arguments. Sent before the click activates us.
        let front = unsafe { GetForegroundWindow() };
        if front != hwnd {
            CLICKED_FROM.set(front.0 as isize);
        }
    }
    match msg {
        WM_GETOBJECT => {
            if let Some(result) = UIA.get().and_then(|(get, _)| get(hwnd, wp, lp)) {
                return result;
            }
        }
        WM_DESTROY => {
            if let Some((_, destroyed)) = UIA.get() {
                destroyed(hwnd);
            }
        }
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: valid struct for our window.
            let _ = unsafe { TrackMouseEvent(&mut track) };
            mouse(hwnd, lp, MouseKind::Move);
        }
        WM_MOUSELEAVE => post(Event::Mouse { window: hwnd.0 as isize, x: 0, y: 0, kind: MouseKind::Leave }),
        WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN => {
            let b = match msg {
                WM_LBUTTONDOWN => Left,
                WM_MBUTTONDOWN => Middle,
                _ => Right,
            };
            // SAFETY: capture for our window until the button comes up.
            unsafe { SetCapture(hwnd) };
            mouse(hwnd, lp, MouseKind::Down(b));
        }
        WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
            let b = match msg {
                WM_LBUTTONUP => Left,
                WM_MBUTTONUP => Middle,
                _ => Right,
            };
            // SAFETY: releasing capture is always allowed.
            let _ = unsafe { ReleaseCapture() };
            mouse(hwnd, lp, MouseKind::Up(b));
        }
        // Our own release on button up comes with the button already up.
        // SAFETY: reads the current thread's key state only.
        WM_CAPTURECHANGED if lp.0 != hwnd.0 as isize && unsafe { GetKeyState(i32::from(VK_LBUTTON.0)) < 0 } => {
            post(Event::CaptureLost)
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            // Wheel coordinates are screen ones, unlike every other mouse message.
            let (x, y) = client_point(lp);
            let mut p = POINT { x, y };
            // SAFETY: own window, valid point.
            let _ = unsafe { ScreenToClient(hwnd, &mut p) };
            let delta = i32::from((wp.0 >> 16) as i16);
            // A swipe to the right counts as the wheel turned down.
            let delta = if msg == WM_MOUSEHWHEEL { -delta } else { delta };
            post(Event::Mouse { window: hwnd.0 as isize, x: p.x, y: p.y, kind: MouseKind::Wheel(delta) });
        }
        WM_HOTKEY if wp.0 == ESCAPE_ID as usize => post(Event::BarDragEscape),
        // SAFETY: reads the style of the window being clicked.
        WM_MOUSEACTIVATE if unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } & WS_EX_NOACTIVATE.0 as isize != 0 => {
            return LRESULT(MA_NOACTIVATE as isize)
        }
        WM_KEYDOWN => {
            // SAFETY: reads the current thread's key state only.
            let held = |vk: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(vk.0)) < 0 };
            // AltGr is Ctrl+Alt and types characters, so it is not Ctrl here.
            let ctrl = held(VK_CONTROL) && !held(VK_MENU);
            post(Event::OverlayKey { window: hwnd.0 as isize, vk: wp.0 as u16, shift: held(VK_SHIFT), ctrl });
        }
        WM_CHAR => {
            // Characters outside the BMP arrive as two messages.
            let unit = wp.0 as u16;
            if (0xd800..=0xdbff).contains(&unit) {
                HIGH_SURROGATE.set(Some(unit));
            } else {
                let units = HIGH_SURROGATE.take().into_iter().chain([unit]);
                for ch in char::decode_utf16(units).flatten().filter(|c| !c.is_control()) {
                    post(Event::OverlayChar { ch });
                }
            }
        }
        // SAFETY (all three): reads a property of the window the message is for.
        WM_IME_STARTCOMPOSITION if !unsafe { GetPropW(hwnd, INLINE_IME) }.is_invalid() => {
            place_candidates(hwnd);
            post_ime([ImeText::Update { text: String::new(), cursor: 0 }]);
            return LRESULT(0);
        }
        WM_IME_COMPOSITION if !unsafe { GetPropW(hwnd, INLINE_IME) }.is_invalid() => {
            composition(hwnd, lp.0 as u32);
            return LRESULT(0);
        }
        WM_IME_ENDCOMPOSITION if !unsafe { GetPropW(hwnd, INLINE_IME) }.is_invalid() => {
            post_ime([ImeText::Cancel]);
            return LRESULT(0);
        }
        WM_CANCELMODE => post(Event::MenuFocusLost),
        WM_WINDOWPOSCHANGING => {
            // "Show desktop" and friends must not take the bar away; we never hide these windows.
            // SAFETY: lParam points to a WINDOWPOS we may edit during this message.
            let pos = unsafe { &mut *(lp.0 as *mut WINDOWPOS) };
            pos.flags &= !SWP_HIDEWINDOW;
        }
        WM_SYSCOMMAND if (wp.0 & 0xFFF0) as u32 == SC_MINIMIZE => return LRESULT(0),
        WM_CLOSE => return LRESULT(0),
        WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => {
            post(Event::OverlayBlur { window: hwnd.0 as isize });
            post(Event::MenuFocusLost);
        }
        WM_KILLFOCUS => {
            post(Event::OverlayBlur { window: hwnd.0 as isize });
            post(Event::MenuFocusLost);
        }
        WM_DISPLAYCHANGE => post(Event::DisplaysChanged),
        // The windows follow the monitor, not the suggested rectangle.
        WM_DPICHANGED => {
            post(Event::DisplaysChanged);
            return LRESULT(0);
        }
        WM_SETTINGCHANGE if wp.0 == SPI_SETWORKAREA.0 as usize => post(Event::WorkAreaChanged),
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => post(Event::LookChanged),
        WM_TIMECHANGE => post(Event::TimeChanged),
        appbar::CALLBACK_MESSAGE => {
            appbar::on_callback(hwnd, wp, lp);
            return LRESULT(0);
        }
        m if m == taskbar_created() => post(Event::ExplorerRestarted),
        _ => {}
    }
    // SAFETY: default handling of the same message.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
