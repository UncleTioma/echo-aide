//! Getting to the pill when the user asks for it: it may be on another screen of the bar or
//! scrolled out of view.

use super::bar_layout_view::PillSpot;
use super::pill_window::{Anchor, PillWindow};
use super::screen::{Context, Screen};

/// Brings the pill into view and tells where it is; `Err` says why it cannot be shown.
/// Only for what the user asked for: it may turn the bar to another screen.
pub fn show(screens: &mut [Screen], cx: &mut Context<'_>) -> Result<Anchor, &'static str> {
    let mut why = "no bar";
    for screen in screens {
        match screen.show_pill(cx) {
            Ok(anchor) => return Ok(anchor),
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// The text hotkey: closes the field in use where it is, or opens the pill's.
pub fn toggle(pill: Option<&mut PillWindow>, screens: &mut [Screen], cx: &mut Context<'_>) -> Result<(), &'static str> {
    let pill = pill.ok_or("no pill window")?;
    if pill.input_open() {
        pill.close();
        return Ok(());
    }
    let anchor = show(screens, cx)?;
    pill.toggle(cx.gfx, cx.theme, anchor);
    Ok(())
}

impl PillSpot {
    /// Any of the pill is on the bar while it shows `page` scrolled to `scroll`.
    pub fn is_seen(&self, page: usize, scroll: f64) -> bool {
        let x = self.x - self.scrolled(scroll);
        self.page == page && x + self.width > 0.0 && x < self.room
    }

    /// The scroll nearest to `scroll` that shows the whole pill.
    pub fn scroll_to(&self, scroll: f64) -> f64 {
        let (first, last) = (self.x + self.width - self.room, self.x);
        f64::from(self.scrolled(scroll).max(first).min(last).clamp(0.0, self.max_scroll))
    }

    fn scrolled(&self, scroll: f64) -> f32 {
        (scroll as f32).min(self.max_scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_moves_only_as_far_as_the_pill_needs() {
        let spot = PillSpot { page: 0, x: 900.0, width: 200.0, room: 600.0, max_scroll: 700.0 };
        assert!(!spot.is_seen(0, 0.0) && !spot.is_seen(1, 500.0));
        assert_eq!(spot.scroll_to(0.0), 500.0);
        assert_eq!(spot.scroll_to(600.0), 600.0, "already whole");
        assert!(spot.is_seen(0, 500.0));
        let first = PillSpot { x: 0.0, ..spot };
        assert!(!first.is_seen(0, 300.0));
        assert_eq!(first.scroll_to(300.0), 0.0);
    }
}
