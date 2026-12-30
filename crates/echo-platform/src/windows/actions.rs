//! Window actions. Always posted, never sent: a hung app must not hang the bar.

use super::info::{hwnd, is_minimized};
use ::windows::Win32::Foundation::{LPARAM, WPARAM};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetLastActivePopup, IsWindow, IsWindowVisible, PostMessageW, SetForegroundWindow, SC_CLOSE, SC_MINIMIZE,
    SC_RESTORE, WM_SYSCOMMAND,
};
use echo_core::apps::WindowId;

fn post_syscommand(id: WindowId, cmd: u32) -> bool {
    if crate::quiet::quiet() {
        crate::quiet::blocked("syscommand", &format!("{id:?}"), &format!("{cmd:#x}"));
        return true;
    }
    // SAFETY: PostMessage copies its arguments; a dead handle just fails.
    unsafe { PostMessageW(Some(hwnd(id)), WM_SYSCOMMAND, WPARAM(cmd as usize), LPARAM(0)) }.is_ok()
}

pub fn exists(id: WindowId) -> bool {
    // SAFETY: plain query.
    unsafe { IsWindow(Some(hwnd(id))) }.as_bool()
}

/// Restores a minimized window and brings it (or its open modal dialog) to the front. `false`
/// when the window is gone or Windows refused the focus change.
pub fn activate(id: WindowId) -> bool {
    if !exists(id) {
        return false;
    }
    if crate::quiet::quiet() {
        crate::quiet::blocked("activate", &format!("{id:?}"), "");
        return true;
    }
    if is_minimized(id) {
        post_syscommand(id, SC_RESTORE);
    }
    // SAFETY: plain queries; neither waits for the target's thread.
    unsafe {
        let popup = GetLastActivePopup(hwnd(id));
        let target = if IsWindowVisible(popup).as_bool() { popup } else { hwnd(id) };
        SetForegroundWindow(target).as_bool()
    }
}

pub fn minimize(id: WindowId) -> bool {
    post_syscommand(id, SC_MINIMIZE)
}

/// Asks the window to close (the same as its close button).
pub fn close(id: WindowId) -> bool {
    post_syscommand(id, SC_CLOSE)
}
