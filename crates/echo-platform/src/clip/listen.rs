//! Hears that the clipboard changed and reads it, on a thread of its own: a program that is slow to
//! deliver what it copied holds up nothing but this thread.

use std::cell::RefCell;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use echo_core::clip::settle_ms;
use windows::core::w;
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CountClipboardFormats, GetClipboardData, GetClipboardOwner, IsClipboardFormatAvailable,
    RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::GlobalSize;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, IsHungAppWindow, KillTimer,
    PostThreadMessageW, RegisterClassW, SetTimer, HWND_MESSAGE, MSG, WM_CLIPBOARDUPDATE, WM_QUIT, WM_TIMER, WNDCLASSW,
};

use super::formats::{read, Content, Format, Read, Source};
use crate::screen::clipboard::{read_hglobal_bytes, ClipboardGuard};
use crate::windows::info;

pub struct Copied {
    pub content: Content,
    /// The program's name for people.
    pub source: String,
    /// Its file name in lower case, without the extension.
    pub exe: String,
    pub at: i64,
    /// When a screenshot key was last pressed; 0 for never.
    pub key_at: i64,
}

type OnCopy = Box<dyn Fn(Copied) + Send>;

struct State {
    on: OnCopy,
    burst: Option<Instant>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The real clipboard, open for reading.
struct Board(#[allow(dead_code)] ClipboardGuard);

impl Source for Board {
    fn has(&self, format: Format) -> bool {
        let id = format.id();
        // SAFETY: plain query.
        id != 0 && unsafe { IsClipboardFormatAvailable(u32::from(id)) }.is_ok()
    }

    fn bytes(&self, format: Format, max: usize) -> Option<Vec<u8>> {
        // SAFETY: the clipboard is open while `self` lives; the handle stays the clipboard's.
        unsafe {
            let memory = HGLOBAL(GetClipboardData(u32::from(format.id())).ok()?.0);
            (GlobalSize(memory) <= max).then(|| read_hglobal_bytes(memory, 0).ok()).flatten()
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Name for people and lower-case file stem of the program behind a window.
pub fn program(window: isize) -> (String, String) {
    let (ident, _, _) = info::identify(window as _);
    let stem = std::path::Path::new(&ident.exe_path).file_stem().map(|s| s.to_string_lossy().into_owned());
    let stem = stem.unwrap_or_default();
    let name = info::display_name(&ident);
    (if name.is_empty() { stem.clone() } else { name }, stem.to_lowercase())
}

fn read_clipboard() -> Option<Copied> {
    // SAFETY: plain queries.
    let owner = unsafe {
        if CountClipboardFormats() == 0 {
            return None;
        }
        GetClipboardOwner().unwrap_or_default()
    };
    // SAFETY: as above. Data that a hung program promised would never come.
    if !owner.is_invalid() && unsafe { IsHungAppWindow(owner) }.as_bool() {
        return None;
    }
    let window = if owner.is_invalid() { info::foreground() as isize } else { owner.0 as isize };
    // Someone else may be reading: a few short tries, then this copy is let go.
    let board = (0..6).find_map(|i| {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(40 * i));
        }
        ClipboardGuard::open().ok().map(Board)
    })?;
    let Read::Content(content) = read(&board) else { return None };
    drop(board);
    let (source, exe) = program(window);
    Some(Copied { content, source, exe, at: now_ms(), key_at: crate::keys::screenshot_key_at() })
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CLIPBOARDUPDATE => STATE.with_borrow_mut(|s| {
            let Some(s) = s else { return };
            let first = *s.burst.get_or_insert_with(Instant::now);
            // SAFETY: a timer of our own window; setting it again moves it.
            unsafe { SetTimer(Some(hwnd), 1, settle_ms(first.elapsed().as_millis() as u64), None) };
        }),
        WM_TIMER => {
            // SAFETY: the timer above.
            let _ = unsafe { KillTimer(Some(hwnd), 1) };
            STATE.with_borrow_mut(|s| s.as_mut().map(|s| s.burst = None));
            // Not borrowed while reading: waiting for the data may bring another change in here.
            if let Some(copied) = read_clipboard() {
                STATE.with_borrow(|s| s.as_ref().map(|s| (s.on)(copied)));
            }
        }
        // SAFETY: default handling.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn listen(on: OnCopy, ready: std::sync::mpsc::SyncSender<u32>) -> windows::core::Result<()> {
    // SAFETY: class and message-only window of this thread; the listener goes before the window.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("Echo.ClipboardListener");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            Default::default(),
            class,
            None,
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )?;
        STATE.with_borrow_mut(|s| *s = Some(State { on, burst: None }));
        AddClipboardFormatListener(hwnd)?;
        let _ = ready.send(GetCurrentThreadId());
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
        let _ = RemoveClipboardFormatListener(hwnd);
        STATE.with_borrow_mut(|s| *s = None);
        DestroyWindow(hwnd)
    }
}

/// Listens until dropped.
pub struct Listener(u32);

impl Listener {
    /// `None` in tests, which must not look at the user's clipboard, and when Windows refuses.
    pub fn start(on: OnCopy) -> Option<Listener> {
        if crate::quiet::quiet() {
            crate::quiet::blocked("clipboard", "listen", "");
            return None;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let run = move || {
            if let Err(e) = listen(on, tx) {
                crate::warn!("clipboard listener: {e}");
            }
        };
        std::thread::Builder::new().name("echo-clip-listen".into()).spawn(run).ok()?;
        rx.recv().ok().map(Listener)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Not joined: it may be waiting for another program's data.
        // SAFETY: a message to our own thread; it fails harmlessly when the thread is gone.
        let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}
