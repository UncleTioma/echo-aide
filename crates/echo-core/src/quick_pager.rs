//! The sliding pages of the quick panel: a spring over the page position, the track offset
//! and the dot geometry that follow it. Positions are in pages, times in seconds.

use echo_motion::{Animated, Spring};

/// Quick, with a slight settle.
pub const SPRING: Spring = Spring::new(22.0, 0.82);
/// Tiles take no clicks while the track is further than this from its page.
pub const CLICK_SLACK: f64 = 0.15;
/// The spring is at rest this close to its page (under a third of a pixel).
const REST: f64 = 0.001;

pub const DOT: f32 = 6.0;
pub const DOT_ACTIVE: f32 = 14.0;
pub const DOT_GAP: f32 = 6.0;

/// Where the track is and where it is going.
#[derive(Clone, Copy, Debug)]
pub struct PageSlide {
    motion: Animated,
}

impl PageSlide {
    /// At rest on `page`.
    pub fn new(page: usize) -> PageSlide {
        PageSlide { motion: Animated::new(page as f64, SPRING) }
    }

    pub fn page(&self) -> usize {
        self.motion.target() as usize
    }

    /// Heads for `page` from the position and velocity of `now`, or jumps there when
    /// motion is reduced. True if the track has to move there over time.
    pub fn go(&mut self, page: usize, now: f64, reduced: bool) -> bool {
        if reduced {
            self.motion.jump(now, page as f64);
        } else {
            self.motion.retarget(now, page as f64);
        }
        !reduced
    }

    pub fn position(&self, now: f64) -> f64 {
        self.motion.value(now)
    }

    /// Whether what is on screen is still mostly another page.
    pub fn far(&self, now: f64) -> bool {
        (self.position(now) - self.motion.target()).abs() > CLICK_SLACK
    }

    /// The rest of the way from `now`: its length in seconds and `count + 1` evenly spaced
    /// positions, the last one exactly on the page.
    pub fn keyframes(&self, now: f64, count: u32) -> (f64, Vec<f32>) {
        let (p, v) = self.motion.sample(now);
        let target = self.motion.target();
        let spring = self.motion.spring();
        let left = spring.settle_time(p - target, v, REST).max(0.05);
        let at = |i: u32| {
            if i == count {
                return target as f32;
            }
            let t = left * f64::from(i) / f64::from(count);
            (target + spring.displacement(p - target, v, t).0) as f32
        };
        (left, (0..=count).map(at).collect())
    }
}

/// How far left the track is moved: `position` pages of `stride`.
pub fn track_offset(position: f32, stride: f32) -> f32 {
    -position * stride
}

/// A dot of the pager: left edge from the first dot's, width and share of the accent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: f32,
    pub w: f32,
    pub weight: f32,
}

/// Dot `i` of `count` with the track at `position`. The pill stretches from one dot to the
/// next; the strip keeps its length. The compositor expressions repeat these formulas.
pub fn dot(i: usize, count: usize, position: f32) -> Dot {
    let c = position.clamp(0.0, count.saturating_sub(1) as f32);
    let i = i as f32;
    let weight = (1.0 - (c - i).abs()).max(0.0);
    Dot {
        x: i * (DOT + DOT_GAP) + (DOT_ACTIVE - DOT) * (i - c).clamp(0.0, 1.0),
        w: DOT + (DOT_ACTIVE - DOT) * weight,
        weight,
    }
}

/// Length of the dot strip, the same at every position.
pub fn dots_width(count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    count as f32 * DOT + (count - 1) as f32 * DOT_GAP + (DOT_ACTIVE - DOT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slides_to_the_page_with_a_slight_settle() {
        let mut s = PageSlide::new(0);
        assert!(s.go(1, 10.0, false));
        assert_eq!(s.position(10.0), 0.0);
        assert!(s.far(10.0) && !s.far(11.0));
        let (secs, keys) = s.keyframes(10.0, 32);
        assert!((0.2..0.8).contains(&secs), "{secs}");
        assert_eq!((keys.len(), keys[0], keys[32]), (33, 0.0, 1.0));
        let top = keys.iter().copied().fold(0.0, f32::max);
        assert!(top > 1.0 && top < 1.05, "{top}");
    }

    #[test]
    fn retarget_mid_flight_does_not_jump() {
        let mut s = PageSlide::new(0);
        s.go(1, 0.0, false);
        let dt = 1e-4;
        let speed = |s: &PageSlide, t: f64| (s.position(t + dt) - s.position(t)) / dt;
        let (p, v) = (s.position(0.08), speed(&s, 0.08 - dt));
        s.go(2, 0.08, false);
        assert!((s.position(0.08) - p).abs() < 1e-9);
        assert!((speed(&s, 0.08) - v).abs() < 0.2, "{} {v}", speed(&s, 0.08));
        assert_eq!(s.page(), 2);
        assert!((s.position(2.0) - 2.0).abs() < 0.001);
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut s = PageSlide::new(0);
        assert!(!s.go(1, 0.0, true));
        assert_eq!(s.position(0.0), 1.0);
        assert!(!s.far(0.0));
    }

    #[test]
    fn the_pill_stretches_between_dots() {
        assert_eq!(dot(0, 3, 0.0), Dot { x: 0.0, w: 14.0, weight: 1.0 });
        assert_eq!(dot(1, 3, 0.0), Dot { x: 20.0, w: 6.0, weight: 0.0 });
        assert_eq!(dot(0, 3, 0.5), Dot { x: 0.0, w: 10.0, weight: 0.5 });
        assert_eq!(dot(1, 3, 0.5), Dot { x: 16.0, w: 10.0, weight: 0.5 });
        // The overshoot past the ends does not move the dots.
        assert_eq!(dot(2, 3, 2.04), dot(2, 3, 2.0));
        for p in [0.0, 0.3, 1.0, 1.7, 2.0] {
            let last = dot(2, 3, p);
            assert!((last.x + last.w - dots_width(3)).abs() < 1e-5);
        }
        assert_eq!(track_offset(1.5, 340.0), -510.0);
    }
}
