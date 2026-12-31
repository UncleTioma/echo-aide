//! Numbers of the bar's motion: islands sliding in, icon magnification, press
//! squash and launch bounce. Pure; the compositor glue only reads them.

use crate::spring::{Speed, Spring};
use crate::stagger::Stagger;

/// What the user chose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarMotionPrefs {
    /// No magnification, no bounce, no travel.
    pub calm: bool,
    pub speed: Speed,
}

impl BarMotionPrefs {
    /// `speed` is `slow`, `normal` or `fast`; anything else is normal.
    pub fn parse(calm: bool, speed: &str) -> BarMotionPrefs {
        let speed = match speed {
            "slow" => Speed::Slow,
            "fast" => Speed::Fast,
            _ => Speed::Normal,
        };
        BarMotionPrefs { calm, speed }
    }

    /// The numbers to use. `reduced` is Windows' "animation effects" being off.
    pub fn resolve(self, reduced: bool) -> BarMotion {
        let still = self.calm || reduced;
        let k = self.speed.factor();
        BarMotion {
            slide: (!still).then(|| Spring::new(20.0, 0.9).with_speed(self.speed)),
            // Echo moves less than a dock: a quarter larger at most.
            magnify: if still { 0.0 } else { 0.25 },
            magnify_radius: 72.0,
            squash: (!reduced).then_some(if self.calm { 0.95 } else { 0.86 }),
            press: Spring::new(30.0, 0.75).with_speed(self.speed),
            bounce_height: if still { 0.0 } else { 7.0 },
            bounce_secs: 0.62 / k,
            // Stops by itself after about ten seconds if no window ever appears.
            bounces: (10.0 / (0.62 / k)).ceil() as u32,
            stagger: Stagger::new(if still { 0.0 } else { 0.11 / k }, 900.0, 0.15),
            app_slot: (!still).then(|| Spring::new(26.0, 0.92).with_speed(self.speed)),
            drop_land: (!still).then(|| Spring::new(26.0, 0.62).with_speed(self.speed)),
            drop_land_scale: if still { 1.0 } else { 1.15 },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarMotion {
    /// `None`: islands appear in place.
    pub slide: Option<Spring>,
    /// Extra scale of the icon under the pointer; 0 turns magnification off.
    pub magnify: f64,
    /// Distance (DIPs) at which magnification reaches zero.
    pub magnify_radius: f64,
    /// Scale of a pressed icon.
    pub squash: Option<f64>,
    pub press: Spring,
    /// Launch hop, DIPs; 0 turns it off.
    pub bounce_height: f64,
    pub bounce_secs: f64,
    pub bounces: u32,
    pub stagger: Stagger,
    pub app_slot: Option<Spring>,
    pub drop_land: Option<Spring>,
    pub drop_land_scale: f64,
}

impl BarMotion {
    /// Scale of an icon whose centre is `distance` from the pointer along the bar.
    /// The compositor runs the same curve from [`BarMotion::magnify_expression`].
    pub fn scale_at(&self, distance: f64) -> f64 {
        if self.magnify_radius <= 0.0 {
            return 1.0;
        }
        let n = (distance.abs() / self.magnify_radius).min(1.0);
        1.0 + self.magnify * (1.0 - n * n) * (1.0 - n * n)
    }

    /// Expression of one scale component. `p.x` is the pointer position along the bar,
    /// `p.on` fades 0..1 with the pointer's presence; `center` and `radius` are pixels.
    pub fn magnify_expression(&self, center: f32, radius: f32) -> String {
        let n = format!("Min(Abs(p.x - {center:.1}) / {radius:.1}, 1)");
        format!("1 + {:.3} * p.on * Square(1 - Square({n}))", self.magnify)
    }

    /// Order of appearance: the delay of each island, nearest to the pointer first.
    pub fn delays(&self, centers: &[f64], pointer: f64) -> Vec<f64> {
        centers.iter().map(|c| self.stagger.delay(c - pointer)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magnification_peaks_under_the_pointer_and_ends_at_the_radius() {
        let m = BarMotionPrefs::default().resolve(false);
        assert!((m.scale_at(0.0) - 1.25).abs() < 1e-9);
        assert!((m.scale_at(72.0) - 1.0).abs() < 1e-9);
        assert!((m.scale_at(500.0) - 1.0).abs() < 1e-9);
        let mut last = 2.0;
        for d in 0..=72 {
            let s = m.scale_at(f64::from(d));
            assert!(s <= last && m.scale_at(-f64::from(d)) == s);
            last = s;
        }
        assert!(m.magnify_expression(10.0, 72.0).contains("p.x - 10.0"));
    }

    #[test]
    fn delays_grow_with_distance() {
        let m = BarMotionPrefs::default().resolve(false);
        let d = m.delays(&[0.0, 300.0, 900.0], 0.0);
        assert!(d[0] == 0.0 && d[0] < d[1] && d[1] < d[2]);
    }

    #[test]
    fn calm_and_reduced_stand_still() {
        for m in [BarMotionPrefs::parse(true, "normal").resolve(false), BarMotionPrefs::default().resolve(true)] {
            assert!(m.slide.is_none() && m.magnify == 0.0 && m.bounce_height == 0.0);
            assert!(m.app_slot.is_none() && m.drop_land.is_none() && m.drop_land_scale == 1.0);
            assert!(m.delays(&[500.0], 0.0)[0] == 0.0 && m.scale_at(0.0) == 1.0);
        }
        assert!(BarMotionPrefs::default().resolve(true).squash.is_none());
        assert!(BarMotionPrefs::parse(true, "fast").resolve(false).squash.is_some());
    }

    #[test]
    fn three_speeds() {
        let at = |s| BarMotionPrefs::parse(false, s).resolve(false);
        let (slow, normal, fast) = (at("slow"), at("?"), at("fast"));
        assert!(slow.slide.unwrap().omega < normal.slide.unwrap().omega);
        assert!(normal.slide.unwrap().omega < fast.slide.unwrap().omega);
        assert!(slow.app_slot.unwrap().omega < normal.app_slot.unwrap().omega);
        assert!(normal.app_slot.unwrap().omega < fast.app_slot.unwrap().omega);
        assert!(slow.drop_land.unwrap().omega < fast.drop_land.unwrap().omega);
        assert!(slow.bounce_secs > fast.bounce_secs && slow.bounces < fast.bounces);
    }
}
