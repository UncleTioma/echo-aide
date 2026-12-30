//! Whether a screen really has a fullscreen program. The shell's ABN_FULLSCREENAPP also fires
//! for the desktop, and its "off" is not always sent.

use crate::screen_side::Rect;

/// The foreground window, as seen from one monitor. Rectangles are physical pixels.
#[derive(Clone, Copy, Debug)]
pub struct FrontWindow<'a> {
    pub class: &'a str,
    /// `GetShellWindow` or `GetDesktopWindow`.
    pub is_shell: bool,
    /// A window of this process.
    pub is_ours: bool,
    /// `MonitorFromWindow` gives this monitor.
    pub on_monitor: bool,
    /// Maximised and still has a caption: an ordinary window, however large.
    pub maximised: bool,
    pub rect: Rect,
    pub monitor: Rect,
}

/// Desktop, taskbars, our own windows and other monitors say nothing about this screen.
fn says_nothing(w: &FrontWindow<'_>) -> bool {
    w.is_shell
        || w.is_ours
        || !w.on_monitor
        || matches!(w.class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// A program that owns the whole monitor.
pub fn is_fullscreen_window(w: &FrontWindow<'_>) -> bool {
    !says_nothing(w) && !w.maximised && !w.monitor.is_empty() && w.rect.covers(&w.monitor)
}

/// `notice` is the shell's last ABN_FULLSCREENAPP value. `held`: the window accepted before
/// still covers the monitor; it decides when the foreground says nothing about this screen.
pub fn screen_fullscreen(notice: bool, front: Option<&FrontWindow<'_>>, held: bool) -> bool {
    notice
        && match front {
            Some(w) if !says_nothing(w) => is_fullscreen_window(w),
            _ => held,
        }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON: Rect = Rect::new(0, 0, 1920, 1080);

    fn front(class: &str, rect: Rect) -> FrontWindow<'_> {
        FrontWindow { class, is_shell: false, is_ours: false, on_monitor: true, maximised: false, rect, monitor: MON }
    }

    #[test]
    fn the_desktop_and_the_taskbar_are_not_fullscreen() {
        for class in ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            assert!(!screen_fullscreen(true, Some(&front(class, MON)), false), "{class}");
        }
        let shell = FrontWindow { is_shell: true, ..front("Other", MON) };
        assert!(!screen_fullscreen(true, Some(&shell), false));
    }

    #[test]
    fn a_maximised_window_is_not_fullscreen() {
        // Stops above the reserved strip.
        let w = front("Notepad", Rect::new(-8, -8, 1928, 1008));
        assert!(!screen_fullscreen(true, Some(&w), true));
        // No strip and no taskbar: it covers the monitor, but keeps its caption.
        let w = FrontWindow { maximised: true, ..front("Notepad", Rect::new(-8, -8, 1928, 1088)) };
        assert!(!screen_fullscreen(true, Some(&w), false));
    }

    #[test]
    fn games_video_and_f11_are_fullscreen() {
        for class in ["UnrealWindow", "Chrome_WidgetWin_1", "MozillaWindowClass"] {
            assert!(screen_fullscreen(true, Some(&front(class, MON)), false), "{class}");
            assert!(!screen_fullscreen(false, Some(&front(class, MON)), false), "the shell said off");
        }
    }

    #[test]
    fn a_second_monitor_is_judged_by_its_own_rect() {
        let second = Rect::new(1920, 0, 4480, 1440);
        let w = FrontWindow { monitor: second, ..front("Game", second) };
        assert!(screen_fullscreen(true, Some(&w), false));
        // Focus on the other screen leaves this one as it was.
        let elsewhere = FrontWindow { on_monitor: false, ..front("Notepad", second) };
        assert!(screen_fullscreen(true, Some(&elsewhere), true));
        assert!(!screen_fullscreen(true, Some(&elsewhere), false));
    }

    #[test]
    fn our_own_window_or_no_window_changes_nothing() {
        let ours = FrontWindow { is_ours: true, ..front("Echo", MON) };
        for held in [false, true] {
            assert_eq!(screen_fullscreen(true, Some(&ours), held), held);
            assert_eq!(screen_fullscreen(true, None, held), held);
        }
    }

    #[test]
    fn the_desktop_keeps_a_window_that_still_covers() {
        // Desktop clicked on another screen (Progman belongs to the primary one).
        assert!(screen_fullscreen(true, Some(&front("Progman", MON)), true));
    }
}
