//! The one UI thread loop (docs/architecture.md, Threads and loop). Window procedures and worker
//! threads only `post` events; the handler changes state between two waits in `GetMessageW`.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use echo_core::screen_side::Rect;
use windows::core::{w, Result};
use windows::Win32::Foundation::{FILETIME, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, PostMessageW,
    RegisterClassW, SetTimer, TranslateMessage, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WNDCLASSW,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Move,
    Down(MouseButton),
    Up(MouseButton),
    /// Wheel notches times 120, positive away from the user.
    Wheel(i32),
    Leave,
}

/// Windows of the app that `Event::OpenDialog` can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    Settings,
    Wizard,
    Recordings,
    /// The update card, for an Echo without a bar.
    Update,
    /// What the clipboard history keeps, with its switch.
    Clipboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    SpotlightToggle(std::time::Instant),
    /// Open or close the text field in the pill (hotkey, pill click, `--toggle-input`).
    PillInputToggle,
    /// The voice hotkey.
    VoiceToggle,
    /// Esc while voice mode is on.
    VoiceCancel,
    /// A volume key the hook took over from Windows.
    VolumeKey(echo_core::volume_keys::VolumeKey),
    FileIndexReady,
    /// Esc while a bar widget is being dragged or a bar menu is open.
    BarDragEscape,
    /// One of our overlay windows lost the pointer with the button still down.
    CaptureLost,
    /// Mouse button pressed anywhere while a bar menu is open; coordinates are screen pixels.
    OutsideClick {
        x: i32,
        y: i32,
    },
    /// Foreground or focus moved away while a bar menu is open.
    MenuFocusLost,
    /// Wakes the loop for input of the settings and wizard windows.
    DialogInput,
    /// A key of an overlay that was given the keyboard.
    OverlayKey {
        window: isize,
        vk: u16,
        shift: bool,
        ctrl: bool,
    },
    OverlayChar {
        ch: char,
    },
    /// Composition of an overlay with inline IME; the text is in `overlay::take_ime`.
    OverlayIme,
    OverlayBlur {
        window: isize,
    },
    OpenDialog(Dialog),
    /// Open the chat next to `anchor` (screen px), or close it again when `toggle` is set.
    ChatShow {
        anchor: Option<(i32, i32)>,
        toggle: bool,
    },
    /// Open the clipboard history or the shelf, or close it when it is open.
    ClipboardShow {
        shelf: bool,
    },
    SpotlightClosed,
    /// A closed window or popup is off screen: free the drawing caches.
    TrimCaches,
    /// Over an input window; `x`, `y` are client pixels (meaningless for `Leave`).
    Mouse {
        window: isize,
        x: i32,
        y: i32,
        kind: MouseKind,
    },
    /// Monitor set, resolution or DPI changed.
    DisplaysChanged,
    /// The PC came back from sleep.
    Woke,
    SystemChanged,
    LayoutChanged,
    LayoutSwitchHint,
    /// A Windows setting, theme or system colour changed.
    LookChanged,
    AudioDeviceChanged,
    WorkerReady,
    WorkAreaChanged,
    TimeChanged,
    /// Explorer started again and forgot our app bar.
    ExplorerRestarted,
    AppBarPosChanged,
    AppBarFullscreen {
        window: isize,
        on: bool,
    },
    /// Explorer granted this strip to the app bar.
    AppBarPlaced {
        window: isize,
        strip: Rect,
    },
}

static QUEUE: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
static WAKE: AtomicIsize = AtomicIsize::new(0);
const WM_WAKE: u32 = WM_APP;
const TIMER_ID: usize = 1;

/// Queues an event and wakes the loop. Safe from any thread.
pub fn post(event: Event) {
    let first = {
        let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        q.push_back(event);
        q.len() == 1
    };
    let hwnd = WAKE.load(Ordering::Acquire);
    // One wake per batch: the loop drains the whole queue.
    if first && hwnd != 0 {
        // SAFETY: posting to a window handle is safe even if it is gone by now.
        let _ = unsafe { PostMessageW(Some(HWND(hwnd as *mut _)), WM_WAKE, WPARAM(0), LPARAM(0)) };
    }
}

fn pop() -> Option<Event> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
}

pub trait Handler {
    fn handle(&mut self, event: Event);
    /// Applies what changed; returns how long the loop may sleep (`None`: until a message).
    fn update(&mut self) -> Option<Duration>;
}

thread_local! {
    /// The handler while a message is being dispatched: nothing else borrows it then.
    static DISPATCHING: Cell<Option<*mut ()>> = const { Cell::new(None) };
}

fn dispatching(handler: &mut dyn Handler, f: impl FnOnce()) {
    let mut handler = handler;
    DISPATCHING.set(Some(std::ptr::from_mut(&mut handler).cast()));
    f();
    DISPATCHING.set(None);
}

/// One turn of the loop from a window procedure, for Windows' modal loops (a window being
/// resized), where `run` gets no turn. Does nothing outside a dispatched message, or again
/// from inside itself.
pub fn pump() {
    let Some(at) = DISPATCHING.take() else { return };
    // SAFETY: `dispatching` set the pointer to its own local, which lives until the dispatch
    // returns, and does not touch the handler meanwhile; taking it rules out a second borrow.
    let handler = unsafe { &mut *at.cast::<&mut dyn Handler>() };
    while let Some(e) = pop() {
        handler.handle(e);
    }
    // The wake timer is left to `run`: the modal loop would not act on it.
    handler.update();
    DISPATCHING.set(Some(at));
}

thread_local! {
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
}

/// While on, wake messages do the work of `run` themselves: OLE's drag loop has the thread.
pub fn set_dragging(on: bool) {
    DRAGGING.set(on);
}

unsafe extern "system" fn wake_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == 0x0218 || msg == 0x0051 {
        post(Event::SystemChanged);
    }
    // PBT_APMRESUMEAUTOMATIC comes after every kind of sleep.
    if msg == 0x0218 && wp.0 == 0x12 {
        post(Event::Woke);
    }
    if msg == WM_WAKE && DRAGGING.get() {
        pump();
    }
    // SAFETY: default handling; wake and timer messages only need to end `GetMessageW`.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn create_wake_window() -> Result<HWND> {
    // SAFETY: plain window class and message-only window creation with static strings.
    unsafe {
        let hinst = GetModuleHandleW(None)?;
        let class = w!("Echo.Wake");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wake_proc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        });
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinst.into()),
            None,
        )
    }
}

/// Runs until `WM_QUIT`; returns its exit code.
pub fn run(handler: &mut dyn Handler) -> Result<i32> {
    let wake = create_wake_window()?;
    WAKE.store(wake.0 as isize, Ordering::Release);
    let power: Vec<_> = [
        windows::core::GUID::from_u128(0xa7ad8041_b45a_4cae_87a3_eecbb468a9e1),
        windows::core::GUID::from_u128(0x5d3e9a59_e9d5_4b00_a6bd_ff34ff516548),
        windows::core::GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5),
    ]
    .iter()
    .filter_map(|guid| {
        // SAFETY: notification targets our live window; unregister before destroying it.
        unsafe {
            windows::Win32::System::Power::RegisterPowerSettingNotification(
                HANDLE(wake.0),
                guid,
                windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        }
        .ok()
    })
    .collect();
    // A message-only window gets no broadcast about sleep, only what it asks for.
    // SAFETY: the target is our live window; unregistered before it is destroyed.
    let sleep = unsafe {
        windows::Win32::System::Power::RegisterSuspendResumeNotification(
            HANDLE(wake.0),
            windows::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE,
        )
    }
    .ok();
    let mut msg = MSG::default();
    let code = loop {
        while let Some(e) = pop() {
            handler.handle(e);
        }
        match handler.update() {
            Some(d) => {
                let ms = d.as_micros().div_ceil(1000).clamp(1, u128::from(u32::MAX / 2)) as u32;
                // SAFETY: timer on our own window; re-arming replaces the old one.
                unsafe { SetTimer(Some(wake), TIMER_ID, ms, None) };
            }
            None => {
                // SAFETY: killing a timer that does not exist only returns an error.
                let _ = unsafe { KillTimer(Some(wake), TIMER_ID) };
            }
        }
        // SAFETY: msg is a valid out buffer.
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        match r.0 {
            0 => break msg.wParam.0 as i32,
            -1 => break 1,
            _ => {
                // SAFETY: msg was filled by GetMessageW.
                dispatching(handler, || unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                });
            }
        }
    };
    WAKE.store(0, Ordering::Release);
    for power in power {
        // SAFETY: matching registration, window is still alive.
        let _ = unsafe { windows::Win32::System::Power::UnregisterPowerSettingNotification(power) };
    }
    if let Some(sleep) = sleep {
        // SAFETY: matching registration, window is still alive.
        let _ = unsafe { windows::Win32::System::Power::UnregisterSuspendResumeNotification(sleep) };
    }
    // SAFETY: our window, this thread.
    let _ = unsafe { DestroyWindow(wake) };
    Ok(code)
}

/// Local wall clock: hour, minute, second, millisecond.
pub fn local_time() -> (u16, u16, u16, u16) {
    // SAFETY: fills and returns a plain struct.
    let t = unsafe { GetLocalTime() };
    (t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

/// Milliseconds since Windows created this process (includes loading the exe).
pub fn ms_since_process_start() -> Option<u64> {
    let (mut created, mut exit, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: valid out pointers; the pseudo handle needs no closing.
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exit, &mut kernel, &mut user) }.ok()?;
    // SAFETY: returns a plain struct.
    let now = unsafe { GetSystemTimeAsFileTime() };
    let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    Some(ticks(now).saturating_sub(ticks(created)) / 10_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No other test posts this one into the shared queue.
    const MINE: Event = Event::OutsideClick { x: 7_777, y: -7_777 };

    #[derive(Default)]
    struct Count {
        events: usize,
        updates: usize,
    }

    impl Handler for Count {
        fn handle(&mut self, event: Event) {
            self.events += usize::from(event == MINE);
        }

        fn update(&mut self) -> Option<Duration> {
            self.updates += 1;
            // A nested request, as from a resize made by the update itself.
            pump();
            None
        }
    }

    #[test]
    fn a_modal_loop_gets_a_turn_only_during_a_dispatch() {
        let mut count = Count::default();
        pump();
        dispatching(&mut count, || {
            post(MINE);
            pump();
            pump();
        });
        pump();
        assert_eq!((count.events, count.updates), (1, 2));
    }
}
