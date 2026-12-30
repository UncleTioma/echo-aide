//! What the Start and Terminal buttons of the bar ask Windows for.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_LWIN,
};

/// Opens or closes the Windows Start menu by tapping Win. Our keyboard hook lets injected
/// keys through.
pub fn toggle_start() -> bool {
    if crate::quiet::quiet() {
        crate::quiet::blocked("keys", "Win", "");
        return true;
    }
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_LWIN, dwFlags: flags, ..Default::default() } },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    // SAFETY: initialised keyboard inputs with the structure's own size.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

pub fn open_quick_settings() -> bool {
    if crate::quiet::quiet() {
        crate::quiet::blocked("keys", "Win+A", "");
        return true;
    }
    let key = |vk: u16, flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: flags, ..Default::default() } },
    };
    let inputs = [
        key(VK_LWIN.0, KEYBD_EVENT_FLAGS(0)),
        key(0x41, KEYBD_EVENT_FLAGS(0)),
        key(0x41, KEYEVENTF_KEYUP),
        key(VK_LWIN.0, KEYEVENTF_KEYUP),
    ];
    // SAFETY: initialised keyboard inputs with the structure's own size.
    unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

/// Windows Terminal, else the classic console.
pub fn open_terminal() -> bool {
    crate::system_widgets::launch("wt.exe") || crate::system_widgets::launch("cmd.exe")
}
