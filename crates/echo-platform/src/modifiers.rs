//! Modifier keys held right now, for windows that never take the keyboard.

use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MENU, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};

pub fn alt_down() -> bool {
    // SAFETY: reads the asynchronous key state only.
    unsafe { GetAsyncKeyState(i32::from(VK_MENU.0)) < 0 }
}

/// The button that clicks, which is the right one for swapped buttons.
pub fn primary_button_down() -> bool {
    // SAFETY: reads a system metric and the asynchronous key state only.
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(i32::from(key.0)) < 0
    }
}
