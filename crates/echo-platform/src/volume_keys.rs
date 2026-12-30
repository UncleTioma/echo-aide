//! The volume-key part of the keyboard hook. The hook only decides and posts; the app
//! changes the volume on its own thread. Without the hook (Echo quit or crashed) the keys
//! are Windows' again.
use echo_core::volume_keys::{Gate, Verdict, VolumeKey, MAX_PENDING};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};

static ARMED: AtomicBool = AtomicBool::new(false);
static PENDING: AtomicU32 = AtomicU32::new(0);

thread_local! { static GATE: RefCell<Gate> = const { RefCell::new(Gate::new()) }; }

/// The app says whether it can show a volume change right now.
pub fn arm(on: bool) {
    ARMED.store(on, Ordering::Relaxed);
}

/// The app took the posted presses.
pub fn handled() {
    PENDING.store(0, Ordering::Relaxed);
}

/// `true`: the hook must swallow this event.
pub(crate) fn filter(vk: u32, down: bool, time_ms: u32) -> bool {
    let Some(key) = VolumeKey::from_vk(vk) else { return false };
    // With a modifier it may be somebody's hotkey: leave it alone.
    let allow = ARMED.load(Ordering::Relaxed)
        && PENDING.load(Ordering::Relaxed) < MAX_PENDING
        && ![VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN].iter().any(|m| {
            // SAFETY: plain key state query.
            (unsafe { GetAsyncKeyState(i32::from(m.0)) }) < 0
        });
    match GATE.with(|g| g.borrow_mut().handle(key, down, allow, time_ms)) {
        Verdict::Pass => false,
        Verdict::Swallow => true,
        Verdict::Act => {
            PENDING.fetch_add(1, Ordering::Relaxed);
            crate::uiloop::post(crate::uiloop::Event::VolumeKey(key));
            true
        }
    }
}
