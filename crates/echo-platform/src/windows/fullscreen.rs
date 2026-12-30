//! Gathers what `echo_core::fullscreen` decides on.

use super::info::{class_name, foreground, hwnd, is_cloaked, window_pid};
use ::windows::Win32::Foundation::RECT;
use ::windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetDesktopWindow, GetShellWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed, GWL_STYLE,
    WS_CAPTION,
};
use echo_core::apps::WindowId;
use echo_core::fullscreen::{is_fullscreen_window, screen_fullscreen, FrontWindow};
use echo_core::screen_side::Rect;

struct Facts {
    class: String,
    is_shell: bool,
    is_ours: bool,
    on_monitor: bool,
    maximised: bool,
    rect: Rect,
}

impl Facts {
    fn read(id: WindowId, monitor: isize) -> Option<Facts> {
        let h = hwnd(id);
        let mut r = RECT::default();
        // SAFETY: plain queries; a dead handle makes them fail or answer empty. `r` outlives the call.
        unsafe {
            GetWindowRect(h, &mut r).ok()?;
            let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
            Some(Facts {
                class: class_name(id),
                is_shell: h == GetShellWindow() || h == GetDesktopWindow(),
                is_ours: window_pid(id) == std::process::id(),
                on_monitor: MonitorFromWindow(h, MONITOR_DEFAULTTONULL).0 as isize == monitor,
                maximised: IsZoomed(h).as_bool() && style & WS_CAPTION.0 == WS_CAPTION.0,
                rect: Rect::new(r.left, r.top, r.right, r.bottom),
            })
        }
    }

    fn front(&self, monitor: Rect) -> FrontWindow<'_> {
        FrontWindow {
            class: &self.class,
            is_shell: self.is_shell,
            is_ours: self.is_ours,
            on_monitor: self.on_monitor,
            maximised: self.maximised,
            rect: self.rect,
            monitor,
        }
    }
}

/// The window accepted before is still on screen and still covers its monitor.
fn still_covers(id: WindowId, monitor: isize, area: Rect) -> bool {
    let h = hwnd(id);
    // SAFETY: queries on a handle that may have died; they then return false.
    let shown = unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() };
    shown && !is_cloaked(id) && Facts::read(id, monitor).is_some_and(|f| is_fullscreen_window(&f.front(area)))
}

/// Whether the monitor has a fullscreen program. `held` is the window accepted last time (0 for
/// none) and is updated.
pub fn check(notice: bool, monitor: isize, area: Rect, held: &mut WindowId) -> bool {
    if !notice {
        *held = 0;
        return false;
    }
    let id = foreground();
    let facts = (id != 0).then(|| Facts::read(id, monitor)).flatten();
    let front = facts.as_ref().map(|f| f.front(area));
    let kept = *held != 0 && still_covers(*held, monitor, area);
    let on = screen_fullscreen(notice, front.as_ref(), kept);
    if !on {
        *held = 0;
    } else if front.as_ref().is_some_and(is_fullscreen_window) {
        *held = id;
    }
    on
}
