//! Lock-free level meter shared between the audio thread and the UI.

use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Level {
    /// RMS of the last chunk, 0.0..=1.0 of full scale.
    pub rms: f32,
    pub peak: f32,
}

#[derive(Debug, Default)]
pub struct LevelMeter {
    rms: AtomicU32,
    peak: AtomicU32,
}

impl LevelMeter {
    pub fn record(&self, pcm: &[i16]) {
        if pcm.is_empty() {
            return;
        }
        let mut sum = 0.0_f64;
        let mut peak = 0_i32;
        for &s in pcm {
            let v = f64::from(s) / 32768.0;
            sum += v * v;
            peak = peak.max(i32::from(s).abs());
        }
        let rms = (sum / pcm.len() as f64).sqrt() as f32;
        self.rms.store(rms.to_bits(), Ordering::Relaxed);
        self.peak.store((peak as f32 / 32768.0).min(1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn get(&self) -> Level {
        Level {
            rms: f32::from_bits(self.rms.load(Ordering::Relaxed)),
            peak: f32::from_bits(self.peak.load(Ordering::Relaxed)),
        }
    }

    pub fn reset(&self) {
        self.rms.store(0, Ordering::Relaxed);
        self.peak.store(0, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rms_and_peak() {
        let m = LevelMeter::default();
        m.record(&[16384, -16384, 16384, -16384]);
        let l = m.get();
        assert!((l.rms - 0.5).abs() < 1e-6);
        assert!((l.peak - 0.5).abs() < 1e-6);
        m.record(&[]);
        assert!((m.get().rms - 0.5).abs() < 1e-6, "empty chunk keeps the value");
        m.record(&[i16::MIN]);
        assert_eq!(m.get().peak, 1.0);
        m.reset();
        assert_eq!(m.get(), Level::default());
    }
}
