//! Hidden message-only window: receives commands from other copies via `WM_COPYDATA`.

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use windows::core::{Error, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowExW, GetMessageW, GetWindowLongPtrW,
    PostQuitMessage, RegisterClassExW, SendMessageTimeoutW, SetWindowLongPtrW, TranslateMessage, CREATESTRUCTW,
    GWLP_USERDATA, HWND_MESSAGE, MSG, SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA, WM_NCCREATE,
    WM_NCDESTROY, WNDCLASSEXW,
};

/// Called on the window's thread with `(dwData, bytes)` of each `WM_COPYDATA`.
pub type Handler = Box<dyn Fn(usize, &[u8])>;

pub struct MessageWindow(HWND);

impl MessageWindow {
    pub fn create(class: &str, handler: Handler) -> windows::core::Result<MessageWindow> {
        let class_w = wide(class);
        // SAFETY: plain Win32 calls; every pointer passed outlives its call.
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(class_w.as_ptr()),
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                return Err(Error::from_thread());
            }
            // The window owns the handler; freed in WM_NCDESTROY.
            let state = Box::into_raw(Box::new(handler));
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst.into()),
                Some(state as *const c_void),
            );
            Ok(MessageWindow(hwnd?))
        }
    }
}

impl Drop for MessageWindow {
    fn drop(&mut self) {
        // SAFETY: we created this window on this thread.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            // SAFETY: for WM_NCCREATE lParam points to a CREATESTRUCTW.
            let cs = unsafe { &*(lp.0 as *const CREATESTRUCTW) };
            // SAFETY: stores the pointer we passed to CreateWindowExW.
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize) };
        }
        WM_COPYDATA => {
            // SAFETY: GWLP_USERDATA holds the Box<Handler> until WM_NCDESTROY.
            let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Handler;
            if !p.is_null() && lp.0 != 0 {
                // SAFETY: for WM_COPYDATA lParam points to a COPYDATASTRUCT valid during the call.
                let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
                let bytes: &[u8] = if cds.lpData.is_null() || cds.cbData == 0 {
                    &[]
                } else {
                    // SAFETY: lpData/cbData describe a readable buffer owned by the sender's message.
                    unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) }
                };
                // SAFETY: p is valid, see above. A panic must not unwind through extern "system".
                let handler = unsafe { &*p };
                let ok = catch_unwind(AssertUnwindSafe(|| handler(cds.dwData, bytes))).is_ok();
                return LRESULT(ok as isize);
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // SAFETY: take the Box back exactly once and clear the slot.
            let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Handler;
            if !p.is_null() {
                // SAFETY: created by Box::into_raw in `create`.
                drop(unsafe { Box::from_raw(p) });
            }
        }
        _ => {}
    }
    // SAFETY: default handling of the same message.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Finds the message window of another copy.
pub fn find(class: &str) -> Option<HWND> {
    let class_w = wide(class);
    // SAFETY: class_w is NUL-terminated and outlives the call.
    unsafe { FindWindowExW(Some(HWND_MESSAGE), None, PCWSTR(class_w.as_ptr()), PCWSTR::null()).ok() }
}

/// Lets the owner of `target` bring its windows forward.
pub fn allow_foreground(target: HWND) {
    let mut pid = 0;
    // SAFETY: `pid` is a valid out value; a dead window leaves it zero.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(target, Some(&mut pid)) };
    if pid != 0 {
        // SAFETY: only grants a right this process may or may not have.
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid) };
    }
}

/// Sends `bytes` with tag `tag`; true if the receiver handled it within `timeout_ms`.
pub fn send(target: HWND, tag: usize, bytes: &[u8], timeout_ms: u32) -> bool {
    let cds = COPYDATASTRUCT { dwData: tag, cbData: bytes.len() as u32, lpData: bytes.as_ptr() as *mut c_void };
    let mut result = 0usize;
    // SAFETY: cds and bytes live until SendMessageTimeoutW returns (it is synchronous).
    let r = unsafe {
        SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&cds as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            timeout_ms,
            Some(&mut result),
        )
    };
    r.0 != 0 && result != 0
}

/// Blocks in `GetMessageW` until `request_quit`; returns the exit code.
pub fn run_message_loop() -> i32 {
    let mut msg = MSG::default();
    loop {
        // SAFETY: msg is a valid out buffer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        match r.0 {
            0 => return msg.wParam.0 as i32,
            -1 => return 1,
            _ => {
                // SAFETY: msg was filled by GetMessageW.
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

/// Ends `run_message_loop` of the calling thread.
pub fn request_quit(code: i32) {
    // SAFETY: only posts WM_QUIT to this thread's queue.
    unsafe { PostQuitMessage(code) };
}
