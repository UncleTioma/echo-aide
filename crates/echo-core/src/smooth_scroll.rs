//! Numbers of the smooth scroller: wheel steps, which strips of a tall list exist, thumb size.
//! Lengths are DIPs.

use std::ops::Range;

/// One wheel notch (120 units); finer wheels add their share.
pub const NOTCH: f32 = 92.0;
/// Height of one pre-painted strip.
pub const STRIP: f32 = 480.0;
/// Content fades out over this much at an end of the viewport that can still scroll.
pub const FADE: f32 = 26.0;
/// Spring of the offset.
pub const OMEGA: f64 = 22.0;
pub const ZETA: f64 = 0.82;
/// Damping in the calm motion style.
pub const ZETA_CALM: f64 = 1.0;
pub const THUMB_W: f32 = 3.0;
const THUMB_MIN: f32 = 24.0;

/// Where a wheel turn of `notches` (positive: down) leads from the current target.
/// `None`: it is there already.
pub fn wheel_target(target: f32, notches: f32, max: f32) -> Option<f32> {
    let to = (target + notches * NOTCH).clamp(0.0, max.max(0.0));
    (to != target).then_some(to)
}

fn count(content: f32) -> usize {
    (content.max(0.0) / STRIP).ceil() as usize
}

/// Strips to paint while the offset travels between `a` and `b`: those the viewport meets,
/// plus half a strip above and below.
pub fn needed(a: f32, b: f32, view: f32, content: f32) -> Range<usize> {
    let top = (a.min(b) - STRIP / 2.0).max(0.0);
    let bottom = (a.max(b) + view + STRIP / 2.0).min(content);
    let last = ((bottom / STRIP).ceil() as usize).min(count(content));
    ((top / STRIP) as usize).min(last)..last
}

/// Strips that may stay once painted: one more on each side.
pub fn kept(needed: &Range<usize>, content: f32) -> Range<usize> {
    needed.start.saturating_sub(1)..(needed.end + 1).min(count(content))
}

/// Height of strip `i` (the last one is shorter).
pub fn strip_height(i: usize, content: f32) -> f32 {
    (content - i as f32 * STRIP).clamp(0.0, STRIP)
}

/// Thumb height and how far it travels in a viewport of `view`; `None` when nothing scrolls.
pub fn thumb(view: f32, content: f32) -> Option<(f32, f32)> {
    if content <= view + 0.5 {
        return None;
    }
    let h = (view * view / content).max(THUMB_MIN).min(view);
    Some((h, view - h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notch_moves_92_and_stops_at_the_ends() {
        assert_eq!(wheel_target(0.0, 1.0, 500.0), Some(92.0));
        assert_eq!(wheel_target(92.0, 0.25, 500.0), Some(115.0));
        assert_eq!(wheel_target(480.0, 1.0, 500.0), Some(500.0));
        assert_eq!(wheel_target(500.0, 1.0, 500.0), None);
        assert_eq!(wheel_target(0.0, -1.0, 500.0), None);
        assert_eq!(wheel_target(0.0, 1.0, -3.0), None);
    }

    #[test]
    fn only_strips_near_the_view_exist() {
        assert_eq!(needed(0.0, 0.0, 600.0, 3000.0), 0..2);
        assert_eq!(needed(1000.0, 1000.0, 600.0, 3000.0), 1..4);
        // A glide covers everything on its way.
        assert_eq!(needed(0.0, 2000.0, 600.0, 3000.0), 0..6);
        assert_eq!(needed(2400.0, 2400.0, 600.0, 3000.0), 4..7);
        assert_eq!(kept(&(1..4), 3000.0), 0..5);
        assert_eq!(kept(&(0..2), 700.0), 0..2);
        assert_eq!(needed(5000.0, 5000.0, 600.0, 700.0), 2..2);
        assert_eq!(strip_height(6, 3000.0), 120.0);
        assert_eq!(strip_height(1, 3000.0), 480.0);
    }

    #[test]
    fn thumb_shows_the_visible_share() {
        assert_eq!(thumb(600.0, 600.0), None);
        assert_eq!(thumb(600.0, 1200.0), Some((300.0, 300.0)));
        assert_eq!(thumb(600.0, 100_000.0), Some((24.0, 576.0)));
    }
}
