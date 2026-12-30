//! Our app bar (docs/architecture.md, One screen). `SHAppBarMessage` has no timeout, so it runs
//! on its own thread; the granted strip comes back as an event.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, Once};
use std::thread::ThreadId;
use std::time::Duration;

use echo_core::bar_mode::reserve_rect;
use echo_core::screen_side::{Dock, Rect};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    ABN_FULLSCREENAPP, ABN_POSCHANGED, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use crate::uiloop::{post, Event};

pub const CALLBACK_MESSAGE: u32 = WM_APP + 0x10;

/// Windows the shell knows or may know, for the panic path.
static REGISTERED: Mutex<Vec<isize>> = Mutex::new(Vec::new());

fn registered() -> std::sync::MutexGuard<'static, Vec<isize>> {
    REGISTERED.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Clone, Copy)]
enum Cmd {
    Register,
    Place { monitor: Rect, dock: Dock, thickness: i32 },
    Unreserve,
    Reset,
    Remove,
}

/// The shell's side of an app bar; tests use a fake.
trait Shell {
    fn register(&mut self, window: isize) -> bool;
    fn query(&mut self, window: isize, dock: Dock, wanted: Rect) -> Rect;
    fn set(&mut self, window: isize, dock: Dock, rect: Rect);
    /// False when the request did not get through.
    fn remove(&mut self, window: isize) -> bool;
    /// The Explorer that `window` was registered with is still there.
    fn is_same(&self) -> bool;
}

pub struct AppBar {
    tx: Sender<Cmd>,
    done: Receiver<()>,
}

impl AppBar {
    /// `hwnd` receives the shell's notifications. Nothing happens until `register` or `place`.
    pub fn start(hwnd: HWND) -> std::io::Result<AppBar> {
        remove_on_panic();
        let (tx, rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        let window = hwnd.0 as isize;
        std::thread::Builder::new().name("appbar".into()).spawn(move || {
            worker(window, &rx);
            let _ = done_tx.send(());
        })?;
        Ok(AppBar { tx, done })
    }

    /// Register without reserving: it is how fullscreen programs are reported.
    pub fn register(&self) {
        let _ = self.tx.send(Cmd::Register);
    }

    /// Reserve `thickness` pixels along `dock` of `monitor`.
    pub fn place(&self, monitor: Rect, dock: Dock, thickness: i32) {
        let _ = self.tx.send(Cmd::Place { monitor, dock, thickness });
    }

    /// Give the strip back and stay registered.
    pub fn unreserve(&self) {
        let _ = self.tx.send(Cmd::Unreserve);
    }

    /// Explorer may have restarted (our tray widget sends `TaskbarCreated` too): if it has, drop
    /// the registration so the next command makes a new one.
    pub fn reset(&self) {
        let _ = self.tx.send(Cmd::Reset);
    }
}

impl Drop for AppBar {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Remove);
        if self.done.recv_timeout(Duration::from_secs(2)).is_err() {
            crate::warn!("appbar: Explorer did not answer, the strip may stay reserved");
        }
    }
}

fn data(window: isize) -> APPBARDATA {
    APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: HWND(window as *mut _),
        uCallbackMessage: CALLBACK_MESSAGE,
        ..Default::default()
    }
}

/// Our tray widget owns a `Shell_TrayWnd` too, and the call goes to whichever is first: ours
/// hands it on to Explorer. It must never stand behind Explorer's instead, not even for the call:
/// icons that programs send meanwhile would be lost to the widget.
fn call(message: u32, d: &mut APPBARDATA) -> usize {
    // SAFETY: d is a sized APPBARDATA that lives for the call.
    unsafe { SHAppBarMessage(message, d) }
}

fn edge(dock: Dock) -> u32 {
    match dock {
        Dock::Bottom => ABE_BOTTOM,
        Dock::Top => ABE_TOP,
        Dock::Left => ABE_LEFT,
        Dock::Right => ABE_RIGHT,
    }
}

#[derive(Default)]
struct Explorer {
    /// Its taskbar window at the last registration.
    tray: isize,
}

impl Shell for Explorer {
    fn register(&mut self, window: isize) -> bool {
        {
            // Refused may mean that it is known already.
            let mut list = registered();
            if !list.contains(&window) {
                list.push(window);
            }
        }
        self.tray = crate::taskbar::explorer::main_tray();
        call(ABM_NEW, &mut data(window)) != 0
    }

    fn query(&mut self, window: isize, dock: Dock, wanted: Rect) -> Rect {
        let mut d = data(window);
        d.uEdge = edge(dock);
        d.rc = to_win(wanted);
        call(ABM_QUERYPOS, &mut d);
        from_win(d.rc)
    }

    fn set(&mut self, window: isize, dock: Dock, rect: Rect) {
        let mut d = data(window);
        d.uEdge = edge(dock);
        d.rc = to_win(rect);
        call(ABM_SETPOS, &mut d);
    }

    fn remove(&mut self, window: isize) -> bool {
        // The panic path may have removed it already.
        if !registered().contains(&window) {
            return true;
        }
        let ok = remove_one(window);
        if ok {
            registered().retain(|&w| w != window);
        }
        ok
    }

    fn is_same(&self) -> bool {
        self.tray != 0 && self.tray == crate::taskbar::explorer::main_tray()
    }
}

/// The shell answers `ABM_REMOVE` with true whatever it holds: anything else was lost on the way.
fn remove_one(window: isize) -> bool {
    call(ABM_REMOVE, &mut data(window)) != 0
}

/// Gives back the space of a bar whose process is gone (the old Echo's).
pub fn forget(window: isize) {
    remove_one(window);
}

/// Whether the shell has our window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    No,
    Yes,
    /// A removal was lost or a registration refused, that many times in a row.
    Unsure(u8),
}

/// Registrations tried anew, one per command, before the shell's word is taken as it is.
const MAX_REFUSALS: u8 = 3;

/// What one bar holds with the shell.
struct Bar {
    window: isize,
    held: Held,
    last: Option<Rect>,
}

impl Bar {
    fn new(window: isize) -> Bar {
        Bar { window, held: Held::No, last: None }
    }

    /// Ends registered, as far as can be known: a window the shell already has is refused, so that
    /// one is removed and registered again. After `MAX_REFUSALS` it is used as it is: placing
    /// works if the shell has it and does no harm if not.
    fn register(&mut self, shell: &mut impl Shell) {
        let refusals = match self.held {
            Held::Yes => return,
            Held::Unsure(n) if n >= MAX_REFUSALS => return,
            Held::Unsure(n) => n,
            Held::No => 0,
        };
        self.last = None;
        if self.held == Held::No && shell.register(self.window) {
            self.held = Held::Yes;
            return;
        }
        shell.remove(self.window);
        if shell.register(self.window) {
            crate::info!("appbar: registered anew");
            self.held = Held::Yes;
            return;
        }
        if refusals == 0 {
            crate::warn!("appbar: ABM_NEW refused");
        }
        self.held = Held::Unsure(refusals + 1);
    }

    fn remove(&mut self, shell: &mut impl Shell) {
        if self.held != Held::No {
            let gone = shell.remove(self.window) || shell.remove(self.window);
            self.held = if gone { Held::No } else { Held::Unsure(0) };
        }
        self.last = None;
    }

    /// Returns the strip after a `Place`.
    fn run(&mut self, cmd: Cmd, shell: &mut impl Shell) -> Option<Rect> {
        match cmd {
            Cmd::Register => {
                self.register(shell);
            }
            Cmd::Place { monitor, dock, thickness } => {
                self.register(shell);
                let asked = shell.query(self.window, dock, reserve_rect(monitor, dock, thickness));
                // Explorer moved the edge past other bars; keep our thickness from there.
                let rect = reserve_rect(asked, dock, thickness);
                if self.last != Some(rect) {
                    shell.set(self.window, dock, rect);
                    self.last = Some(rect);
                }
                return Some(rect);
            }
            // Removing is what gives the work area back.
            Cmd::Unreserve => {
                if self.last.is_some() {
                    self.remove(shell);
                    self.register(shell);
                }
            }
            // Both our windows report it, and our own tray widget sends the same message when it
            // starts: only another Explorer has forgotten us.
            Cmd::Reset if self.held == Held::Yes && shell.is_same() => {}
            // A second ABM_NEW for a registered window is refused: remove first.
            Cmd::Reset | Cmd::Remove => self.remove(shell),
        }
        None
    }
}

fn worker(window: isize, rx: &Receiver<Cmd>) {
    let (mut bar, mut shell) = (Bar::new(window), Explorer::default());
    while let Ok(cmd) = rx.recv() {
        if matches!(cmd, Cmd::Remove) {
            break;
        }
        if let Some(strip) = bar.run(cmd, &mut shell) {
            post(Event::AppBarPlaced { window, strip });
        }
    }
    bar.run(Cmd::Remove, &mut shell);
}

fn to_win(r: Rect) -> RECT {
    RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

fn from_win(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

/// Gives every strip back, synchronously. Does nothing if we hold none.
pub fn remove_now() {
    let windows = std::mem::take(&mut *registered());
    for window in windows {
        let _ = remove_one(window) || remove_one(window);
    }
}

/// A panic on the UI thread ends the program; the strip must not outlive it.
fn remove_on_panic() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let ui: ThreadId = std::thread::current().id();
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().id() == ui {
                remove_now();
            }
            previous(info);
        }));
    });
}

/// Called by the window procedure for [`CALLBACK_MESSAGE`].
pub(crate) fn on_callback(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    match wp.0 as u32 {
        ABN_POSCHANGED => post(Event::AppBarPosChanged),
        ABN_FULLSCREENAPP => post(Event::AppBarFullscreen { window: hwnd.0 as isize, on: lp.0 != 0 }),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records the calls; `taskbar` is what Explorer already holds along the bottom.
    #[derive(Default)]
    struct Fake {
        calls: Vec<String>,
        taskbar: i32,
        /// Explorer is the one we registered with.
        same: bool,
        /// Refuses a window it has, as the real one does.
        strict: bool,
        known: bool,
        /// Removals that never arrive.
        lost: usize,
    }

    impl Shell for Fake {
        fn register(&mut self, _: isize) -> bool {
            self.calls.push("new".into());
            !(std::mem::replace(&mut self.known, true) && self.strict)
        }
        fn query(&mut self, _: isize, _: Dock, wanted: Rect) -> Rect {
            self.calls.push("query".into());
            Rect { bottom: wanted.bottom - self.taskbar, ..wanted }
        }
        fn set(&mut self, _: isize, _: Dock, r: Rect) {
            self.calls.push(format!("set {},{}", r.top, r.bottom));
        }
        fn remove(&mut self, _: isize) -> bool {
            self.calls.push("remove".into());
            if self.lost > 0 {
                self.lost -= 1;
                return false;
            }
            self.known = false;
            true
        }
        fn is_same(&self) -> bool {
            self.same
        }
    }

    const PLACE: Cmd = Cmd::Place { monitor: Rect::new(0, 0, 1920, 1080), dock: Dock::Bottom, thickness: 80 };

    #[test]
    fn placing_registers_once_and_keeps_the_thickness_above_the_taskbar() {
        let (mut bar, mut shell) = (Bar::new(1), Fake { taskbar: 48, ..Fake::default() });
        let granted = Some(Rect::new(0, 952, 1920, 1032));
        assert_eq!(bar.run(PLACE, &mut shell), granted);
        assert_eq!(bar.run(PLACE, &mut shell), granted);
        assert_eq!(shell.calls, ["new", "query", "set 952,1032", "query"]);
    }

    #[test]
    fn unreserving_gives_the_area_back_and_stays_registered() {
        let (mut bar, mut shell) = (Bar::new(1), Fake::default());
        bar.run(Cmd::Register, &mut shell);
        bar.run(Cmd::Unreserve, &mut shell);
        assert_eq!(shell.calls, ["new"], "nothing was reserved");
        bar.run(PLACE, &mut shell);
        shell.calls.clear();
        bar.run(Cmd::Unreserve, &mut shell);
        assert_eq!(shell.calls, ["remove", "new"]);
        shell.calls.clear();
        bar.run(Cmd::Remove, &mut shell);
        bar.run(Cmd::Remove, &mut shell);
        assert_eq!(shell.calls, ["remove"]);
    }

    #[test]
    fn a_reset_places_anew() {
        let (mut bar, mut shell) = (Bar::new(1), Fake::default());
        bar.run(PLACE, &mut shell);
        bar.run(Cmd::Reset, &mut shell);
        shell.calls.clear();
        bar.run(PLACE, &mut shell);
        assert_eq!(shell.calls, ["new", "query", "set 1000,1080"]);
    }

    #[test]
    fn our_own_taskbar_created_changes_nothing() {
        let (mut bar, mut shell) = (Bar::new(1), Fake { same: true, strict: true, ..Fake::default() });
        bar.run(PLACE, &mut shell);
        shell.calls.clear();
        // As at every start: the tray widget's broadcast reaches both windows.
        for _ in 0..2 {
            bar.run(Cmd::Reset, &mut shell);
            assert!(bar.run(PLACE, &mut shell).is_some());
        }
        assert_eq!(shell.calls, ["query", "query"]);
    }

    #[test]
    fn a_lost_removal_ends_registered() {
        let (mut bar, mut shell) = (Bar::new(1), Fake { strict: true, ..Fake::default() });
        bar.run(PLACE, &mut shell);
        shell.lost = 2;
        bar.run(Cmd::Reset, &mut shell);
        assert_eq!(bar.held, Held::Unsure(0));
        shell.calls.clear();
        assert!(bar.run(PLACE, &mut shell).is_some());
        assert_eq!(
            (bar.held, shell.calls.as_slice()),
            (Held::Yes, &["remove", "new", "query", "set 1000,1080"].map(String::from)[..])
        );
        bar.run(Cmd::Remove, &mut shell);
        assert!(!shell.known, "the strip is given back");
    }

    #[test]
    fn a_window_the_shell_already_has_is_registered_again() {
        let (mut bar, mut shell) = (Bar::new(1), Fake { strict: true, known: true, ..Fake::default() });
        assert!(bar.run(PLACE, &mut shell).is_some());
        assert_eq!(bar.held, Held::Yes);
        assert_eq!(shell.calls, ["new", "remove", "new", "query", "set 1000,1080"]);
    }

    #[test]
    fn refusals_end_and_the_strip_still_moves_and_is_given_back() {
        let (mut bar, mut shell) = (Bar::new(1), Fake { strict: true, known: true, lost: 6, ..Fake::default() });
        for _ in 0..19 {
            assert!(bar.run(PLACE, &mut shell).is_some());
        }
        assert_eq!(bar.held, Held::Unsure(MAX_REFUSALS));
        assert_eq!(shell.calls.iter().filter(|c| *c == "new").count(), 4, "not one for every event");
        shell.calls.clear();
        let thinner = Cmd::Place { monitor: Rect::new(0, 0, 1920, 1080), dock: Dock::Bottom, thickness: 40 };
        bar.run(thinner, &mut shell);
        assert_eq!(shell.calls, ["query", "set 1040,1080"]);
        shell.lost = 1;
        bar.run(Cmd::Remove, &mut shell);
        assert!(!shell.known);
    }
}
