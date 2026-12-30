//! The same windowed-sinc filter as `resample::Resampler`, with the weights computed once.
//! `Resampler` evaluates sin/cos per tap per sample, which cost ~7 % of a core for the two live
//! 48 kHz streams. Output is identical (tested); the phase count is 16000/gcd(rate, 16000),
//! small for every real device rate.

use std::f64::consts::PI;

const TARGET_RATE: i64 = 16_000;
const RADIUS: i64 = 48;
const TAPS: usize = 96;

struct Phase {
    weights: [f32; TAPS],
    total: f64,
}

pub struct Polyphase {
    rate: i64,
    step: i64,
    phases: Vec<Phase>,
    data: Vec<f32>,
    base: i64,
    total: i64,
    next: i64,
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

fn phase(frac: f64, cutoff: f64) -> Phase {
    let radius = RADIUS as f64;
    let mut weights = [0.0_f32; TAPS];
    let mut total = 0.0_f64;
    for (i, w) in weights.iter_mut().enumerate() {
        let x = (i as i64 - (RADIUS - 1)) as f64 - frac;
        if x.abs() >= radius {
            continue;
        }
        let mut v = if x.abs() > 1e-10 { (2.0 * PI * cutoff * x).sin() / (PI * x) } else { 2.0 * cutoff };
        v *= 0.42 + 0.5 * (PI * x / radius).cos() + 0.08 * (2.0 * PI * x / radius).cos();
        total += v;
        *w = v as f32;
    }
    Phase { weights, total }
}

impl Polyphase {
    /// `rate` must be non-zero.
    pub fn new(rate: u32) -> Self {
        let rate = i64::from(rate.max(1));
        let step = gcd(rate, TARGET_RATE);
        let cutoff = (7000.0 / rate as f64).min(0.45);
        let phases = (0..TARGET_RATE / step).map(|p| phase((p * step) as f64 / TARGET_RATE as f64, cutoff)).collect();
        Self { rate, step, phases, data: Vec::new(), base: 0, total: 0, next: 0 }
    }

    /// Clears `out` and appends every output sample whose look-ahead is available.
    pub fn process_into(&mut self, pcm: &[f32], out: &mut Vec<f32>) {
        out.clear();
        self.data.extend_from_slice(pcm);
        self.total += pcm.len() as i64;
        while self.next * self.rate < self.total * TARGET_RATE {
            let pos = self.next * self.rate;
            let center = pos / TARGET_RATE;
            if center + RADIUS >= self.total {
                break;
            }
            let phase = &self.phases[((pos % TARGET_RATE) / self.step) as usize];
            let first = center - (RADIUS - 1);
            let skip = (self.base - first).max(0) as usize;
            let start = (first + skip as i64 - self.base) as usize;
            let sum: f32 = phase.weights[skip..].iter().zip(&self.data[start..]).map(|(w, v)| w * v).sum();
            out.push((f64::from(sum) / phase.total) as f32);
            self.next += 1;
        }
        let keep = (self.next * self.rate / TARGET_RATE - RADIUS).min(self.total);
        if keep > self.base {
            self.data.drain(..(keep - self.base) as usize);
            self.base = keep;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resample::Resampler;

    #[test]
    fn matches_the_reference_resampler_in_uneven_chunks() {
        for rate in [8_000_u32, 22_050, 32_000, 44_100, 48_000, 96_000, 192_000] {
            let input: Vec<f32> = (0..rate as usize / 10)
                .map(|i| {
                    let t = i as f64 / f64::from(rate);
                    (0.4 * (2.0 * PI * 440.0 * t).sin() + 0.3 * (2.0 * PI * 3100.0 * t).sin()) as f32
                })
                .collect();
            let (mut fast, mut slow) = (Polyphase::new(rate), Resampler::new(rate));
            let (mut a, mut b) = (Vec::new(), Vec::new());
            let (mut all_a, mut all_b) = (Vec::new(), Vec::new());
            for chunk in input.chunks(317) {
                fast.process_into(chunk, &mut a);
                slow.process_into(chunk, &mut b);
                all_a.extend_from_slice(&a);
                all_b.extend_from_slice(&b);
            }
            assert_eq!(all_a.len(), all_b.len(), "rate {rate}");
            for (i, (x, y)) in all_a.iter().zip(&all_b).enumerate() {
                assert!((x - y).abs() < 1e-5, "rate {rate} sample {i}: {x} vs {y}");
            }
        }
    }
}
