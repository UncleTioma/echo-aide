//! Live window changes without polling: out-of-context WinEvent hooks plus the shell hook, on a
//! thread of their own. The sink is called on that thread and must only post a message and return.

use super::info::id_of;
use ::windows::core::{w, Error, PCWSTR};
use ::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, DispatchMessageW, GetMessageW,
    PostThreadMessageW, RegisterClassExW, RegisterShellHookWindow, RegisterWindowMessageW, TranslateMessage, MSG,
    WINDOW_EX_STYLE, WM_QUIT, WNDCLASSEXW, WS_POPUP,
};
use echo_core::apps::{WindowEvent, WindowId};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, RwLock};
use std::thread::JoinHandle;

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const OBJID_WINDOW: i32 = 0;
const HSHELL_REDRAW: usize = 6;
const HSHELL_FLASH: usize = 0x8006;

/// One compact change message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Window {
        event: WindowEvent,
        hwnd: WindowId,
    },
    /// `HSHELL_FLASH` (`on`) or the end of it (`HSHELL_REDRAW`).
    Flash {
        hwnd: WindowId,
        on: bool,
    },
}

type Sink = Arc<dyn Fn(Change) + Send + Sync>;

static SINK: RwLock<Option<Sink>> = RwLock::new(None);
static SHELL_MSG: AtomicU32 = AtomicU32::new(0);
/// Last forwarded (event, hwnd) of the idempotent kinds: Windows repeats them in bursts.
static LAST: Mutex<(u32, isize)> = Mutex::new((0, 0));

fn emit(c: Change) {
    if let Ok(g) = SINK.read() {
        if let Some(s) = g.as_ref() {
            s(c);
        }
    }
}

fn map_event(event: u32) -> Option<WindowEvent> {
    Some(match event {
        EVENT_SYSTEM_FOREGROUND => WindowEvent::Foreground,
        EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND | EVENT_OBJECT_CLOAKED | EVENT_OBJECT_UNCLOAKED => {
            WindowEvent::StateChanged
        }
        EVENT_OBJECT_CREATE | EVENT_OBJECT_SHOW => WindowEvent::Shown,
        EVENT_OBJECT_DESTROY | EVENT_OBJECT_HIDE => WindowEvent::Hidden,
        EVENT_OBJECT_NAMECHANGE => WindowEvent::Renamed,
        _ => return None,
    })
}

unsafe extern "system" fn win_event(
    _h: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    idobject: i32,
    idchild: i32,
    _t: u32,
    _ms: u32,
) {
    // Only the window object itself; menus, carets and children report through the same events.
    if hwnd.0.is_null() || idobject != OBJID_WINDOW || idchild != 0 {
        return;
    }
    let Some(ev) = map_event(event) else { return };
    if ev != WindowEvent::Renamed {
        if let Ok(mut last) = LAST.lock() {
            if *last == (event, hwnd.0 as isize) {
                return;
            }
            *last = (event, hwnd.0 as isize);
        }
    }
    emit(Change::Window { event: ev, hwnd: id_of(hwnd) });
}

unsafe extern "system" fn hook_wndproc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shell = SHELL_MSG.load(Ordering::Relaxed);
    if shell != 0 && msg == shell {
        match wp.0 {
            8 => crate::uiloop::post(crate::uiloop::Event::SystemChanged), // HSHELL_LANGUAGE
            HSHELL_FLASH => emit(Change::Flash { hwnd: lp.0 as usize as WindowId, on: true }),
            HSHELL_REDRAW => emit(Change::Flash { hwnd: lp.0 as usize as WindowId, on: false }),
            _ => {}
        }
        return LRESULT(0);
    }
    // SAFETY: default handling for everything else.
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

/// Owns the watcher thread; dropping it stops the hooks.
pub struct Watcher {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Starts watching. Only one watcher per process is supported (the hooks have no user data).
    pub fn start(sink: impl Fn(Change) + Send + Sync + 'static) -> ::windows::core::Result<Watcher> {
        {
            let mut g = SINK.write().map_err(|_| Error::from_hresult(::windows::core::HRESULT(-2147467259)))?;
            if g.is_some() {
                return Err(Error::from_hresult(::windows::core::HRESULT(-2147024713)));
                // already exists
            }
            *g = Some(Arc::new(sink));
        }
        let (tx, rx) = mpsc::channel::<::windows::core::Result<u32>>();
        let join = std::thread::Builder::new()
            .name("echo-window-watcher".into())
            .spawn(move || run(tx))
            .map_err(|_| Error::from_hresult(::windows::core::HRESULT(-2147467259)))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(Watcher { thread_id, join: Some(join) }),
            Ok(Err(e)) => {
                let _ = join.join();
                clear_sink();
                Err(e)
            }
            Err(_) => {
                clear_sink();
                Err(Error::from_hresult(::windows::core::HRESULT(-2147467259)))
            }
        }
    }
}

fn clear_sink() {
    if let Ok(mut g) = SINK.write() {
        *g = None;
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: posts WM_QUIT to a thread that runs our message loop.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        clear_sink();
    }
}

fn run(ready: mpsc::Sender<::windows::core::Result<u32>>) {
    // SAFETY: Win32 setup on this thread; every handle is released before the thread ends.
    unsafe {
        let setup = (|| -> ::windows::core::Result<(HWND, Vec<HWINEVENTHOOK>)> {
            let hinst = GetModuleHandleW(None)?;
            let class = w!("EchoShellHookWindow");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(hook_wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            // A second start in one process finds the class registered; that is fine.
            RegisterClassExW(&wc);
            // A hidden top-level popup (a message-only window does not get shell hook messages).
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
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
            )?;
            SHELL_MSG.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
            let _ = RegisterShellHookWindow(hwnd);
            let ranges = [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
                (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
                (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
            ];
            let mut hooks = Vec::new();
            for (lo, hi) in ranges {
                let h = SetWinEventHook(lo, hi, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT);
                if h.0.is_null() {
                    for h in hooks {
                        let _ = UnhookWinEvent(h);
                    }
                    let _ = DestroyWindow(hwnd);
                    return Err(Error::from_thread());
                }
                hooks.push(h);
            }
            Ok((hwnd, hooks))
        })();
        let (hwnd, hooks) = match setup {
            Ok(v) => {
                let _ = ready.send(Ok(GetCurrentThreadId()));
                v
            }
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for h in hooks {
            let _ = UnhookWinEvent(h);
        }
        let _ = DeregisterShellHookWindow(hwnd);
        let _ = DestroyWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_mapping() {
        assert_eq!(map_event(EVENT_OBJECT_SHOW), Some(WindowEvent::Shown));
        assert_eq!(map_event(EVENT_OBJECT_DESTROY), Some(WindowEvent::Hidden));
        assert_eq!(map_event(EVENT_OBJECT_CLOAKED), Some(WindowEvent::StateChanged));
        assert_eq!(map_event(EVENT_SYSTEM_FOREGROUND), Some(WindowEvent::Foreground));
        assert_eq!(map_event(0x8004), None);
    }
}
