//! The real host against real `Shell_NotifyIcon` / `SHAppBarMessage` clients: small fake programs
//! and a fake Explorer, each a process of its own (this test binary again, see `fake_process`).
//! Broadcasts and `FindWindow` stay within a desktop, so all of it runs only on the hidden test
//! desktop and is skipped on the user's own.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use echo_core::screen_side::Rect;
use windows::core::{w, GUID, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::{
    SHAppBarMessage, SHLockShared, SHUnlockShared, Shell_NotifyIconGetRect, Shell_NotifyIconW, ABE_BOTTOM,
    ABM_QUERYPOS, APPBARDATA, NIF_GUID, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    NOTIFYICONIDENTIFIER,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW, GetWindowLongPtrW,
    IsWindowVisible, LoadIconW, PeekMessageW, PostMessageW, RegisterClassExW, RegisterWindowMessageW,
    SendNotifyMessageW, SetTimer, SetWindowPos, TranslateMessage, GWL_EXSTYLE, HWND_BROADCAST, HWND_NOTOPMOST,
    HWND_TOPMOST, IDI_APPLICATION, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, WM_APP,
    WM_COPYDATA, WM_TIMER, WM_WINDOWPOSCHANGED, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use super::snapshot::{guid_bytes, Recorded};
use super::*;
use crate::appbar::AppBar;

const ROLE: &str = "ECHO_TRAY_FAKE";
/// How long the fake Explorer takes over an app bar message.
const APPBAR_MS: u64 = 400;
/// What the fake Explorer takes off the bottom of a wanted strip.
const TAKEN: i32 = 48;
const WM_LINE: u32 = WM_APP + 100;
const CALLBACK: u32 = WM_APP + 1;

/// The desktop this thread is on; the user's is called `Default`.
fn desktop_name() -> String {
    windows_core::link!("user32.dll" "system" fn GetThreadDesktop(thread: u32) -> *mut core::ffi::c_void);
    windows_core::link!("user32.dll" "system" fn GetUserObjectInformationW(object: *mut core::ffi::c_void, index: i32, info: *mut u16, bytes: u32, needed: *mut u32) -> i32);
    let mut name = [0u16; 128];
    let mut needed = 0u32;
    // SAFETY: the buffer and its size in bytes match; index 2 is UOI_NAME.
    unsafe {
        GetUserObjectInformationW(GetThreadDesktop(GetCurrentThreadId()), 2, name.as_mut_ptr(), 256, &mut needed);
    }
    crate::windows::from_wide(&name)
}

/// One host at a time; `None` on the user's desktop.
fn alone() -> Option<MutexGuard<'static, ()>> {
    static ONE: Mutex<()> = Mutex::new(());
    if !desktop_name().starts_with("EchoTests") {
        eprintln!("skipped: needs the hidden test desktop");
        return None;
    }
    Some(ONE.lock().unwrap_or_else(|e| e.into_inner()))
}

fn pump() {
    let mut m = MSG::default();
    // SAFETY: a plain message pump of this thread.
    unsafe {
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

fn wait(ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        pump();
        if done() {
            return true;
        }
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A copy of this binary under another name: programs are told apart by their exe.
fn exe_named(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-tray-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let to = dir.join(name);
    if !to.exists() {
        std::fs::copy(std::env::current_exe().unwrap(), &to).unwrap();
    }
    to
}

struct Fake {
    child: Child,
    stdin: ChildStdin,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn start(exe: &Path, role: &str) -> Fake {
        let mut child = Command::new(exe)
            .args(["--exact", "tray::live_tests::fake_process", "--ignored", "--nocapture"])
            .env(ROLE, role)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let (out, sink) = (child.stdout.take().unwrap(), lines.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                sink.lock().unwrap().push(line);
            }
        });
        let fake = Fake { stdin: child.stdin.take().unwrap(), child, lines };
        assert!(wait(10_000, || fake.said("ready")), "{role} did not start: {:?}", fake.lines.lock().unwrap());
        fake
    }

    fn explorer() -> Fake {
        Fake::start(&std::env::current_exe().unwrap(), "explorer")
    }

    fn tell(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn count(&self, line: &str) -> usize {
        self.lines.lock().unwrap().iter().filter(|l| l.contains(line)).count()
    }

    fn said(&self, line: &str) -> bool {
        self.count(line) > 0
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn host() -> TrayHost {
    host_knowing(&[])
}

/// `known` stands for what Windows has on record; a look for missing icons comes soon.
fn host_knowing(known: &[&Path]) -> TrayHost {
    host_remembering(known, None)
}

fn host_remembering(known: &[&Path], clicks_file: Option<PathBuf>) -> TrayHost {
    // A guid belongs to one program.
    let guid = [IconId::Guid(guid_bytes(&GUID::from_u128(ICON_GUID)))];
    let icons = |exe: &str| -> Vec<Recorded> {
        let ids: &[IconId] = if exe.ends_with("guid.exe") { &guid } else { &[IconId::Uid(6), IconId::Uid(5)] };
        ids.iter().map(|&id| Recorded { id, tip: String::new() }).collect()
    };
    let known = known.iter().map(|p| p.to_string_lossy().into_owned()).map(|p| (p.clone(), icons(&p))).collect();
    let tuning = win32::Tuning { settle: Duration::from_millis(700), ask_gap: Duration::from_millis(300), known };
    TrayHost::start_with(TrayConfig { wake_uiloop: false, clicks_file, ..Default::default() }, tuning).unwrap()
}

fn shows(host: &TrayHost, exe: &Path) -> bool {
    host.icons().iter().any(|i| i.exe_path.eq_ignore_ascii_case(&exe.to_string_lossy()))
}

unsafe extern "system" fn plain(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: default handling.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Asks for a strip along the bottom, as an app bar does.
fn query_strip(hwnd: HWND) -> (usize, RECT) {
    let mut d = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uEdge: ABE_BOTTOM,
        rc: RECT { left: 0, top: 1000, right: 1920, bottom: 1080 },
        ..Default::default()
    };
    // SAFETY: a sized structure; the call reaches only this desktop's fake Explorer.
    let ok = unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut d) };
    (ok, d.rc)
}

fn window(class: PCWSTR, proc: windows::Win32::UI::WindowsAndMessaging::WNDPROC) -> HWND {
    // SAFETY: a class and a never-shown window on this thread.
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc,
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        CreateWindowExW(ex, class, w!("Echo fake"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None).unwrap()
    }
}

#[test]
fn an_icon_sent_during_an_app_bar_call_is_not_lost() {
    let Some(_one) = alone() else { return };
    let explorer = Fake::explorer();
    let host = host();
    let exe = exe_named("prog-a.exe");
    let mut program = Fake::start(&exe, "program");
    let own = window(w!("Echo.TestBar"), Some(plain));
    let bar = AppBar::start(own).unwrap();
    bar.register();
    assert!(wait(3000, || explorer.said("appbar 0 begin")), "the app bar call did not reach Explorer");
    program.tell("add");
    assert!(wait(3000, || program.said("added")));
    assert!(wait(1000, || shows(&host, &exe)), "the icon went past us");
    drop(bar);
}

#[test]
fn an_app_bar_call_gets_explorers_answer_through_our_window() {
    let Some(_one) = alone() else { return };
    let explorer = Fake::explorer();
    let _host = host();
    // Ours: the shell gives a block of plain memory to a caller in the tray's own process.
    let (ok, rc) = query_strip(window(w!("Echo.TestBar"), Some(plain)));
    assert_eq!((ok, rc.bottom), (1, 1080 - TAKEN), "{:?}", explorer.lines.lock().unwrap());
    let mut other = Fake::start(&exe_named("prog-a.exe"), "program");
    other.tell("query");
    assert!(wait(3000, || other.said(&format!("strip 1 {}", 1080 - TAKEN))), "another program's call");
}

#[test]
fn a_program_whose_icon_was_lost_is_asked_alone() {
    let Some(_one) = alone() else { return };
    let _explorer = Fake::explorer();
    let (lost, fine, mute) = (exe_named("lost.exe"), exe_named("fine.exe"), exe_named("mute.exe"));
    let host = host_knowing(&[&lost, &fine, &mute]);
    // These start after the broadcast; `lost` believes that it has an icon.
    let program = Fake::start(&lost, "program");
    let silent = Fake::start(&mute, "mute");
    let mut other = Fake::start(&fine, "program");
    other.tell("add");
    assert!(wait(5000, || shows(&host, &lost)), "nobody asked it");
    assert!(shows(&host, &fine));
    assert_eq!(program.count("asked"), 1);
    // However often the popup opens, nobody else is asked and the silent one not for ever.
    for _ in 0..6 {
        host.refresh();
        wait(350, || false);
    }
    assert_eq!((program.count("asked"), other.count("asked"), silent.count("asked")), (1, 0, 2));
}

#[test]
fn ours_stays_first_when_explorer_raises_its_own() {
    let Some(_one) = alone() else { return };
    let mut explorer = Fake::explorer();
    let host = host();
    let exe = exe_named("prog-a.exe");
    let mut program = Fake::start(&exe, "program");
    for round in 1..4 {
        explorer.tell("front");
        // Ours may be back before the fake one looks, so what it saw ("front true") does not count.
        let raised = wait(2000, || explorer.count("did front") == round);
        assert!(raised, "it did not come to the front: {:?}", explorer.lines.lock().unwrap());
        let first = || win32::find_first_tray().map(|h| h.0 as isize);
        let ours = host.shared.hwnd.load(std::sync::atomic::Ordering::Acquire);
        let since = Instant::now();
        assert!(wait(7000, || first() == Some(ours)), "Explorer's window stayed in front");
        eprintln!("back in front after {} ms", since.elapsed().as_millis());
        assert!(since.elapsed() < Duration::from_millis(600), "no event told of it");
        wait(400, || false);
    }
    program.tell("add");
    assert!(wait(2000, || shows(&host, &exe)));
    program.tell("del");
    assert!(wait(2000, || !shows(&host, &exe)));
}

#[test]
fn icons_survive_an_explorer_restart_and_new_ones_arrive() {
    let Some(_one) = alone() else { return };
    let mut explorer = Fake::explorer();
    let (a, b) = (exe_named("prog-a.exe"), exe_named("prog-b.exe"));
    // Running before Echo: answers the broadcast.
    let first = Fake::start(&a, "program");
    let host = host();
    assert!(wait(3000, || shows(&host, &a)));
    let mut second = Fake::start(&b, "program");
    // Even right after our own start, when a repeated `TaskbarCreated` is taken for an echo.
    explorer.tell("restart");
    assert!(wait(3000, || explorer.said("did restart")));
    assert!(shows(&host, &a));
    // By the relay at the latest: it never sent its icon before.
    assert!(wait(3000, || shows(&host, &b)));
    wait(2500, || false);
    // Our start, Explorer's own and one relay.
    assert!(first.count("asked") <= 3, "asked {} times", first.count("asked"));
    second.tell("del");
    assert!(wait(2000, || !shows(&host, &b)));
    assert!(shows(&host, &a));
}

#[test]
fn echos_own_icon_is_there_in_both_orders() {
    let Some(_one) = alone() else { return };
    let _explorer = Fake::explorer();
    let me = std::env::current_exe().unwrap();
    let labels = || ["Open".to_string(), "Settings".into(), "Exit".into()];
    let icon = crate::tray_icon::TrayIcon::new(labels()).unwrap();
    let first = host();
    assert!(wait(3000, || shows(&first, &me)), "the icon was there before the host");
    drop(icon);
    assert!(wait(3000, || !shows(&first, &me)));
    let icon = crate::tray_icon::TrayIcon::new(labels()).unwrap();
    assert!(wait(3000, || shows(&first, &me)), "the icon came after the host");
    // Another host: the tray widget was taken off the bar and put back.
    drop(first);
    let second = host();
    assert!(wait(3000, || shows(&second, &me)));
    drop(icon);
}

#[test]
fn a_program_is_told_where_its_icon_is_and_its_menu_is_followed() {
    let Some(_one) = alone() else { return };
    let _explorer = Fake::explorer();
    let host = host();
    let exe = exe_named("prog-a.exe");
    let mut program = Fake::start(&exe, "program");
    program.tell("add");
    assert!(wait(3000, || shows(&host, &exe)));
    host.set_fallback_anchor(Some(Rect::new(10, 20, 42, 52)));
    program.tell("where");
    assert!(wait(3000, || program.said("at 10 20 42 52")), "{:?}", program.lines.lock().unwrap());
    assert!(!host.is_menu_or_popup_active());
    let id = host.icons().iter().find(|i| i.pid == program.child.id()).unwrap().id.clone();
    host.click(&id, Rect::new(100, 200, 136, 236), TrayClick::Right).unwrap();
    assert!(wait(3000, || program.said("click 0x205")));
    program.tell("where");
    assert!(wait(3000, || program.said("at 100 200 136 236")));
    assert!(wait(2000, || host.on_popup(210, 310)), "its menu was not noticed");
    assert!(!host.on_popup(10, 10));
    assert!(wait(1000, || program.said("lifted")));
    wait(2300, || false);
    assert!(host.is_menu_or_popup_active(), "the menu is still open");
    assert!(wait(3000, || !host.is_menu_or_popup_active()));
    drop(program);
    assert!(matches!(host.click(&id, Rect::default(), TrayClick::Right), Err(TrayError::IconGone)));
    assert!(!shows(&host, &exe));
}

fn id_of(host: &TrayHost, exe: &Path) -> String {
    host.icons().into_iter().find(|i| i.exe_path.eq_ignore_ascii_case(&exe.to_string_lossy())).unwrap().id
}

/// How many icons of the program are listed.
fn listed(host: &TrayHost, exe: &Path) -> usize {
    host.icons().iter().filter(|i| i.exe_path.eq_ignore_ascii_case(&exe.to_string_lossy())).count()
}

#[test]
fn an_icon_only_explorer_has_is_found_there() {
    let Some(_one) = alone() else { return };
    let _explorer = Fake::explorer();
    let (silent, none) = (exe_named("silent.exe"), exe_named("none.exe"));
    // Its icon went to Explorer before we were there, and it ignores `TaskbarCreated`.
    let mut program = Fake::start(&silent, "mute");
    program.tell("add");
    assert!(wait(3000, || program.said("added")));
    let without = Fake::start(&none, "mute");
    let host = host_knowing(&[&silent, &none]);
    assert!(wait(5000, || shows(&host, &silent)), "Explorer was not asked");
    assert!(wait(3000, || without.said("asked")));
    wait(1000, || false);
    assert_eq!((listed(&host, &silent), listed(&host, &none)), (1, 0));
    // Nobody knows what it wants to hear: the bar opens the program or shows its own menu.
    let id = id_of(&host, &silent);
    let click = host.click(&id, Rect::new(0, 0, 9, 9), TrayClick::Left);
    assert!(matches!(click, Err(TrayError::NotResponding)), "{click:?}");
    // Its own icon takes the place of the found one, at another window too, and can be clicked.
    program.tell("add second");
    assert!(wait(3000, || program.count("added") == 2 && id_of(&host, &silent) != id));
    assert_eq!(listed(&host, &silent), 1);
    host.click(&id_of(&host, &silent), Rect::new(0, 0, 9, 9), TrayClick::Left).unwrap();
    assert!(wait(3000, || program.said("click 0x202")));
}

#[test]
fn a_found_icon_goes_when_deleted_or_its_window_closes() {
    let Some(_one) = alone() else { return };
    let _explorer = Fake::explorer();
    let (deletes, closes) = (exe_named("deletes.exe"), exe_named("closes.exe"));
    let (mut a, mut b) = (Fake::start(&deletes, "mute"), Fake::start(&closes, "mute"));
    a.tell("add");
    b.tell("add second");
    assert!(wait(3000, || a.said("added") && b.said("added")));
    let host = host_knowing(&[&deletes, &closes]);
    assert!(wait(5000, || shows(&host, &deletes) && shows(&host, &closes)));
    a.tell("del");
    b.tell("close second");
    assert!(wait(3000, || !shows(&host, &deletes)));
    assert!(wait(8000, || !shows(&host, &closes)), "the clean-up did not see it");
    host.refresh();
    wait(1500, || false);
    assert_eq!((listed(&host, &deletes), listed(&host, &closes)), (0, 0));
}

#[test]
fn clicks_of_a_found_icon_are_remembered_from_an_earlier_run() {
    let Some(_one) = alone() else { return };
    let mut explorer = Fake::explorer();
    let dir = std::env::temp_dir().join(format!("echo-tray-clicks-{}", std::process::id()));
    let file = dir.join("clicks.txt");
    let (uid, guid, session) = (exe_named("by-uid.exe"), exe_named("by-guid.exe"), exe_named("session.exe"));
    let known: [&Path; 3] = [&uid, &guid, &session];
    let first = host_remembering(&known, Some(file.clone()));
    let mut a = Fake::start(&uid, "mute");
    let mut b = Fake::start(&guid, "mute guid");
    let mut c = Fake::start(&session, "mute");
    a.tell("add");
    b.tell("add second");
    c.tell("add registered");
    assert!(wait(5000, || known.iter().all(|e| shows(&first, e))));
    let text = || std::fs::read_to_string(&file).unwrap_or_default();
    assert!(wait(5000, || text().contains("by-uid.exe") && text().contains("by-guid.exe")), "{:?}", text());
    assert!(!text().contains("session.exe"), "its number changes with the session");
    drop(first);

    let second = host_remembering(&known, Some(file));
    let there = wait(5000, || known.iter().all(|e| shows(&second, e)));
    let names: Vec<_> = second.icons().into_iter().map(|i| i.exe_path).collect();
    assert!(there, "{names:?} {:?}", explorer.lines.lock().unwrap());
    for (exe, program) in [(&uid, &a), (&guid, &b)] {
        second.click(&id_of(&second, exe), Rect::new(0, 0, 9, 9), TrayClick::Left).unwrap();
        assert!(wait(3000, || program.said("click 0x202")), "{exe:?}");
    }
    let click = second.click(&id_of(&second, &session), Rect::new(0, 0, 9, 9), TrayClick::Left);
    assert!(matches!(click, Err(TrayError::NotResponding)), "{click:?}");
    // Even when Explorer loses its list, ours stays.
    explorer.tell("forget");
    second.refresh();
    wait(1000, || false);
    assert!(known.iter().all(|e| listed(&second, e) == 1));
    drop(second);
    let _ = std::fs::remove_dir_all(&dir);
}

thread_local! {
    static LINES: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
    static CREATED: Cell<u32> = const { Cell::new(0) };
    /// The icons the fake Explorer has: window and uid, or the guid.
    static HELD: RefCell<HashSet<(u32, u32, [u8; 16])>> = RefCell::default();
    /// The second window of a fake program.
    static SECOND: Cell<HWND> = Cell::new(HWND::default());
}
const ICON_GUID: u128 = 0x765723F8_3CA6_9317_DB00_473C3F03EB57;
static QUEUE: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Not a test: what the fake processes run.
#[test]
#[ignore = "the body of the fake processes"]
fn fake_process() {
    let Ok(role) = std::env::var(ROLE) else { return };
    let hwnd = match role.as_str() {
        "explorer" => window(w!("Shell_TrayWnd"), Some(explorer_proc)),
        _ => window(w!("Echo.FakeProgram"), Some(program_proc)),
    };
    // SAFETY: registers a message by name.
    CREATED.set(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
    let target = hwnd.0 as isize;
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            QUEUE.lock().unwrap().push_back(line);
            // SAFETY: posts to our own window.
            unsafe {
                let _ = PostMessageW(Some(HWND(target as *mut _)), WM_LINE, WPARAM(0), LPARAM(0));
            }
        }
        // The test is gone.
        std::process::exit(0);
    });
    say("ready");
    let mut m = MSG::default();
    // SAFETY: a plain message loop; the parent ends the process.
    unsafe {
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    }
}

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn front(hwnd: HWND) {
    // SAFETY: z-order of our own window.
    unsafe {
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

unsafe extern "system" fn explorer_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA => {
            // SAFETY: valid for the message, as documented for WM_COPYDATA.
            let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
            // SAFETY: as above.
            let b = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
            let at = |i: usize| b.get(i..i + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap()));
            if cds.dwData == protocol::COPYDATA_NOTIFY {
                say(&format!("icon {} uid {}", at(4), at(16)));
                if let Some(n) = parse_notify_data(b) {
                    let id = match n.guid {
                        Some(guid) => (0, 0, guid),
                        None => (n.hwnd as u32, n.uid, [0; 16]),
                    };
                    match n.op {
                        NotifyOp::Add => HELD.with_borrow_mut(|h| h.insert(id)),
                        NotifyOp::Delete => HELD.with_borrow_mut(|h| h.remove(&id)),
                        _ => false,
                    };
                }
                return LRESULT(1);
            }
            if cds.dwData == protocol::COPYDATA_ICON_POS {
                // A guid counts alone, as with the real one.
                let guid: [u8; 16] = b[24..40].try_into().unwrap();
                let id = if guid == [0; 16] { (at(16), at(20), guid) } else { (0, 0, guid) };
                let held = HELD.with_borrow(|h| h.contains(&id));
                say(&format!("where {held}"));
                return LRESULT(if held { 0x855 } else { 0 });
            }
            // APPBARDATA with 32-bit handles (40 bytes), the message, a shared block (8 bytes) and
            // who made it.
            let shared = u64::from(at(48)) | u64::from(at(52)) << 32;
            let (message, pid) = (at(40), at(56));
            say(&format!("appbar {message} begin"));
            std::thread::sleep(Duration::from_millis(APPBAR_MS));
            if message == ABM_QUERYPOS {
                // SAFETY: the sender allocated the block for this exchange: an APPBARDATA with
                // 32-bit handles, its rectangle 16 bytes in.
                unsafe {
                    let block = SHLockShared(HANDLE(shared as usize as *mut _), pid);
                    if block.is_null() {
                        say("no shared block");
                    } else {
                        (*block.byte_add(16).cast::<RECT>()).bottom -= TAKEN;
                        let _ = SHUnlockShared(block);
                    }
                }
            }
            say(&format!("appbar {message} end"));
            LRESULT(1)
        }
        WM_LINE => {
            while let Some(line) = QUEUE.lock().unwrap().pop_front() {
                match line.as_str() {
                    "front" => {
                        front(hwnd);
                        // SAFETY: static class name.
                        let first = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) };
                        say(&format!("front {}", first.is_ok_and(|f| f == hwnd)));
                    }
                    "forget" => HELD.with_borrow_mut(|h| h.clear()),
                    "restart" => {
                        // As the real one: a new window, on top, then the broadcast.
                        let new = window(w!("Shell_TrayWnd"), Some(explorer_proc));
                        front(new);
                        // SAFETY: our own old window; the broadcast stays on this desktop.
                        unsafe {
                            let _ = DestroyWindow(hwnd);
                            let _ = SendNotifyMessageW(HWND_BROADCAST, CREATED.get(), WPARAM(0), LPARAM(0));
                        }
                    }
                    _ => {}
                }
                say(&format!("did {line}"));
            }
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe extern "system" fn menu_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_WINDOWPOSCHANGED {
        // SAFETY: plain query of our own window.
        if unsafe {
            IsWindowVisible(hwnd).as_bool() && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
        } {
            say("lifted");
        }
    }
    if msg == WM_TIMER {
        // SAFETY: our own window.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
    // SAFETY: default handling.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 5,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: CALLBACK,
        // SAFETY: a stock icon.
        hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap(),
        ..Default::default()
    };
    for (to, from) in d.szTip.iter_mut().zip("Fake".encode_utf16()) {
        *to = from;
    }
    if std::env::var(ROLE).is_ok_and(|r| r.contains("guid")) {
        d.uFlags |= NIF_GUID;
        d.guidItem = GUID::from_u128(ICON_GUID);
    }
    d
}

unsafe extern "system" fn program_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let role = || std::env::var(ROLE).unwrap_or_default();
    if msg == CREATED.get() && msg != 0 {
        say("asked");
        if !role().starts_with("mute") {
            // SAFETY: a sized structure.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd));
            }
            say("answered");
        }
        return LRESULT(0);
    }
    if msg == CALLBACK {
        say(&format!("click {:#x}", lp.0 & 0xffff));
        if lp.0 as u32 & 0xffff == protocol::WM_RBUTTONUP {
            // Its menu: a plain window, not topmost, shown for a while.
            // SAFETY: a window of this thread and a timer that ends it.
            unsafe {
                let menu = window(w!("Echo.FakeMenu"), Some(menu_proc));
                let _ = SetWindowPos(menu, Some(HWND_NOTOPMOST), 200, 300, 120, 80, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                SetTimer(Some(menu), 1, 3000, None);
            }
        }
        return LRESULT(0);
    }
    if msg == WM_LINE {
        while let Some(line) = QUEUE.lock().unwrap().pop_front() {
            // SAFETY: sized structures that live for the calls.
            unsafe {
                match line.as_str() {
                    "add" => {
                        let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(hwnd));
                        say("added");
                    }
                    // Under a number of its own, as `RegisterWindowMessage` gives it.
                    "add registered" => {
                        let d = NOTIFYICONDATAW { uCallbackMessage: 0xC123, ..icon_data(hwnd) };
                        let _ = Shell_NotifyIconW(NIM_ADD, &d);
                        say("added");
                    }
                    "add second" => {
                        SECOND.set(window(w!("Echo.FakeSecond"), Some(program_proc)));
                        let _ = Shell_NotifyIconW(NIM_ADD, &icon_data(SECOND.get()));
                        say("added");
                    }
                    "close second" => {
                        let _ = DestroyWindow(SECOND.get());
                        say("closed");
                    }
                    "query" => {
                        let (ok, rc) = query_strip(hwnd);
                        say(&format!("strip {ok} {}", rc.bottom));
                    }
                    "del" => {
                        let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
                        say("deleted");
                    }
                    "where" => {
                        let id = NOTIFYICONIDENTIFIER {
                            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
                            hWnd: hwnd,
                            uID: 5,
                            guidItem: GUID::zeroed(),
                        };
                        match Shell_NotifyIconGetRect(&id) {
                            Ok(r) => say(&format!("at {} {} {} {}", r.left, r.top, r.right, r.bottom)),
                            Err(e) => say(&format!("nowhere {e}")),
                        }
                    }
                    _ => {}
                }
            }
        }
        return LRESULT(0);
    }
    // SAFETY: default handling.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
