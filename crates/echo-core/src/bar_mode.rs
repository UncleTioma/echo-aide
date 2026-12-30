//! The two bar modes: "Reserve space" (an app bar, always shown) and "Auto-hide" (slides off
//! its edge once nothing needs it). Also the rectangles of a reservation.

use crate::bar_focus::Raise;
use crate::screen_side::{Dock, Rect};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarMode {
    #[default]
    Reserve,
    AutoHide,
}

impl BarMode {
    pub fn parse(value: &str) -> BarMode {
        if value == "autohide" {
            BarMode::AutoHide
        } else {
            BarMode::Reserve
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            BarMode::Reserve => "reserve",
            BarMode::AutoHide => "autohide",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Shown,
    /// Sliding off the edge; still drawn.
    Hiding,
    Hidden,
    /// Sliding in.
    Revealing,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Visibility {
    phase: Phase,
    /// End of the slide in progress.
    until_ms: u32,
}

impl Visibility {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn drawn(&self) -> bool {
        self.phase != Phase::Hidden
    }

    /// `slide_ms` is zero with reduced motion. A fullscreen window takes the bar away at once.
    pub fn update(&mut self, mode: BarMode, holds: &Raise, fullscreen: bool, now_ms: u32, slide_ms: u32) -> Phase {
        if fullscreen {
            self.phase = Phase::Hidden;
            return self.phase;
        }
        let wanted = mode == BarMode::Reserve || holds.any();
        let next = match (wanted, self.phase) {
            (true, Phase::Hidden | Phase::Hiding) => Some(Phase::Revealing),
            (false, Phase::Shown | Phase::Revealing) => Some(Phase::Hiding),
            _ => None,
        };
        if let Some(next) = next {
            self.phase = next;
            self.until_ms = now_ms.wrapping_add(slide_ms);
        }
        if self.left_ms(now_ms) == Some(0) {
            self.phase = if self.phase == Phase::Hiding { Phase::Hidden } else { Phase::Shown };
        }
        self.phase
    }

    /// Time until the slide ends, when one is running.
    pub fn left_ms(&self, now_ms: u32) -> Option<u32> {
        matches!(self.phase, Phase::Hiding | Phase::Revealing)
            .then(|| (self.until_ms.wrapping_sub(now_ms) as i32).max(0) as u32)
    }
}

/// The strip's thickness in physical pixels.
pub fn thickness_px(dip: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi };
    ((i64::from(dip) * i64::from(dpi) + 48) / 96) as i32
}

/// The `thickness`-wide band of `area` along `dock` (physical pixels): what is asked from the
/// shell, and again from the rectangle it answers with.
pub fn reserve_rect(area: Rect, dock: Dock, thickness: i32) -> Rect {
    let mut r = area;
    match dock {
        Dock::Bottom => r.top = area.bottom - thickness,
        Dock::Top => r.bottom = area.top + thickness,
        Dock::Left => r.right = area.left + thickness,
        Dock::Right => r.left = area.right - thickness,
    }
    r
}

/// The work area as it would be without our `strip`: popups are placed inside it.
pub fn area_with_strip(work: Rect, strip: Rect) -> Rect {
    Rect::new(
        work.left.min(strip.left),
        work.top.min(strip.top),
        work.right.max(strip.right),
        work.bottom.max(strip.bottom),
    )
}

/// What the invisible input window must catch: the whole of the drawn bar and popup, gaps
/// between widgets included (a hole would hand the click to the window behind), and the
/// reveal strip of an auto-hiding bar. A part that is not drawn catches nothing.
pub fn input_region(bar: Option<Rect>, panel: Option<Rect>, thread: Rect) -> Vec<Rect> {
    [bar, panel, Some(thread)].into_iter().flatten().filter(|r| !r.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD: Raise = Raise {
        pill_input: false,
        voice: false,
        assistant: false,
        popup: true,
        pointer: false,
        pressed: false,
        menu: false,
        desktop: false,
    };

    #[test]
    fn reserve_mode_stays_shown_and_steps_aside_for_fullscreen() {
        let mut v = Visibility::default();
        let idle = Raise::default();
        assert_eq!(v.update(BarMode::Reserve, &idle, false, 0, 180), Phase::Shown);
        assert_eq!(v.update(BarMode::Reserve, &idle, true, 10, 180), Phase::Hidden);
        assert_eq!(v.update(BarMode::Reserve, &idle, false, 20, 180), Phase::Revealing);
        assert_eq!(v.update(BarMode::Reserve, &idle, false, 200, 180), Phase::Shown);
    }

    #[test]
    fn auto_hide_slides_out_and_back() {
        let mut v = Visibility::default();
        let idle = Raise::default();
        assert_eq!(v.update(BarMode::AutoHide, &HELD, false, 0, 180), Phase::Shown);
        assert_eq!(v.update(BarMode::AutoHide, &idle, false, 100, 180), Phase::Hiding);
        assert!(v.drawn());
        assert_eq!(v.left_ms(200), Some(80));
        assert_eq!(v.update(BarMode::AutoHide, &idle, false, 280, 180), Phase::Hidden);
        assert_eq!((v.drawn(), v.left_ms(280)), (false, None));
        assert_eq!(v.update(BarMode::AutoHide, &HELD, false, 500, 180), Phase::Revealing);
        assert_eq!(v.update(BarMode::AutoHide, &HELD, false, 680, 180), Phase::Shown);
    }

    #[test]
    fn a_hold_during_the_slide_brings_the_bar_back() {
        let mut v = Visibility::default();
        assert_eq!(v.update(BarMode::AutoHide, &Raise::default(), false, 0, 180), Phase::Hiding);
        assert_eq!(v.update(BarMode::AutoHide, &HELD, false, 50, 180), Phase::Revealing);
        assert_eq!(v.update(BarMode::AutoHide, &Raise::default(), false, 60, 180), Phase::Hiding);
    }

    #[test]
    fn reduced_motion_is_instant_and_the_clock_may_wrap() {
        let mut v = Visibility::default();
        assert_eq!(v.update(BarMode::AutoHide, &Raise::default(), false, 5, 0), Phase::Hidden);
        assert_eq!(v.update(BarMode::AutoHide, &HELD, false, 6, 0), Phase::Shown);
        assert_eq!(v.update(BarMode::AutoHide, &Raise::default(), false, u32::MAX - 10, 180), Phase::Hiding);
        assert_eq!(v.update(BarMode::AutoHide, &Raise::default(), false, 200, 180), Phase::Hidden);
    }

    #[test]
    fn switching_the_mode_applies_at_once() {
        let mut v = Visibility::default();
        v.update(BarMode::AutoHide, &Raise::default(), false, 0, 0);
        assert_eq!(v.update(BarMode::Reserve, &Raise::default(), false, 1, 0), Phase::Shown);
    }

    #[test]
    fn reserve_rect_per_edge_and_dpi_also_with_negative_origin() {
        let m = Rect::new(-1920, -200, 0, 880);
        assert_eq!(thickness_px(64, 96), 64);
        assert_eq!(thickness_px(64, 120), 80);
        assert_eq!(thickness_px(64, 144), 96);
        assert_eq!(reserve_rect(m, Dock::Bottom, 96), Rect::new(-1920, 784, 0, 880));
        assert_eq!(reserve_rect(m, Dock::Top, 96), Rect::new(-1920, -200, 0, -104));
        assert_eq!(reserve_rect(m, Dock::Left, 96), Rect::new(-1920, -200, -1824, 880));
        assert_eq!(reserve_rect(m, Dock::Right, 96), Rect::new(-96, -200, 0, 880));
    }

    #[test]
    fn popups_get_the_work_area_back_around_the_strip() {
        // Windows taskbar 48 px below our 64 px strip.
        let (work, strip) = (Rect::new(0, 0, 1920, 968), Rect::new(0, 968, 1920, 1032));
        assert_eq!(area_with_strip(work, strip), Rect::new(0, 0, 1920, 1032));
        // Before the shell shrank the work area.
        assert_eq!(area_with_strip(Rect::new(0, 0, 1920, 1032), strip), Rect::new(0, 0, 1920, 1032));
    }

    #[test]
    fn the_whole_drawn_bar_takes_the_pointer() {
        let (bar, panel) = (Rect::new(8, 1000, 1912, 1064), Rect::new(100, 600, 500, 990));
        let thread = Rect::new(8, 1078, 1912, 1080);
        let shown = input_region(Some(bar), Some(panel), thread);
        // A corner and the middle, whatever is drawn there.
        for (x, y) in [(8, 1000), (960, 1032), (1911, 1063), (960, 1079)] {
            assert!(shown.iter().any(|r| r.contains(x, y)), "{x},{y}");
        }
        assert_eq!(input_region(None, None, thread), [thread]);
        assert!(input_region(None, None, Rect::default()).is_empty());
    }

    #[test]
    fn mode_names() {
        assert_eq!(BarMode::parse("autohide"), BarMode::AutoHide);
        for other in ["reserve", "", "future"] {
            assert_eq!(BarMode::parse(other), BarMode::Reserve);
        }
        assert_eq!(BarMode::parse(BarMode::AutoHide.as_str()), BarMode::AutoHide);
    }
}
