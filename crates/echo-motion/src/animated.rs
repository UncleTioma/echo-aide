//! A running motion that can be interrupted without jumps.

use crate::spring::{Speed, Spring};

/// Length of the short fade that replaces movement in reduced-motion mode.
pub const REDUCED_FADE_SECS: f64 = 0.12;

/// Linear 0→1 progress of a fade that began at `start`; used by reduced motion.
///
/// ```
/// assert!((echo_motion::linear_fade(1.0, 1.06, 0.12) - 0.5).abs() < 1e-9);
/// ```
pub fn linear_fade(start: f64, now: f64, duration: f64) -> f64 {
    if duration <= 0.0 {
        return 1.0;
    }
    ((now - start) / duration).clamp(0.0, 1.0)
}

/// User motion settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MotionPrefs {
    pub speed: Speed,
    /// "No animations": values jump, only short fades remain.
    pub reduced: bool,
}

impl MotionPrefs {
    /// The spring to use for `base` under these settings.
    pub fn spring(&self, base: Spring) -> Spring {
        base.with_speed(self.speed)
    }

    /// The spring to move with, or `None` when the value has to jump.
    pub fn movement(&self, base: Spring) -> Option<Spring> {
        (!self.reduced).then(|| self.spring(base))
    }

    /// Length of a fade that would normally take `secs`: fades stay, but short.
    pub fn fade_secs(&self, secs: f64) -> f64 {
        if self.reduced {
            secs.min(REDUCED_FADE_SECS)
        } else {
            secs
        }
    }
}

/// One scalar following a target with a spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animated {
    spring: Spring,
    from: f64,
    v0: f64,
    target: f64,
    start: f64,
}

impl Animated {
    /// At rest at `value`.
    pub fn new(value: f64, spring: Spring) -> Animated {
        Animated { spring, from: value, v0: 0.0, target: value, start: 0.0 }
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    pub fn spring(&self) -> Spring {
        self.spring
    }

    /// `(position, velocity)` at `now` (seconds; earlier than the start counts as the start).
    pub fn sample(&self, now: f64) -> (f64, f64) {
        let t = (now - self.start).max(0.0);
        let (d, v) = self.spring.displacement(self.from - self.target, self.v0, t);
        (self.target + d, v)
    }

    pub fn value(&self, now: f64) -> f64 {
        self.sample(now).0
    }

    /// Aim at `target` from the current position and velocity.
    pub fn retarget(&mut self, now: f64, target: f64) {
        let (p, v) = self.sample(now);
        self.from = p;
        self.v0 = v;
        self.target = target;
        self.start = now;
    }

    /// Like [`retarget`](Self::retarget) with a new base spring, scaled by the speed
    /// setting; with `reduced` set the value jumps instantly (use [`linear_fade`] for the
    /// short fade).
    pub fn retarget_with(&mut self, now: f64, target: f64, base: Spring, prefs: MotionPrefs) {
        if prefs.reduced {
            self.jump(now, target);
        } else {
            self.spring = prefs.spring(base);
            self.retarget(now, target);
        }
    }

    /// Instant move, velocity dropped.
    pub fn jump(&mut self, now: f64, target: f64) {
        self.from = target;
        self.v0 = 0.0;
        self.target = target;
        self.start = now;
    }

    /// Within `eps` of the target and slower than `eps·ω`.
    pub fn is_settled(&self, now: f64, eps: f64) -> bool {
        let (p, v) = self.sample(now);
        (p - self.target).abs() <= eps && v.abs() <= eps * self.spring.omega
    }

    /// Seconds after the last (re)target until the motion has settled within `eps`.
    pub fn settle_time(&self, eps: f64) -> f64 {
        self.spring.settle_time(self.from - self.target, self.v0, eps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_motion_jumps_and_keeps_only_short_fades() {
        let on = MotionPrefs::default();
        let off = MotionPrefs { reduced: true, ..on };
        assert_eq!(on.movement(Spring::SNAPPY), Some(on.spring(Spring::SNAPPY)));
        assert_eq!(off.movement(Spring::SNAPPY), None);
        assert_eq!(on.fade_secs(0.14), 0.14);
        assert_eq!(off.fade_secs(0.14), REDUCED_FADE_SECS);
        assert_eq!(off.fade_secs(0.05), 0.05);
    }

    #[test]
    fn rest_stays_put() {
        let a = Animated::new(5.0, Spring::SNAPPY);
        assert_eq!(a.sample(10.0), (5.0, 0.0));
        assert!(a.is_settled(0.0, 1e-6));
    }

    #[test]
    fn converges_for_presets() {
        for s in [Spring::SNAPPY, Spring::GENTLE, Spring::BOUNCY, Spring::CALM] {
            let mut a = Animated::new(0.0, s);
            a.retarget(1.0, 300.0);
            assert!(!a.is_settled(1.0, 0.01));
            let t = 1.0 + a.settle_time(0.01);
            assert!(a.is_settled(t + 0.05, 0.01), "{s:?}");
            assert!((a.value(1000.0) - 300.0).abs() < 1e-6);
        }
    }

    #[test]
    fn retarget_is_continuous() {
        let mut a = Animated::new(0.0, Spring::BOUNCY);
        a.retarget(0.0, 100.0);
        let mut now = 0.0;
        for i in 0..40 {
            now += 0.037;
            let before = a.sample(now);
            a.retarget(now, if i % 2 == 0 { -50.0 } else { 80.0 });
            let after = a.sample(now);
            assert!((before.0 - after.0).abs() < 1e-9, "pos jump at {i}");
            assert!((before.1 - after.1).abs() < 1e-9, "vel jump at {i}");
        }
        a.retarget(now, 10.0);
        assert!((a.value(now + 100.0) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn retarget_carries_velocity() {
        let mut a = Animated::new(0.0, Spring::CALM);
        a.retarget(0.0, 100.0);
        let (_, v) = a.sample(0.1);
        assert!(v > 0.0);
        a.retarget(0.1, 100.0); // same target: motion unchanged
        assert!((a.sample(0.1).1 - v).abs() < 1e-9);
        let (p0, _) = a.sample(0.1);
        assert!(a.value(0.12) > p0, "keeps moving forward");
    }

    #[test]
    fn reduced_motion_jumps() {
        let mut a = Animated::new(0.0, Spring::SNAPPY);
        let prefs = MotionPrefs { speed: Speed::Normal, reduced: true };
        a.retarget_with(2.0, 50.0, Spring::SNAPPY, prefs);
        assert_eq!(a.sample(2.0), (50.0, 0.0));
        assert!(a.is_settled(2.0, 1e-9));
        // Jump also kills a running motion's velocity.
        a.retarget_with(3.0, 0.0, Spring::BOUNCY, MotionPrefs::default());
        a.retarget_with(3.05, 7.0, Spring::BOUNCY, prefs);
        assert_eq!(a.sample(3.05), (7.0, 0.0));
        assert_eq!(linear_fade(0.0, REDUCED_FADE_SECS * 2.0, REDUCED_FADE_SECS), 1.0);
        assert_eq!(linear_fade(1.0, 0.5, 0.1), 0.0);
        assert_eq!(linear_fade(1.0, 1.0, 0.0), 1.0);
    }

    #[test]
    fn speed_changes_duration() {
        let run = |speed| {
            let mut a = Animated::new(0.0, Spring::CALM);
            a.retarget_with(0.0, 100.0, Spring::CALM, MotionPrefs { speed, reduced: false });
            a.settle_time(0.1)
        };
        let (slow, normal, fast) = (run(Speed::Slow), run(Speed::Normal), run(Speed::Fast));
        assert!(slow > normal && normal > fast);
    }
}
