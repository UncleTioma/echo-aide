//! Spring parameters and the exact solution of `x'' + 2ζω x' + ω² x = 0`.

use std::f64::consts::TAU;

/// Below this distance from ζ = 1 the critically damped formula is used (error ~1e-5).
const CRITICAL_BAND: f64 = 1e-5;
/// Search horizon for [`Spring::settle_time`], seconds.
const MAX_SETTLE_SECS: f64 = 30.0;

/// User-selectable animation speed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Speed {
    Slow,
    #[default]
    Normal,
    Fast,
}

impl Speed {
    /// Factor applied to ω (time runs faster for >1).
    pub const fn factor(self) -> f64 {
        match self {
            Speed::Slow => 0.65,
            Speed::Normal => 1.0,
            Speed::Fast => 1.6,
        }
    }
}

/// A damped spring: angular frequency `omega` (rad/s) and damping ratio `zeta`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub omega: f64,
    pub zeta: f64,
}

impl Spring {
    /// Quick, a hint of overshoot.
    pub const SNAPPY: Spring = Spring::new(28.0, 0.82);
    /// Soft and slower, barely overshoots.
    pub const GENTLE: Spring = Spring::new(18.0, 0.92);
    /// Visible wobble.
    pub const BOUNCY: Spring = Spring::new(22.0, 0.55);
    /// Critically damped: never overshoots.
    pub const CALM: Spring = Spring::new(16.0, 1.0);

    /// Clamps to ω > 0 and ζ ≥ 0 (NaN becomes the lower bound).
    pub const fn new(omega: f64, zeta: f64) -> Spring {
        let omega = if omega > 1e-6 { omega } else { 1e-6 };
        let zeta = if zeta > 0.0 { zeta } else { 0.0 };
        Spring { omega, zeta }
    }

    /// From the undamped period `response` (seconds) and `bounce`:
    /// 0 = critically damped, 1 = undamped, negative = over-damped (≥ -0.95).
    ///
    /// ```
    /// let s = echo_motion::Spring::from_response(0.3, 0.0);
    /// assert!((s.zeta - 1.0).abs() < 1e-12);
    /// ```
    pub fn from_response(response: f64, bounce: f64) -> Spring {
        let b = bounce.clamp(-0.95, 1.0);
        let zeta = if b >= 0.0 { 1.0 - b } else { 1.0 / (1.0 + b) };
        Spring::new(TAU / response.max(1e-6), zeta)
    }

    /// Same damping, ω scaled by the speed setting.
    pub fn with_speed(self, speed: Speed) -> Spring {
        Spring::new(self.omega * speed.factor(), self.zeta)
    }

    /// Parameters for the Windows compositor's `SpringScalarNaturalMotionAnimation`:
    /// `(DampingRatio, Period in seconds)`.
    ///
    /// ASSUMPTION (to be verified on the compositor): its `Period` is `1/ω`, not the
    /// oscillation period 2π/ω.
    ///
    /// ```
    /// let (z, period) = echo_motion::Spring::new(20.0, 0.8).to_compositor();
    /// assert!((z - 0.8).abs() < 1e-6 && (period - 0.05).abs() < 1e-6);
    /// ```
    pub fn to_compositor(&self) -> (f32, f32) {
        (self.zeta as f32, (1.0 / self.omega) as f32)
    }

    /// `(displacement, velocity)` relative to the target at time `t ≥ 0`, given the
    /// initial displacement `d0` and velocity `v0`.
    pub fn displacement(&self, d0: f64, v0: f64, t: f64) -> (f64, f64) {
        let t = t.max(0.0);
        let (w, z) = (self.omega, self.zeta);
        let zw = z * w;
        let c = v0 + zw * d0;
        // d = A·d0 + B·c, d' = -ζω·d + k·B·d0 + c·A  with k = ω²(ζ²-1).
        let (a, b, k);
        if (z - 1.0).abs() < CRITICAL_BAND {
            let e = (-zw * t).exp();
            a = e;
            b = e * t;
            k = 0.0;
        } else if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-zw * t).exp();
            let x = wd * t;
            let sinc = if x.abs() < 1e-8 { 1.0 } else { x.sin() / x };
            a = e * x.cos();
            b = e * t * sinc;
            k = -wd * wd;
        } else {
            let s = w * (z * z - 1.0).sqrt();
            // e^{-ζωt}·cosh(st) and e^{-ζωt}·sinh(st)/s without overflow or cancellation.
            let e = (-(zw - s) * t).exp();
            let q = (-2.0 * s * t).exp();
            a = 0.5 * e * (1.0 + q);
            b = e * (-(-2.0 * s * t).exp_m1()) / (2.0 * s);
            k = s * s;
        }
        let d = a * d0 + b * c;
        (d, -zw * d + k * b * d0 + c * a)
    }

    /// Position at `t` for a motion `from` → `to` with initial velocity `v0`.
    pub fn position(&self, from: f64, to: f64, v0: f64, t: f64) -> f64 {
        to + self.displacement(from - to, v0, t).0
    }

    /// Velocity at `t` for a motion `from` → `to` with initial velocity `v0`.
    pub fn velocity(&self, from: f64, to: f64, v0: f64, t: f64) -> f64 {
        self.displacement(from - to, v0, t).1
    }

    /// Seconds until the motion stays within `eps` of the target (and its speed within
    /// `eps·ω`). Capped at 30 s (an undamped spring never settles).
    ///
    /// ```
    /// let t = echo_motion::Spring::CALM.settle_time(100.0, 0.0, 0.5);
    /// assert!(t > 0.1 && t < 2.0);
    /// ```
    pub fn settle_time(&self, d0: f64, v0: f64, eps: f64) -> f64 {
        let eps = eps.abs().max(1e-12);
        let dt = 1.0 / (self.omega * 16.0);
        let steps = (MAX_SETTLE_SECS / dt) as u64;
        let mut last_out = None;
        for i in 0..=steps {
            let t = i as f64 * dt;
            let (d, v) = self.displacement(d0, v0, t);
            if d.abs() > eps || v.abs() > eps * self.omega {
                last_out = Some(t);
            }
        }
        match last_out {
            None => 0.0,
            Some(t) if t + dt >= MAX_SETTLE_SECS => MAX_SETTLE_SECS,
            Some(t) => t + dt,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curve(s: Spring, d0: f64, v0: f64) -> Vec<(f64, f64)> {
        (0..400).map(|i| s.displacement(d0, v0, i as f64 * 0.005)).collect()
    }

    #[test]
    fn starts_at_initial_state() {
        for z in [0.3, 1.0, 2.5] {
            let (d, v) = Spring::new(20.0, z).displacement(7.0, -3.0, 0.0);
            assert!((d - 7.0).abs() < 1e-12 && (v + 3.0).abs() < 1e-12);
        }
    }

    #[test]
    fn converges_in_all_regimes() {
        for z in [0.0001 + 0.2, 0.7, 0.99999, 1.0, 1.00001, 1.5, 4.0, 40.0] {
            let s = Spring::new(25.0, z);
            let p = s.position(0.0, 100.0, 50.0, 60.0);
            assert!((p - 100.0).abs() < 1e-3, "zeta {z}: {p}");
            let v = s.velocity(0.0, 100.0, 50.0, 60.0);
            assert!(v.abs() < 1e-3, "zeta {z}: {v}");
        }
    }

    #[test]
    fn velocity_matches_numeric_derivative() {
        for z in [0.4, 1.0, 1.0004, 0.9996, 2.0, 9.0] {
            let s = Spring::new(18.0, z);
            for &t in &[0.0, 0.05, 0.2, 0.7] {
                let h = 1e-6;
                let num = (s.position(0.0, 10.0, 4.0, t + h) - s.position(0.0, 10.0, 4.0, (t - h).max(0.0)))
                    / (if t < h { t + h } else { 2.0 * h });
                let ana = s.velocity(0.0, 10.0, 4.0, t);
                assert!((num - ana).abs() < 1e-3 * (1.0 + ana.abs()), "z {z} t {t}: {num} vs {ana}");
            }
        }
    }

    #[test]
    fn critical_edge_curves_are_close() {
        let base = curve(Spring::new(20.0, 1.0), -1.0, 2.0);
        for z in [0.999, 1.001, 0.999999, 1.000001] {
            let c = curve(Spring::new(20.0, z), -1.0, 2.0);
            for (a, b) in base.iter().zip(&c) {
                assert!(a.0.is_finite() && b.0.is_finite() && b.1.is_finite());
                assert!((a.0 - b.0).abs() < 5e-3, "z {z}");
                assert!((a.1 - b.1).abs() < 0.1, "z {z}");
            }
        }
    }

    #[test]
    fn critical_edge_is_continuous_across_band() {
        let lo = Spring::new(20.0, 1.0 - 2e-5).displacement(1.0, 0.0, 0.1);
        let hi = Spring::new(20.0, 1.0 + 2e-5).displacement(1.0, 0.0, 0.1);
        assert!((lo.0 - hi.0).abs() < 1e-4 && (lo.1 - hi.1).abs() < 1e-3);
    }

    #[test]
    fn no_overshoot_when_zeta_ge_one() {
        for z in [1.0, 1.001, 1.5, 3.0] {
            let s = Spring::new(30.0, z);
            for i in 0..2000 {
                let p = s.position(0.0, 1.0, 0.0, i as f64 * 0.002);
                assert!((-1e-9..=1.0 + 1e-9).contains(&p), "z {z} p {p}");
            }
        }
    }

    #[test]
    fn overshoot_when_zeta_lt_one() {
        for z in [0.2, 0.5, 0.8] {
            let s = Spring::new(30.0, z);
            let max = (0..2000).map(|i| s.position(0.0, 1.0, 0.0, i as f64 * 0.002)).fold(0.0, f64::max);
            assert!(max > 1.001, "z {z} max {max}");
        }
    }

    #[test]
    fn huge_time_does_not_blow_up() {
        for z in [0.5, 1.0, 5.0, 1e4] {
            let (d, v) = Spring::new(30.0, z).displacement(1.0, 1.0, 1e6);
            assert!(d.is_finite() && v.is_finite());
        }
    }

    #[test]
    fn undamped_keeps_amplitude() {
        let s = Spring::new(10.0, 0.0);
        let (d, _) = s.displacement(1.0, 0.0, TAU / 10.0);
        assert!((d - 1.0).abs() < 1e-9);
    }

    #[test]
    fn settle_time_sanity() {
        let calm = Spring::CALM.settle_time(100.0, 0.0, 0.1);
        let slow = Spring::new(8.0, 1.0).settle_time(100.0, 0.0, 0.1);
        assert!(calm > 0.2 && calm < 3.0, "{calm}");
        assert!(slow > calm);
        // Looser tolerance settles sooner.
        assert!(Spring::CALM.settle_time(100.0, 0.0, 5.0) < calm);
        // Already at rest.
        assert_eq!(Spring::CALM.settle_time(0.0, 0.0, 0.1), 0.0);
        // Undamped never settles.
        assert_eq!(Spring::new(10.0, 0.0).settle_time(1.0, 0.0, 0.01), MAX_SETTLE_SECS);
        // After the estimate the motion really is within eps.
        let s = Spring::BOUNCY;
        let t = s.settle_time(100.0, 0.0, 0.5);
        for i in 0..200 {
            let (d, _) = s.displacement(100.0, 0.0, t + i as f64 * 0.01);
            assert!(d.abs() <= 0.5);
        }
    }

    #[test]
    fn constructors_and_clamps() {
        let s = Spring::from_response(0.5, 0.25);
        assert!((s.omega - TAU / 0.5).abs() < 1e-9 && (s.zeta - 0.75).abs() < 1e-12);
        assert!(Spring::from_response(0.5, -0.5).zeta > 1.0);
        let n = Spring::new(f64::NAN, f64::NAN);
        assert!(n.omega > 0.0 && n.zeta == 0.0);
        assert_eq!(Spring::new(-5.0, -1.0).zeta, 0.0);
    }

    #[test]
    fn speed_scales_time() {
        let base = Spring::SNAPPY;
        let fast = base.with_speed(Speed::Fast);
        assert!(fast.omega > base.omega && fast.zeta == base.zeta);
        // Same shape, time compressed by the factor.
        let f = Speed::Fast.factor();
        let a = base.position(0.0, 1.0, 0.0, 0.1 * f);
        let b = fast.position(0.0, 1.0, 0.0, 0.1);
        assert!((a - b).abs() < 1e-9);
        let c = base.position(0.0, 1.0, 0.0, 0.1);
        let d = fast.position(0.0, 1.0, 0.0, 0.1 / f);
        assert!((c - d).abs() < 1e-9);
        assert!(
            Spring::CALM.with_speed(Speed::Slow).settle_time(1.0, 0.0, 0.01) > Spring::CALM.settle_time(1.0, 0.0, 0.01)
        );
    }
}
