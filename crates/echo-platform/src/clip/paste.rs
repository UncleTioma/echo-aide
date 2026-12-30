//! Pasting into the window the user came from, and only into that one.

use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
    VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW};

use crate::screen::clipboard::set_formats;
use crate::windows::{info, Process};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Pasted,
    /// On the clipboard because the user asked for that.
    Copied,
    /// On the clipboard; the program runs as administrator and takes no keys from us.
    Elevated,
    /// On the clipboard; the window did not come to the front.
    NotInFront,
    /// Another program keeps the clipboard locked: nothing happened.
    Busy,
}

/// What pasting needs of Windows, so its order can be tested.
pub trait Desk {
    fn write(&self, formats: &[(u16, Vec<u8>)]) -> bool;
    fn front(&self) -> isize;
    fn elevated(&self, window: isize) -> bool;
    /// Keys that would turn Ctrl+V into something else, or repeat in the other window.
    fn keys_down(&self) -> bool;
    fn send_paste(&self) -> bool;
    fn wait(&self, ms: u64);
}

/// `target` has been asked to the front already, by the thread that owned it before.
pub fn paste(desk: &dyn Desk, target: Option<isize>, formats: &[(u16, Vec<u8>)]) -> Outcome {
    if !desk.write(formats) {
        return Outcome::Busy;
    }
    let Some(target) = target else { return Outcome::NotInFront };
    if desk.elevated(target) {
        return Outcome::Elevated;
    }
    // About a second and a half: a key held for longer means the user is doing something else.
    for _ in 0..75 {
        if desk.front() == target && !desk.keys_down() {
            // The window needs a moment to give the focus to its text field.
            desk.wait(30);
            if desk.front() == target && !desk.keys_down() {
                return if desk.send_paste() { Outcome::Pasted } else { Outcome::NotInFront };
            }
        }
        desk.wait(20);
    }
    Outcome::NotInFront
}

pub struct Desktop;

impl Desk for Desktop {
    fn write(&self, formats: &[(u16, Vec<u8>)]) -> bool {
        (0..4).any(|i| {
            self.wait(i * 60);
            set_formats(formats).is_ok()
        })
    }

    fn front(&self) -> isize {
        info::foreground() as isize
    }

    fn elevated(&self, window: isize) -> bool {
        elevated(window)
    }

    fn keys_down(&self) -> bool {
        // Shift, Ctrl, Alt, both Windows keys, Enter.
        // SAFETY: plain key state queries.
        [0x10, 0x11, 0x12, 0x5b, 0x5c, 0x0d].iter().any(|vk| unsafe { GetAsyncKeyState(*vk) } < 0)
    }

    fn send_paste(&self) -> bool {
        if crate::quiet::quiet() {
            crate::quiet::blocked("keys", "paste", "");
            return true;
        }
        let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() },
                    ..Default::default()
                },
            },
        };
        let input = [key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)];
        // SAFETY: initialized keyboard events.
        unsafe { SendInput(&input, size_of::<INPUT>() as i32) == input.len() as u32 }
    }

    fn wait(&self, ms: u64) {
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }
}

/// `None` when Windows does not let us look at the token.
fn token_elevated(process: HANDLE) -> Option<bool> {
    // SAFETY: the token is closed after one read into a struct of the right size.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0;
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        let read = GetTokenInformation(token, TokenElevation, Some((&raw mut info).cast()), size, &mut len);
        let _ = CloseHandle(token);
        read.is_ok().then_some(info.TokenIsElevated != 0)
    }
}

/// Whether the window's program runs as administrator while Echo does not: Windows then drops our
/// keys and drags on the floor without a word.
pub fn elevated(window: isize) -> bool {
    // SAFETY: the pseudo handle of this process needs no closing.
    if token_elevated(unsafe { GetCurrentProcess() }) == Some(true) {
        return false;
    }
    match info::window_pid(window as _) {
        0 => false,
        // Another user's or a protected process does not even open.
        pid => Process::open(pid).is_none_or(|p| token_elevated(p.0).unwrap_or(true)),
    }
}

/// The front window if a paste can go there: not a panel of ours or of the taskbar, which would
/// only stand between the user and their document. `fields` are windows of ours that are typed into.
pub fn paste_target(fields: &[isize]) -> Option<isize> {
    let front = info::foreground();
    if front == 0 {
        return None;
    }
    if fields.contains(&(front as isize)) {
        return Some(front as isize);
    }
    // SAFETY: plain query; a dead window answers 0.
    let style = unsafe { GetWindowLongPtrW(info::hwnd(front), GWL_EXSTYLE) } as u32;
    let panel = style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
    let ours = info::window_pid(front) == std::process::id();
    let shell = matches!(info::class_name(front).as_str(), "Shell_TrayWnd" | "Shell_SecondaryTrayWnd");
    (!(ours && panel) && !shell).then_some(front as isize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Fake {
        front: Cell<isize>,
        elevated: bool,
        locked: bool,
        /// Waits until the keys are up, and until something else takes the front.
        keys_for: Cell<i32>,
        stolen_after: Cell<i32>,
        log: RefCell<Vec<&'static str>>,
    }

    impl Desk for Fake {
        fn write(&self, _: &[(u16, Vec<u8>)]) -> bool {
            self.log.borrow_mut().push("write");
            !self.locked
        }
        fn front(&self) -> isize {
            self.front.get()
        }
        fn elevated(&self, _: isize) -> bool {
            self.elevated
        }
        fn keys_down(&self) -> bool {
            self.keys_for.get() > 0
        }
        fn send_paste(&self) -> bool {
            assert!(self.front.get() == 7 && self.keys_for.get() <= 0);
            self.log.borrow_mut().push("keys");
            true
        }
        fn wait(&self, _: u64) {
            self.keys_for.set(self.keys_for.get() - 1);
            self.stolen_after.set(self.stolen_after.get() - 1);
            if self.stolen_after.get() == 0 {
                self.front.set(99);
            }
        }
    }

    fn run(desk: &Fake) -> (Outcome, Vec<&'static str>) {
        (paste(desk, Some(7), &[]), desk.log.take())
    }

    #[test]
    fn keys_go_out_only_to_the_window_in_front() {
        let ok = Fake { front: 7.into(), keys_for: 5.into(), ..Default::default() };
        assert_eq!(run(&ok), (Outcome::Pasted, vec!["write", "keys"]));
        let other = Fake { front: 8.into(), ..Default::default() };
        assert_eq!(run(&other), (Outcome::NotInFront, vec!["write"]));
        // Another window jumps in between the check and the keys.
        let stolen = Fake { front: 7.into(), stolen_after: 1.into(), ..Default::default() };
        assert_eq!(run(&stolen), (Outcome::NotInFront, vec!["write"]));
        let held = Fake { front: 7.into(), keys_for: 9999.into(), ..Default::default() };
        assert_eq!(run(&held).0, Outcome::NotInFront);
    }

    #[test]
    fn what_cannot_be_pasted_stays_on_the_clipboard() {
        let admin = Fake { front: 7.into(), elevated: true, ..Default::default() };
        assert_eq!(run(&admin), (Outcome::Elevated, vec!["write"]));
        let locked = Fake { front: 7.into(), locked: true, ..Default::default() };
        assert_eq!(run(&locked), (Outcome::Busy, vec!["write"]));
        let nowhere = Fake::default();
        assert_eq!((paste(&nowhere, None, &[]), nowhere.log.take()), (Outcome::NotInFront, vec!["write"]));
        // The test process and its own window-less self.
        assert!(!elevated(0));
    }
}
