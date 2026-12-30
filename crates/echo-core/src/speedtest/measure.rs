//! From bytes on a time line to one number.

use std::time::Duration;

/// One cell of the time line, ms.
const BIN: u64 = 50;
/// No test is longer; also keeps nonsense times from taking memory.
const LAST: u64 = 60_000;
/// Speeds above this are a mistake in counting, not a connection.
pub const MAX_MBPS: f64 = 100_000.0;

pub const FIRST_STREAMS: usize = 4;
pub const MAX_STREAMS: usize = 8;
/// Below this one connection fills the line, and more only make the requests smaller.
const STREAMS_FROM_MBPS: f64 = 20.0;

pub fn median(values: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = values.iter().copied().filter(|v| v.is_finite() && *v >= 0.0).collect();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    match n {
        0 => None,
        _ if n % 2 == 1 => Some(v[n / 2]),
        _ => Some((v[n / 2 - 1] + v[n / 2]) / 2.0),
    }
}

/// Mean difference between neighbours, in the order they were measured.
pub fn jitter(values: &[f64]) -> Option<f64> {
    let v: Vec<f64> = values.iter().copied().filter(|v| v.is_finite() && *v >= 0.0).collect();
    (v.len() > 1).then(|| v.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (v.len() - 1) as f64)
}

/// Bytes that arrived, by when; times are ms since the phase began.
#[derive(Clone, Debug, Default)]
pub struct Timeline {
    bins: Vec<f64>,
}

impl Timeline {
    /// `bytes` that went evenly between `from` and `to`.
    pub fn add(&mut self, from: u64, to: u64, bytes: u64) {
        let from = from.min(LAST - 1);
        let to = to.clamp(from + 1, LAST);
        let last = (to - 1) / BIN;
        if self.bins.len() <= last as usize {
            self.bins.resize(last as usize + 1, 0.0);
        }
        let per_ms = bytes as f64 / (to - from) as f64;
        for bin in from / BIN..=last {
            let part = to.min((bin + 1) * BIN) - from.max(bin * BIN);
            self.bins[bin as usize] += per_ms * part as f64;
        }
    }

    /// Bytes in the whole cells between two times.
    fn sum(&self, from: u64, to: u64) -> f64 {
        let end = ((to / BIN) as usize).min(self.bins.len());
        let start = ((from / BIN) as usize).min(end);
        self.bins[start..end].iter().sum()
    }

    /// Mbit/s over the last `span` ms before `now`.
    pub fn recent(&self, now: u64, span: u64) -> f64 {
        let now = now / BIN * BIN;
        let from = now.saturating_sub(span) / BIN * BIN;
        if now == from {
            return 0.0;
        }
        mbps(self.sum(from, now), now - from)
    }

    /// The speed of the phase that ended at `end`: without the ramp-up, and without the slowest
    /// fifth and the fastest tenth of the windows, which are hiccups and bursts of a buffer.
    /// `None` when nothing sensible was measured.
    pub fn speed(&self, end: u64) -> Option<f64> {
        let end = end.min(LAST) / BIN * BIN;
        // A fast line spends its traffic in a moment.
        let window = match end {
            4000.. => 500,
            1500.. => 250,
            _ => BIN,
        };
        let count = end / window;
        if count < 4 {
            return None;
        }
        // Whole windows, counted back from the end.
        let first = end - count * window;
        let rates: Vec<f64> =
            (0..count).map(|i| mbps(self.sum(first + i * window, first + (i + 1) * window), window)).collect();
        let half = rates.len() / 2;
        let steady = median(&rates[half..])?;
        // The first window holds the connecting; the ramp-up never takes more than half.
        let ramp = rates.iter().position(|r| *r >= 0.8 * steady).unwrap_or(half).clamp(1, half);
        let mut rest = rates[ramp..].to_vec();
        rest.sort_by(f64::total_cmp);
        let (low, high) = (rest.len() / 5, rest.len() / 10);
        let kept = &rest[low..rest.len() - high];
        let speed = kept.iter().sum::<f64>() / kept.len() as f64;
        (speed.is_finite() && speed > 0.0 && speed <= MAX_MBPS).then_some(speed)
    }
}

fn mbps(bytes: f64, ms: u64) -> f64 {
    bytes * 8.0 / 1000.0 / ms.max(1) as f64
}

/// Request sizes of one direction.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub first: u64,
    pub min: u64,
    pub max: u64,
    /// How long one request should take.
    pub aim: Duration,
}

/// Cloudflare refuses most requests of 10,000,000 bytes and more that do not come from its own page
/// (HTTP 403 or 429, measured 2026-12-29); smaller ones pass. Echo does not pretend to be that page.
const BIGGEST: u64 = 9_000_000;

pub const DOWN: Sizes = Sizes { first: 100_000, min: 50_000, max: BIGGEST, aim: Duration::from_millis(1500) };
/// Uploads count when the server confirms them, so they are shorter.
pub const UP: Sizes = Sizes { first: 32_000, min: 16_000, max: BIGGEST, aim: Duration::from_millis(800) };

impl Sizes {
    /// The size after a request of `size` took `took`: as much as the connection takes in the aimed
    /// time, but at most eight times more at once.
    pub fn next(&self, size: u64, took: Duration) -> u64 {
        let secs = took.as_secs_f64().max(0.001);
        let wanted = size as f64 / secs * self.aim.as_secs_f64();
        (wanted as u64).min(size.saturating_mul(8)).clamp(self.min, self.max)
    }
}

/// How many connections to use after looking at the speed before and now.
pub fn streams(active: usize, before_mbps: f64, now_mbps: f64) -> usize {
    let growing = now_mbps >= STREAMS_FROM_MBPS && now_mbps > before_mbps * 1.1;
    if growing {
        (active + 2).min(MAX_STREAMS)
    } else {
        active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link of `rate` Mbit/s by time, sampled every 50 ms.
    fn line(ms: u64, rate: impl Fn(u64) -> f64) -> Timeline {
        let mut t = Timeline::default();
        for at in (0..ms).step_by(50) {
            t.add(at, at + 50, (rate(at) * 50.0 * 125.0) as u64);
        }
        t
    }

    fn close(got: Option<f64>, want: f64, within: f64) {
        let got = got.expect("a speed");
        assert!((got / want - 1.0).abs() <= within, "{got} instead of {want}");
    }

    #[test]
    fn a_steady_line_is_measured_exactly() {
        for rate in [1.0, 10.0, 94.0, 940.0] {
            close(line(8000, |_| rate).speed(8000), rate, 0.001);
            close(line(3200, |_| rate).speed(3200), rate, 0.001);
            close(line(600, |_| rate).speed(600), rate, 0.001);
        }
    }

    #[test]
    fn the_ramp_up_and_short_hiccups_are_left_out() {
        close(line(8000, |t| 100.0 * (t as f64 / 2500.0).min(1.0)).speed(8000), 100.0, 0.03);
        close(line(8000, |t| if (4000..4900).contains(&t) { 0.0 } else { 100.0 }).speed(8000), 100.0, 0.01);
        close(line(8000, |t| if t < 500 { 900.0 } else { 100.0 }).speed(8000), 100.0, 0.01);
    }

    #[test]
    fn a_line_that_becomes_slow_is_not_called_fast() {
        let got = line(8000, |t| if t < 3000 { 100.0 } else { 10.0 }).speed(8000).unwrap();
        // The plain average of the eight seconds is 43.75.
        assert!(got < 43.75, "{got}");
    }

    #[test]
    fn nothing_and_nonsense_have_no_speed() {
        assert_eq!(Timeline::default().speed(8000), None);
        assert_eq!(line(8000, |_| 0.0).speed(8000), None);
        assert_eq!(line(150, |_| 50.0).speed(150), None, "too short");
        assert_eq!(line(8000, |_| 1e9).speed(8000), None, "faster than any network");
        let mut t = Timeline::default();
        t.add(u64::MAX, 0, u64::MAX);
        t.add(9, 3, 100);
        assert!(t.bins.len() <= (LAST / BIN) as usize);
        assert!(t.recent(0, 1000) == 0.0 && t.recent(u64::MAX, 0) == 0.0);
        assert!(t.speed(u64::MAX).is_none_or(f64::is_finite));
    }

    #[test]
    fn bytes_are_kept_when_spread() {
        let mut t = Timeline::default();
        t.add(30, 1234, 1_000_000);
        t.add(1234, 1234, 500);
        assert!((t.sum(0, 60_000) - 1_000_500.0).abs() < 0.01);
    }

    #[test]
    fn median_and_jitter() {
        assert_eq!(median(&[30.0, 10.0, 20.0]), Some(20.0));
        assert_eq!(median(&[10.0, 40.0, 20.0, 30.0]), Some(25.0));
        assert_eq!(median(&[f64::NAN, -5.0]), None);
        assert_eq!(jitter(&[10.0, 14.0, 12.0]), Some(3.0));
        assert_eq!(jitter(&[10.0]), None);
        assert_eq!(jitter(&[f64::NAN, 10.0, f64::INFINITY]), None);
    }

    #[test]
    fn requests_grow_with_the_speed_and_stay_in_bounds() {
        // 1 Gbit/s over four connections gets there in a few requests.
        let mut size = DOWN.first;
        for _ in 0..3 {
            size = DOWN.next(size, Duration::from_secs_f64(size as f64 / 31e6));
        }
        assert_eq!(size, DOWN.max);
        // 1 Mbit/s over four connections: a request a second, not one for the whole phase.
        let slow = UP.next(UP.first, Duration::from_secs_f64(UP.first as f64 / 31e3));
        assert!((20_000..30_000).contains(&slow), "{slow}");
        assert_eq!(DOWN.next(DOWN.first, Duration::ZERO), 800_000);
        assert_eq!(DOWN.next(DOWN.first, Duration::from_secs(3600)), DOWN.min);
        assert_eq!(DOWN.next(u64::MAX, Duration::ZERO), DOWN.max);
    }

    #[test]
    fn connections_are_added_only_while_it_helps() {
        assert_eq!(streams(4, 100.0, 150.0), 6);
        assert_eq!(streams(6, 200.0, 300.0), 8);
        assert_eq!(streams(8, 200.0, 900.0), 8);
        assert_eq!(streams(4, 100.0, 104.0), 4);
        assert_eq!(streams(4, 0.0, 5.0), 4, "a slow line");
        assert_eq!(streams(4, f64::NAN, f64::NAN), 4);
    }
}
