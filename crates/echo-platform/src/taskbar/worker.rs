//! The `taskbar` thread. The UI thread only posts requests here; every call to Explorer, the
//! journal and the guard start happen on this thread. It owns a hidden top-level window because
//! `TaskbarCreated` is broadcast to top-level windows only.
//!
//! Explorer shows a hidden taskbar again on its own (pointer at an auto-hide edge, display change,
//! Start). While we hold it hidden, WinEvents ask for a check; nothing polls.

use super::{guard, journal, restore_from_journal, Api, Res};
use echo_core::taskbar_state::{Enforce, Enforcer, REHIDE_BACKOFF_MS};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClassNameW, GetMessageW, KillTimer,
    PostMessageW, RegisterClassExW, RegisterWindowMessageW, SetTimer, TranslateMessage, EVENT_OBJECT_SHOW,
    EVENT_SYSTEM_FOREGROUND, MSG, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT, WM_APP, WM_DISPLAYCHANGE, WM_TIMER, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_POPUP,
};

const WM_REQUESTS: u32 = WM_APP + 1;
const WM_STOP: u32 = WM_APP + 2;
/// A WinEvent says the taskbar may be back.
const WM_CHECK: u32 = WM_APP + 3;
const BACKOFF_TIMER: usize = 2;
/// Explorer needs a moment to build the new taskbar: hide at once, then again twice at 1.5 s steps.
const REHIDE_TIMER: usize = 1;
const REHIDE_INTERVAL_MS: u32 = 1500;
const REHIDE_REPEATS: usize = 2;

enum Request {
    Hide(Sender<Res<()>>),
    Restore(Sender<Res<()>>),
}

type Queue = Arc<Mutex<VecDeque<Request>>>;

pub struct Taskbar {
    queue: Queue,
    hwnd: isize,
}

struct State {
    dir: PathBuf,
    api: Box<dyn Api>,
    queue: Queue,
    hiding: bool,
    guard_started: bool,
    created_msg: u32,
    rehide_left: usize,
    /// Hiding was asked for and not taken back: retried when Explorer (re)appears.
    wanted: bool,
    enforcer: Enforcer,
    started: Instant,
    hooks: Vec<HWINEVENTHOOK>,
}

thread_local! {
    /// The worker's window, for the WinEvent callback (which must not borrow `STATE`).
    static NOTIFY: Cell<isize> = const { Cell::new(0) };
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

impl Taskbar {
    /// Starts the thread and waits until its window exists.
    pub fn start(dir: PathBuf, api: Box<dyn Api>) -> Res<Taskbar> {
        let queue: Queue = Arc::default();
        let (ready_tx, ready_rx) = channel::<Res<isize>>();
        let q = queue.clone();
        std::thread::Builder::new()
            .name("taskbar".into())
            .spawn(move || thread_main(dir, api, q, ready_tx))
            .map_err(|e| format!("cannot start the taskbar thread: {e}"))?;
        let hwnd = ready_rx.recv_timeout(Duration::from_secs(5)).map_err(|e| format!("taskbar thread: {e}"))??;
        Ok(Taskbar { queue, hwnd })
    }

    fn post(&self, req: Request) {
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).push_back(req);
        // SAFETY: posting to a window of ours; a dead window just makes it fail.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_REQUESTS, WPARAM(0), LPARAM(0));
        }
    }

    /// Journal, guard, hide. Never blocks; the answer arrives on the receiver (drop it if not needed).
    pub fn hide(&self) -> Receiver<Res<()>> {
        let (tx, rx) = channel();
        self.post(Request::Hide(tx));
        rx
    }

    pub fn restore(&self) -> Receiver<Res<()>> {
        let (tx, rx) = channel();
        self.post(Request::Restore(tx));
        rx
    }

    /// For the exit path only: true if the taskbar is back within `timeout`.
    pub fn restore_and_wait(&self, timeout: Duration) -> bool {
        matches!(self.restore().recv_timeout(timeout), Ok(Ok(())))
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        // SAFETY: as in `post`.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_STOP, WPARAM(0), LPARAM(0));
        }
    }
}

fn thread_main(dir: PathBuf, api: Box<dyn Api>, queue: Queue, ready: Sender<Res<isize>>) {
    // SAFETY: registering a class and creating a window on this thread; pointers outlive the calls.
    let hwnd = unsafe {
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(e) => return drop(ready.send(Err(e.to_string()))),
        };
        let class = w!("Echo.Taskbar.Watch");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc); // already registered on a second start: fine
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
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
            None,
        )
    };
    let hwnd = match hwnd {
        Ok(h) => h,
        Err(e) => return drop(ready.send(Err(e.to_string()))),
    };
    // SAFETY: registers a system-wide message by name.
    let created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    NOTIFY.set(hwnd.0 as isize);
    STATE.with(|s| *s.borrow_mut() = Some(State::new(dir, api, queue, created_msg)));
    let _ = ready.send(Ok(hwnd.0 as isize));

    let mut msg = MSG::default();
    // SAFETY: standard message loop; WM_STOP destroys the window which ends it via WM_QUIT below.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    STATE.with(|s| {
        if let Some(mut st) = s.borrow_mut().take() {
            unhook(&mut st);
        }
    });
}

impl State {
    fn new(dir: PathBuf, api: Box<dyn Api>, queue: Queue, created_msg: u32) -> State {
        State {
            dir,
            api,
            queue,
            hiding: false,
            guard_started: false,
            created_msg,
            rehide_left: 0,
            wanted: false,
            enforcer: Enforcer::default(),
            started: Instant::now(),
            hooks: Vec::new(),
        }
    }
}

/// Foreground changes (a flyout closed, or a missed show) and Explorer showing a window.
fn hook(st: &mut State) {
    unhook(st);
    for (event, pid) in [(EVENT_SYSTEM_FOREGROUND, 0), (EVENT_OBJECT_SHOW, super::explorer::explorer_pid())] {
        // SAFETY: out-of-context hook; the callback is a static function and is delivered to this thread.
        let h = unsafe { SetWinEventHook(event, event, None, Some(on_event), pid, 0, WINEVENT_OUTOFCONTEXT) };
        if h.0.is_null() {
            crate::warn!("taskbar: cannot watch event {event:#x}");
        } else {
            st.hooks.push(h);
        }
    }
}

fn unhook(st: &mut State) {
    for h in st.hooks.drain(..) {
        // SAFETY: a hook set on this thread, removed once.
        unsafe {
            let _ = UnhookWinEvent(h);
        }
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, window: HWND, object: i32, _: i32, _: u32, _: u32) {
    if event == EVENT_OBJECT_SHOW {
        if object != OBJID_WINDOW.0 {
            return;
        }
        let mut class = [0u16; 32];
        // SAFETY: `class` is a valid buffer for the call.
        let n = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
        let name = String::from_utf16_lossy(&class[..n]);
        if name != "Shell_TrayWnd" && name != "Shell_SecondaryTrayWnd" {
            return;
        }
    }
    // SAFETY: posting to our own window on this thread.
    unsafe {
        let _ = PostMessageW(Some(HWND(NOTIFY.get() as *mut _)), WM_CHECK, WPARAM(0), LPARAM(0));
    }
}

/// Hides the taskbar again if Explorer put it back. Returns true when a later check is needed.
fn enforce(st: &mut State) -> bool {
    if !st.hiding {
        return false;
    }
    let (shown, flyout) = (st.api.shown(), st.api.flyout_in_front());
    match st.enforcer.check(st.hiding, shown, flyout, st.started.elapsed().as_millis() as u64) {
        Enforce::Nothing => false,
        Enforce::Later => true,
        Enforce::Rehide => {
            if let Err(e) = st.api.rehide() {
                crate::warn!("taskbar: cannot hide it again: {e}");
            }
            false
        }
    }
}

/// A few delayed re-hides, for when Explorer is still building its windows.
fn settle(hwnd: HWND, st: &mut State) {
    st.rehide_left = REHIDE_REPEATS;
    // SAFETY: timer on our own window.
    unsafe { SetTimer(Some(hwnd), REHIDE_TIMER, REHIDE_INTERVAL_MS, None) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let handled = STATE.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let st = guard.as_mut()?;
        match msg {
            WM_REQUESTS => {
                drain(st);
                Some(())
            }
            WM_CHECK => {
                if enforce(st) {
                    // SAFETY: timer on our own window; setting it again only restarts it.
                    unsafe { SetTimer(Some(hwnd), BACKOFF_TIMER, REHIDE_BACKOFF_MS, None) };
                }
                Some(())
            }
            WM_TIMER if wp.0 == BACKOFF_TIMER => {
                if !enforce(st) {
                    // SAFETY: killing our own timer.
                    unsafe {
                        let _ = KillTimer(Some(hwnd), BACKOFF_TIMER);
                    }
                }
                Some(())
            }
            WM_DISPLAYCHANGE => {
                if st.hiding {
                    enforce(st);
                    settle(hwnd, st);
                }
                Some(())
            }
            WM_TIMER if wp.0 == REHIDE_TIMER => {
                rehide_step(hwnd, st);
                Some(())
            }
            m if m == st.created_msg && m != 0 => {
                crate::info!("TaskbarCreated: Explorer restarted (hiding={})", st.hiding);
                if st.hiding && journal::exists(&st.dir) {
                    if let Err(e) = st.api.rehide() {
                        crate::warn!("rehide after TaskbarCreated failed: {e}");
                    }
                    // The new Explorer is another process: watch that one.
                    hook(st);
                    settle(hwnd, st);
                } else if st.wanted {
                    // Explorer was not up when we were asked (a start at sign-in).
                    let _ = hide_now(st);
                }
                Some(())
            }
            _ => None,
        }
    });
    if handled.is_some() {
        return LRESULT(0);
    }
    if msg == WM_STOP {
        // SAFETY: our own window, on its own thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        // SAFETY: ends this thread's message loop.
        unsafe { windows::Win32::UI::WindowsAndMessaging::PostQuitMessage(0) };
        return LRESULT(0);
    }
    // SAFETY: default handling of the same message.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn rehide_step(hwnd: HWND, st: &mut State) {
    if st.hiding && !st.api.flyout_in_front() {
        if let Err(e) = st.api.rehide() {
            crate::warn!("rehide after TaskbarCreated failed: {e}");
        }
    }
    st.rehide_left = st.rehide_left.saturating_sub(1);
    if st.rehide_left == 0 || !st.hiding {
        // SAFETY: killing our own timer.
        unsafe {
            let _ = KillTimer(Some(hwnd), REHIDE_TIMER);
        }
    }
}

fn drain(st: &mut State) {
    loop {
        let req = st.queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
        match req {
            Some(Request::Hide(tx)) => {
                st.wanted = true;
                let _ = tx.send(hide_now(st));
            }
            Some(Request::Restore(tx)) => {
                st.hiding = false;
                st.wanted = false;
                unhook(st);
                let r = restore_from_journal(&st.dir, st.api.as_ref()).map(|o| {
                    crate::info!("taskbar restored: {o:?}");
                });
                if let Err(e) = &r {
                    crate::warn!("taskbar restore failed: {e} (the guard will keep trying)");
                }
                let _ = tx.send(r);
            }
            None => return,
        }
    }
}

fn hide_now(st: &mut State) -> Res<()> {
    let r = do_hide(st);
    match &r {
        Ok(()) => {
            crate::info!("taskbar hidden");
            hook(st);
        }
        Err(e) => crate::warn!("taskbar not hidden: {e}"),
    }
    r
}

/// Order matters: journal first, guard second, only then touch the taskbar.
fn do_hide(st: &mut State) -> Res<()> {
    let snap = match journal::read(&st.dir) {
        // Reuse: capturing now could record our own hidden state as the original.
        journal::Read::Ok(s) => s,
        journal::Read::Corrupt(why) => {
            return Err(format!("existing journal is unreadable ({why}); run --restore first"))
        }
        journal::Read::Missing => {
            let s = st.api.capture()?;
            journal::write(&st.dir, &s)?;
            s
        }
    };
    if !st.guard_started {
        if let Err(e) = guard::start(&st.dir, std::process::id()) {
            // Nothing is hidden yet, so the journal has nothing to restore.
            let _ = journal::remove(&st.dir);
            return Err(format!("no guard, taskbar left alone: {e}"));
        }
        st.guard_started = true;
    }
    if let Err(e) = st.api.hide(&snap) {
        let _ = restore_from_journal(&st.dir, st.api.as_ref());
        return Err(e);
    }
    st.hiding = true;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::taskbar_state::{Snapshot, REHIDE_BURST};

    /// A pretend Explorer; no window of the real one is touched.
    #[derive(Default)]
    struct Fake {
        shown: bool,
        flyout: bool,
        rehides: Arc<Mutex<u32>>,
    }
    impl Api for Fake {
        fn capture(&self) -> Res<Snapshot> {
            Err("not used".into())
        }
        fn hide(&self, _: &Snapshot) -> Res<()> {
            Ok(())
        }
        fn rehide(&self) -> Res<()> {
            *self.rehides.lock().unwrap() += 1;
            Ok(())
        }
        fn shown(&self) -> bool {
            self.shown
        }
        fn flyout_in_front(&self) -> bool {
            self.flyout
        }
        fn restore(&self, _: &Snapshot) -> Res<()> {
            Ok(())
        }
    }

    fn state(fake: Fake, hiding: bool) -> State {
        let mut st = State::new(PathBuf::new(), Box::new(fake), Queue::default(), 0);
        st.hiding = hiding;
        st
    }

    #[test]
    fn a_taskbar_that_came_back_is_hidden_again_only_while_we_hide_it() {
        for (shown, flyout, hiding, expected) in
            [(true, false, true, 1), (false, false, true, 0), (true, true, true, 0), (true, false, false, 0)]
        {
            let rehides = Arc::new(Mutex::new(0));
            let mut st = state(Fake { shown, flyout, rehides: rehides.clone() }, hiding);
            assert!(!enforce(&mut st));
            assert_eq!(*rehides.lock().unwrap(), expected, "shown {shown} flyout {flyout} hiding {hiding}");
        }
    }

    #[test]
    fn repeated_reshows_ask_for_a_later_check() {
        let rehides = Arc::new(Mutex::new(0));
        let mut st = state(Fake { shown: true, rehides: rehides.clone(), ..Default::default() }, true);
        let later = (0..=REHIDE_BURST).map(|_| enforce(&mut st)).filter(|l| *l).count();
        assert_eq!((later, *rehides.lock().unwrap()), (1, REHIDE_BURST));
    }
}
