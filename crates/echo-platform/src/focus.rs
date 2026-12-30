//! Moving the keyboard between our windows and the user's.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetForegroundWindow, GetShellWindow, GetWindowLongPtrW, IsIconic, IsWindowVisible,
    SetForegroundWindow, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, WS_EX_NOACTIVATE,
};

use echo_core::keys::{self, Chord};

/// Brings our window to the front. A program that did not get the last input is refused, so an
/// unused key is sent first and the call repeated.
pub fn take(window: HWND) -> bool {
    if crate::quiet::in_test() {
        crate::quiet::blocked("focus", &format!("{:?}", window.0), "");
        return false;
    }
    // SAFETY: activation of our own window.
    let front = || unsafe {
        let _ = SetForegroundWindow(window);
        GetForegroundWindow() == window
    };
    if front() {
        return true;
    }
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(keys::VK_MASK),
                dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                ..Default::default()
            },
        },
    };
    // SAFETY: two initialized keyboard events; our hook passes injected input.
    unsafe { SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32) };
    front()
}

/// Returns the keyboard to `window`, or to the desktop when it is gone or minimized: an
/// invisible hold on the keyboard by the bar would be worse.
pub fn give_back(window: isize) {
    if crate::quiet::in_test() {
        crate::quiet::blocked("focus-back", &window.to_string(), "");
        return;
    }
    let window = HWND(window as *mut _);
    // SAFETY: queries and activation; a dead handle answers false.
    unsafe {
        let usable = IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool();
        if !usable || !SetForegroundWindow(window).as_bool() {
            let _ = SetForegroundWindow(GetShellWindow());
        }
    }
}

/// The top-level window a click at this screen pixel will activate, if it activates any.
pub fn activated_by_click(x: i32, y: i32) -> Option<isize> {
    // SAFETY: plain queries.
    unsafe {
        let root = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
        let takes = !root.0.is_null() && GetWindowLongPtrW(root, GWL_EXSTYLE) & WS_EX_NOACTIVATE.0 as isize == 0;
        takes.then_some(root.0 as isize)
    }
}

/// Whether no program has registered the chord as its hot key. The registration is dropped at
/// once: it only asks.
pub fn chord_free(chord: Chord) -> bool {
    const PROBE_ID: i32 = 0x4543;
    let mods = [
        (keys::MOD_WIN, MOD_WIN),
        (keys::MOD_CTRL, MOD_CONTROL),
        (keys::MOD_ALT, MOD_ALT),
        (keys::MOD_SHIFT, MOD_SHIFT),
    ]
    .into_iter()
    .filter(|(bit, _)| chord.mods & bit != 0)
    .fold(MOD_NOREPEAT, |all: HOT_KEY_MODIFIERS, (_, m)| all | m);
    // SAFETY: a thread hot key, removed before anything can be posted for it.
    unsafe {
        let free = RegisterHotKey(None, PROBE_ID, mods, u32::from(chord.key)).is_ok();
        if free {
            let _ = UnregisterHotKey(None, PROBE_ID);
        }
        free
    }
}
