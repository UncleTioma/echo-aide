//! The menu or flyout a tray program opens after a click on its icon: it is lifted above the bar
//! (menus of some programs are not topmost) and the bar leaves the order alone while it is open.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use echo_core::apps::WindowId;
use echo_core::screen_side::Rect;
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SetWindowPos, GWL_STYLE, HWND_TOPMOST,
    SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_CAPTION,
};

use crate::windows::info;

/// The class of every classic menu, whoever opened it.
const MENU_CLASS: &str = "#32768";
/// The program may take this long to open something.
const OPEN_WITHIN: Duration = Duration::from_secs(3);
/// A submenu or the next menu may follow the one that closed.
const CLOSED_FOR: Duration = Duration::from_millis(500);
const LONGEST: Duration = Duration::from_secs(120);
const STEP: Duration = Duration::from_millis(40);

/// Popups on screen now or closed a moment ago, by watch.
#[derive(Default)]
pub(crate) struct Popups {
    next: u64,
    open: Vec<(u64, Vec<Rect>)>,
}

pub(crate) type Shared = Arc<Mutex<Popups>>;

fn lock(popups: &Shared) -> MutexGuard<'_, Popups> {
    popups.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn any_open(popups: &Shared) -> bool {
    !lock(popups).open.is_empty()
}

/// Whether the screen pixel is on such a popup.
pub(crate) fn contains(popups: &Shared, x: i32, y: i32) -> bool {
    lock(popups).open.iter().flat_map(|(_, rects)| rects).any(|r| r.contains(x, y))
}

fn rect(id: WindowId) -> Option<Rect> {
    let mut r = RECT::default();
    // SAFETY: valid out pointer; a dead window just fails.
    unsafe { GetWindowRect(info::hwnd(id), &mut r) }.ok()?;
    Some(Rect::new(r.left, r.top, r.right, r.bottom))
}

fn belongs(id: WindowId, pid: u32) -> bool {
    // SAFETY: plain query.
    let visible = unsafe { IsWindowVisible(info::hwnd(id)) }.as_bool();
    visible && (info::window_pid(id) == pid || info::class_name(id) == MENU_CLASS)
}

/// The rectangle of a menu or flyout, `None` for a normal window: those have a title bar or fill
/// a good part of the screen.
fn popup_rect(id: WindowId) -> Option<Rect> {
    // SAFETY: plain query.
    let style = unsafe { GetWindowLongPtrW(info::hwnd(id), GWL_STYLE) } as u32;
    if style & WS_CAPTION.0 == WS_CAPTION.0 || info::is_cloaked(id) {
        return None;
    }
    let r = rect(id)?;
    // SAFETY: plain queries.
    let screen = unsafe { i64::from(GetSystemMetrics(SM_CXSCREEN)) * i64::from(GetSystemMetrics(SM_CYSCREEN)) };
    let (w, h) = (i64::from(r.width()), i64::from(r.height()));
    (w >= 40 && h >= 20 && w * h < screen / 4).then_some(r)
}

/// What the program shows before the click; anything new after it is the answer.
pub(crate) fn before(pid: u32) -> HashSet<WindowId> {
    info::enum_top_level().into_iter().filter(|&w| belongs(w, pid)).collect()
}

/// Follows the program for as long as its popup is open; `ended` runs after that. The thread
/// lives only between a click and the end of what it opened.
pub(crate) fn watch(popups: &Shared, pid: u32, before: HashSet<WindowId>, ended: impl FnOnce() + Send + 'static) {
    let popups = popups.clone();
    let spawned = std::thread::Builder::new().name("echo-tray-popup".into()).spawn(move || {
        follow(&popups, pid, &before);
        ended();
    });
    if let Err(e) = spawned {
        crate::warn!("tray: cannot follow the program's menu: {e}");
    }
}

fn follow(popups: &Shared, pid: u32, before: &HashSet<WindowId>) {
    let id = {
        let mut p = lock(popups);
        p.next += 1;
        p.next
    };
    let start = Instant::now();
    let mut last_seen: Option<Instant> = None;
    let mut raised = HashSet::new();
    while start.elapsed() < LONGEST {
        let open: Vec<(WindowId, Rect)> = info::enum_top_level()
            .into_iter()
            .filter(|w| !before.contains(w) && belongs(*w, pid))
            .filter_map(|w| Some((w, popup_rect(w)?)))
            .collect();
        for &(w, _) in &open {
            if raised.insert(w) {
                // SAFETY: only the order changes; a window of a program with more rights refuses.
                unsafe {
                    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = SetWindowPos(info::hwnd(w), Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
                }
            }
        }
        match last_seen {
            _ if !open.is_empty() => {
                last_seen = Some(Instant::now());
                let mut p = lock(popups);
                p.open.retain(|o| o.0 != id);
                p.open.push((id, open.into_iter().map(|o| o.1).collect()));
            }
            Some(at) if at.elapsed() > CLOSED_FOR => break,
            None if start.elapsed() > OPEN_WITHIN => break,
            _ => {}
        }
        std::thread::sleep(STEP);
    }
    lock(popups).open.retain(|o| o.0 != id);
}
