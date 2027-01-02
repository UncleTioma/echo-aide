//! Thin hook adapter; all key ownership decisions belong to the core state machine.
use echo_core::keys::{Action, Binding, Decision, KeyEvent, KeyMachine, LayoutSwitch};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::{cell::RefCell, sync::mpsc, thread::JoinHandle};
use windows::core::Result;
use windows::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        },
        WindowsAndMessaging::*,
    },
};
static KEY_EPOCH: AtomicU64 = AtomicU64::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static SUSPENDED: AtomicBool = AtomicBool::new(false);
static ESCAPE: AtomicBool = AtomicBool::new(false);
/// Unix milliseconds of the last PrtScn or Win+Shift+S.
static SCREENSHOT_AT: AtomicI64 = AtomicI64::new(0);

pub fn screenshot_key_at() -> i64 {
    SCREENSHOT_AT.load(Ordering::Relaxed)
}

/// PrtScn, or S while Win and Shift are down.
fn note_screenshot(vk: u32) {
    // SAFETY: plain queries.
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    if vk == 0x2C || vk == 0x53 && down(0x10) && (down(0x5B) || down(0x5C)) {
        SCREENSHOT_AT.store(crate::clip::listen::now_ms(), Ordering::Relaxed);
    }
}
/// While on, a bare Esc is swallowed and posts `VoiceCancel`.
pub fn capture_escape(on: bool) {
    ESCAPE.store(on, Ordering::Relaxed);
}
pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}
/// While on, every key passes through: a hotkey field is reading a new binding.
pub fn suspend(on: bool) {
    SUSPENDED.store(on, Ordering::Relaxed);
}

pub fn epoch() -> u64 {
    KEY_EPOCH.load(Ordering::Relaxed)
}

thread_local! {
    static MACHINE: RefCell<Option<KeyMachine>> = const { RefCell::new(None) };
    static LAYOUT_SWITCH: RefCell<LayoutSwitch> = const { RefCell::new(LayoutSwitch::new()) };
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && !SUSPENDED.load(Ordering::Relaxed) {
        // SAFETY: Windows supplies a KBDLLHOOKSTRUCT for a nonnegative hook code.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        if !k.flags.contains(LLKHF_INJECTED) && (wp.0 == WM_KEYDOWN as usize || wp.0 == WM_SYSKEYDOWN as usize) {
            KEY_EPOCH.fetch_add(1, Ordering::Relaxed);
        }
        let down = wp.0 == WM_KEYDOWN as usize || wp.0 == WM_SYSKEYDOWN as usize;
        if down {
            note_screenshot(k.vkCode);
        }
        if crate::volume_keys::filter(k.vkCode, down, k.time) {
            return LRESULT(1);
        }
        let ev = KeyEvent { vk: k.vkCode as u16, down, injected: k.flags.contains(LLKHF_INJECTED), time_ms: k.time };
        if !ev.injected {
            // SAFETY: queries key state; the current event has not updated it yet.
            let real_down = |vk: u16| {
                vk == ev.vk
                    || !matches!(vk, 0x10..=0x12 | 0x5b..=0x5c | 0xa0..=0xa5)
                    || unsafe { GetAsyncKeyState(i32::from(vk)) } < 0
            };
            LAYOUT_SWITCH.with(|l| l.borrow_mut().resync(&real_down));
        }
        let layout_hint = LAYOUT_SWITCH.with(|l| l.borrow_mut().handle(ev));
        let outcome = MACHINE.with(|m| {
            let mut m = m.borrow_mut();
            let m = m.as_mut()?;
            m.set_escape(ESCAPE.load(Ordering::Relaxed).then_some(Action::CancelVoice));
            if !ev.injected {
                // Suppressed character presses never reach the OS async state. Only reconcile modifiers.
                // SAFETY: queries key state; the current event has not updated it yet.
                m.resync(&|vk| {
                    vk == ev.vk
                        || !matches!(vk, 0x10..=0x12 | 0x5b..=0x5c | 0xa0..=0xa5)
                        || unsafe { GetAsyncKeyState(i32::from(vk)) } < 0
                });
            }
            Some(m.handle(ev))
        });
        let swallowed = outcome
            .as_ref()
            .is_some_and(|out| matches!(out.decision, Decision::Swallow | Decision::SwallowAndInject(_)));
        if layout_hint && !swallowed {
            crate::uiloop::post(crate::uiloop::Event::LayoutSwitchHint);
        }
        if let Some(out) = outcome {
            if let Decision::PassAndInject(keys) | Decision::SwallowAndInject(keys) = &out.decision {
                let input: Vec<_> = keys
                    .iter()
                    .map(|k| INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(k.vk),
                                dwFlags: if k.down { Default::default() } else { KEYEVENTF_KEYUP },
                                ..Default::default()
                            },
                        },
                    })
                    .collect();
                // SAFETY: input contains initialized keyboard events; injected events bypass the machine.
                unsafe { SendInput(&input, std::mem::size_of::<INPUT>() as i32) };
            }
            for a in out.actions {
                match a.action {
                    Action::ToggleSpotlight if a.pressed => {
                        crate::uiloop::post(crate::uiloop::Event::SpotlightToggle(std::time::Instant::now()))
                    }
                    Action::ToggleInput if a.pressed => crate::uiloop::post(crate::uiloop::Event::PillInputToggle),
                    Action::ToggleClipboard if a.pressed => {
                        crate::uiloop::post(crate::uiloop::Event::ClipboardShow { shelf: false })
                    }
                    Action::ToggleVoice if a.pressed => crate::uiloop::post(crate::uiloop::Event::VoiceToggle),
                    Action::CancelVoice if a.pressed => crate::uiloop::post(crate::uiloop::Event::VoiceCancel),
                    _ => {}
                }
            }
            if swallowed {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: untouched hook arguments are forwarded to the next hook.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

pub struct Keys {
    id: u32,
    thread: Option<JoinHandle<()>>,
}
impl Keys {
    /// The bindings come from [`echo_core::hotkeys::plan`].
    pub fn start(bindings: Vec<Binding>) -> Result<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("echo-keys".into())
            .spawn(move || {
                MACHINE.with(|m| *m.borrow_mut() = Some(KeyMachine::new(bindings)));
                // SAFETY: the hook lives on this message-loop thread and is removed before it exits.
                unsafe {
                    let mut msg = MSG::default();
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0) {
                        Ok(h) => {
                            let _ = tx.send(Ok(GetCurrentThreadId()));
                            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                                DispatchMessageW(&msg);
                            }
                            let _ = UnhookWindowsHookEx(h);
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                        }
                    }
                }
            })
            .map_err(|_| windows::core::Error::from_thread())?;
        let id = rx.recv().map_err(|_| windows::core::Error::from_thread())??;
        ACTIVE.store(true, Ordering::Relaxed);
        Ok(Self { id, thread: Some(thread) })
    }
}
impl Drop for Keys {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Relaxed);
        // SAFETY: the owned thread has a message queue until WM_QUIT.
        let _ = unsafe { PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
