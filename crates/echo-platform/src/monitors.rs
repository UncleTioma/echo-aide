//! Monitor enumeration in physical pixels.

use echo_core::screen_side::Rect;
use windows::core::BOOL;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub handle: isize,
    pub rect: Rect,
    pub work: Rect,
    pub dpi: u32,
    pub primary: bool,
}

/// Call once, before the first window: all coordinates become physical pixels.
pub fn set_dpi_aware() {
    // SAFETY: plain call; fails harmlessly if the awareness is already set.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

fn rect(r: RECT) -> Rect {
    Rect::new(r.left, r.top, r.right, r.bottom)
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the Vec passed to EnumDisplayMonitors, which calls us synchronously.
    let list = unsafe { &mut *(data.0 as *mut Vec<Monitor>) };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: info is a correctly sized out buffer.
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        let (mut x, mut y) = (96u32, 96u32);
        // SAFETY: valid out pointers.
        let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
        list.push(Monitor {
            handle: monitor.0 as isize,
            rect: rect(info.rcMonitor),
            work: rect(info.rcWork),
            dpi: x,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    true.into()
}

/// Handle of the monitor at a point, or, without one, of the window in front.
pub fn handle_at(point: Option<(i32, i32)>) -> isize {
    use windows::Win32::Graphics::Gdi::{
        MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
    };
    // SAFETY: plain queries; a window that is gone counts as the primary monitor.
    unsafe {
        let monitor = match point {
            Some((x, y)) => {
                MonitorFromPoint(windows::Win32::Foundation::POINT { x, y }, MONITOR_DEFAULTTONEAREST)
            }
            None => MonitorFromWindow(
                windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow(),
                MONITOR_DEFAULTTOPRIMARY,
            ),
        };
        monitor.0 as isize
    }
}

/// All monitors, the primary one first.
pub fn enumerate() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    // SAFETY: the callback only uses the pointer during this call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut list as *mut _ as isize)) };
    list.sort_by_key(|m| !m.primary);
    list
}
