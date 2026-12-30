//! Runs a drag out of Echo inside a dispatched message, so that the loop keeps getting turns
//! while Windows holds the thread.

use std::cell::{Cell, RefCell};

use echo_gfx::windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
    },
};
use echo_platform::{
    clip::drag::{self, DragEnd},
    uiloop::{self, Event},
    warn,
};

pub type Formats = Vec<(u16, Vec<u8>)>;

const WM_DRAG: u32 = WM_APP + 90;

thread_local! {
    /// A message-only window, made for the first drag and kept.
    static HOST: Cell<Option<HWND>> = const { Cell::new(None) };
    static WAITING: RefCell<Option<Formats>> = const { RefCell::new(None) };
    static ENDED: Cell<Option<DragEnd>> = const { Cell::new(None) };
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DRAG {
        if let Some(formats) = WAITING.take() {
            ENDED.set(Some(drag::run(&formats)));
            uiloop::post(Event::WorkerReady);
        }
        return LRESULT(0);
    }
    // SAFETY: the same arguments, on the window's thread.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn host() -> Result<HWND> {
    if let Some(hwnd) = HOST.get() {
        return Ok(hwnd);
    }
    // SAFETY: a static class and a message-only window that lives as long as its thread.
    let hwnd = unsafe {
        let instance = GetModuleHandleW(None)?;
        let name = w!("Echo.DragHost");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            lpszClassName: name,
            ..Default::default()
        });
        CreateWindowExW(
            Default::default(),
            name,
            name,
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )?
    };
    HOST.set(Some(hwnd));
    Ok(hwnd)
}

fn left_down() -> bool {
    // SAFETY: plain queries. The state is of the physical buttons, which may be swapped.
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { 2 } else { 1 };
        GetAsyncKeyState(key) < 0
    }
}

/// False when the button was let go while the data was being prepared.
pub fn start(formats: Formats) -> bool {
    if !left_down() && !echo_platform::quiet::quiet() {
        return false;
    }
    ENDED.set(None);
    WAITING.set(Some(formats));
    // SAFETY: a message to our own window.
    let posted = host().and_then(|h| unsafe { PostMessageW(Some(h), WM_DRAG, WPARAM(0), LPARAM(0)) });
    if let Err(e) = &posted {
        warn!("drag: {e}");
        WAITING.set(None);
    }
    posted.is_ok()
}

/// How the last drag ended, once.
pub fn take_end() -> Option<DragEnd> {
    ENDED.take()
}
