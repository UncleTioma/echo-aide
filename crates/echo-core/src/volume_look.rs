//! How a volume level looks on the Echo pill. Pure: numbers in, shapes out.

/// Below this many percent the speaker has one wave, from here on two.
const LOUD_PERCENT: u8 = 50;

/// The whole percent a level is written as; the drawn level rests on the same step.
pub fn percent(level: f32) -> u8 {
    if level.is_nan() {
        return 0;
    }
    (level.clamp(0.0, 1.0) * 100.0).round() as u8
}

/// Waves next to the speaker: none when silent, one when low, two when high.
pub fn waves(percent: u8) -> u8 {
    match percent {
        0 => 0,
        p if p < LOUD_PERCENT => 1,
        _ => 2,
    }
}

/// Whether the system volume is off: muted, or rounding to 0 percent.
pub fn silent(level: f32, muted: bool) -> bool {
    muted || percent(level) == 0
}

/// `(width, height)` of the filled part of a round-ended track of `size`, vertically centred in it.
/// From 1% up it is never narrower than its own height, so both ends stay round; below that
/// (only on the way to or from silence) it is a dot that shrinks to nothing.
pub fn fill(level: f32, size: (f32, f32)) -> Option<(f32, f32)> {
    let (w, h) = size;
    let level = level.clamp(0.0, 1.0);
    if level.is_nan() || level <= 0.0 || w < h {
        return None;
    }
    let dot = (level * 100.0).min(1.0) * h;
    Some((dot + (w - h) * (level - 0.01).max(0.0) / 0.99, dot))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_percent_is_what_is_written() {
        assert_eq!([0.0, 0.004, 0.006, 0.2, 0.999, 1.0].map(percent), [0, 0, 1, 20, 100, 100]);
        assert_eq!([-1.0, 7.0, f32::NAN].map(percent), [0, 100, 0]);
    }

    #[test]
    fn waves_follow_the_level() {
        assert_eq!([0, 1, 20, 49, 50, 64, 100].map(waves), [0, 1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn silent_when_muted_or_rounds_to_zero() {
        assert!(silent(0.0, false));
        assert!(silent(0.004, false));
        assert!(!silent(0.005, false));
        assert!(!silent(0.01, false));
        assert!(silent(0.5, true));
    }

    #[test]
    fn silence_leaves_no_dot_and_full_fills_the_track() {
        let size = (120.0, 6.0);
        assert_eq!(fill(0.0, size), None);
        assert_eq!(fill(f32::NAN, size), None);
        assert_eq!(fill(1.0, size), Some(size));
        assert_eq!(fill(0.5, (4.0, 6.0)), None, "no room for a round end");
    }

    #[test]
    fn a_quiet_level_keeps_its_round_end_and_the_width_only_grows() {
        let size = (120.0, 6.0);
        assert_eq!(fill(0.01, size), Some((6.0, 6.0)));
        let mut last = 0.0;
        for i in 1..=1000 {
            let level = i as f32 / 1000.0;
            let (w, h) = fill(level, size).expect("some fill");
            assert!(w > last && w >= h && w <= 120.0, "{level}: {w}x{h}");
            assert!(level < 0.01 || (h - 6.0).abs() < 1e-3);
            last = w;
        }
    }
}
