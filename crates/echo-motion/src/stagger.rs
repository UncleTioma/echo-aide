//! Pure helpers to stagger a group of items by distance from a point (e.g. the pointer).

use crate::spring::Spring;

/// Items farther from the origin start later and are a little more damped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stagger {
    /// Delay of an item at `radius` or farther, seconds.
    pub max_delay: f64,
    /// Distance at which the effect saturates (same unit as the distances passed in).
    pub radius: f64,
    /// Fraction (0..1) by which the nearest item's damping is reduced.
    pub tweak: f64,
}

impl Stagger {
    pub const fn new(max_delay: f64, radius: f64, tweak: f64) -> Stagger {
        Stagger { max_delay, radius, tweak }
    }

    fn norm(&self, distance: f64) -> f64 {
        if self.radius <= 0.0 {
            return 1.0;
        }
        (distance.abs() / self.radius).clamp(0.0, 1.0)
    }

    /// Start delay in seconds; non-decreasing in `distance`.
    ///
    /// ```
    /// let s = echo_motion::Stagger::new(0.1, 200.0, 0.2);
    /// assert_eq!(s.delay(0.0), 0.0);
    /// assert!(s.delay(50.0) < s.delay(150.0));
    /// ```
    pub fn delay(&self, distance: f64) -> f64 {
        self.max_delay.max(0.0) * self.norm(distance)
    }

    /// `base` with damping lowered for close items: ζ·(1 - tweak·(1 - n)).
    pub fn spring_for(&self, base: Spring, distance: f64) -> Spring {
        let k = 1.0 - self.tweak.clamp(0.0, 1.0) * (1.0 - self.norm(distance));
        Spring::new(base.omega, base.zeta * k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_is_monotone_and_bounded() {
        let s = Stagger::new(0.12, 300.0, 0.3);
        let mut prev = -1.0;
        for d in (0..=600).step_by(10) {
            let x = s.delay(d as f64);
            assert!(x >= prev && (0.0..=0.12 + 1e-12).contains(&x));
            prev = x;
        }
        assert_eq!(s.delay(0.0), 0.0);
        assert!((s.delay(300.0) - 0.12).abs() < 1e-12);
        assert_eq!(s.delay(-300.0), s.delay(300.0));
    }

    #[test]
    fn closer_means_less_damping() {
        let s = Stagger::new(0.1, 200.0, 0.25);
        let base = Spring::SNAPPY;
        let mut prev = 0.0;
        for d in [0.0, 40.0, 100.0, 200.0, 900.0] {
            let z = s.spring_for(base, d).zeta;
            assert!(z >= prev);
            prev = z;
        }
        assert!((s.spring_for(base, 0.0).zeta - base.zeta * 0.75).abs() < 1e-12);
        assert_eq!(s.spring_for(base, 500.0), base);
    }

    #[test]
    fn degenerate_radius() {
        let s = Stagger::new(0.1, 0.0, 0.5);
        assert!((s.delay(0.0) - 0.1).abs() < 1e-12);
        assert!(s.delay(f64::NAN).is_finite() || s.delay(f64::NAN).is_nan());
    }
}
