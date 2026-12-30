#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    pub sample_rate: u32,
    pub frame_duration_ms: u32,
    pub energy_threshold: f64,
    pub silence_duration_ms: u32,
    pub initial_silence_duration_ms: u32,
    pub max_duration_ms: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            frame_duration_ms: 30,
            energy_threshold: 0.006,
            silence_duration_ms: 1_200,
            initial_silence_duration_ms: 4_000,
            max_duration_ms: 15_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VadDecision {
    pub done: bool,
    pub is_speech: bool,
}

pub struct VadDetector {
    cfg: VadConfig,
    frame_size: usize,
    silence_frames: u32,
    total_frames: u32,
    has_spoken: bool,
    buffer: Vec<i16>,
}

impl VadDetector {
    pub fn new(cfg: VadConfig) -> Self {
        let frame_size = (cfg.sample_rate as usize * cfg.frame_duration_ms as usize) / 1000;
        let capacity = cfg.sample_rate as usize * 5;
        Self {
            cfg,
            frame_size,
            silence_frames: 0,
            total_frames: 0,
            has_spoken: false,
            buffer: Vec::with_capacity(capacity),
        }
    }

    pub fn frame_size(&self) -> usize {
        self.frame_size
    }

    pub fn calculate_rms(frame: &[i16]) -> f64 {
        if frame.is_empty() {
            return 0.0;
        }
        let mut sum = 0.0_f64;
        for &sample in frame {
            let normalized = f64::from(sample) / 32768.0;
            sum += normalized * normalized;
        }
        (sum / frame.len() as f64).sqrt()
    }

    pub fn process_frame(&mut self, frame: &[i16]) -> VadDecision {
        self.buffer.extend_from_slice(frame);
        self.total_frames = self.total_frames.saturating_add(1);

        let rms = Self::calculate_rms(frame);
        let is_speech = rms >= self.cfg.energy_threshold;

        if is_speech {
            self.has_spoken = true;
            self.silence_frames = 0;
        } else if self.has_spoken {
            self.silence_frames = self.silence_frames.saturating_add(1);
            let silence_elapsed_ms = self.silence_frames.saturating_mul(self.cfg.frame_duration_ms);
            if silence_elapsed_ms >= self.cfg.silence_duration_ms {
                return VadDecision { done: true, is_speech: false };
            }
        } else if self.cfg.initial_silence_duration_ms > 0 {
            let initial_elapsed_ms = self.total_frames.saturating_mul(self.cfg.frame_duration_ms);
            if initial_elapsed_ms >= self.cfg.initial_silence_duration_ms {
                return VadDecision { done: true, is_speech: false };
            }
        }

        let total_elapsed_ms = self.total_frames.saturating_mul(self.cfg.frame_duration_ms);
        if total_elapsed_ms >= self.cfg.max_duration_ms {
            return VadDecision { done: true, is_speech };
        }

        VadDecision { done: false, is_speech }
    }

    pub fn has_spoken(&self) -> bool {
        self.has_spoken
    }

    pub fn samples(&self) -> &[i16] {
        &self.buffer
    }

    pub fn to_f32(&self) -> Vec<f32> {
        let mut out = Vec::with_capacity(self.buffer.len());
        self.to_f32_into(&mut out);
        out
    }

    pub fn to_f32_into(&self, out: &mut Vec<f32>) {
        out.clear();
        out.extend(self.buffer.iter().map(|&s| s as f32 / 32768.0));
    }

    pub fn reset(&mut self) {
        self.silence_frames = 0;
        self.total_frames = 0;
        self.has_spoken = false;
        self.buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn generate_sine_wave(freq: f64, sample_rate: u32, duration_ms: u32, amplitude: f64) -> Vec<i16> {
        let num_samples = (sample_rate as usize * duration_ms as usize) / 1000;
        let mut samples = Vec::with_capacity(num_samples);
        for i in 0..num_samples {
            let t = i as f64 / f64::from(sample_rate);
            let val = (2.0 * PI * freq * t).sin() * amplitude * 32767.0;
            samples.push(val as i16);
        }
        samples
    }

    #[test]
    fn speech_and_silence_cutoff() {
        let cfg = VadConfig {
            sample_rate: 16_000,
            frame_duration_ms: 30,
            energy_threshold: 0.02,
            silence_duration_ms: 120,
            initial_silence_duration_ms: 0,
            max_duration_ms: 5_000,
        };

        let mut detector = VadDetector::new(cfg);
        let frame_size = detector.frame_size();
        assert_eq!(frame_size, 480);

        let speech_samples = generate_sine_wave(440.0, 16_000, 30, 0.5);
        let decision = detector.process_frame(&speech_samples);
        assert!(!decision.done);
        assert!(decision.is_speech);

        let silence_samples = vec![0_i16; frame_size];
        for _ in 0..3 {
            let step = detector.process_frame(&silence_samples);
            assert!(!step.done);
            assert!(!step.is_speech);
        }

        let step = detector.process_frame(&silence_samples);
        assert!(step.done);
        assert!(!step.is_speech);

        let all_samples = detector.samples();
        let expected_total = frame_size * 5;
        assert_eq!(all_samples.len(), expected_total);

        let f32_samples = detector.to_f32();
        assert_eq!(f32_samples.len(), all_samples.len());
    }

    #[test]
    fn max_duration() {
        let cfg = VadConfig {
            sample_rate: 16_000,
            frame_duration_ms: 30,
            energy_threshold: 0.02,
            silence_duration_ms: 1_000,
            initial_silence_duration_ms: 0,
            max_duration_ms: 90,
        };

        let mut detector = VadDetector::new(cfg);
        let speech_samples = generate_sine_wave(440.0, 16_000, 30, 0.5);

        assert!(!detector.process_frame(&speech_samples).done);
        assert!(!detector.process_frame(&speech_samples).done);
        assert!(detector.process_frame(&speech_samples).done);
    }

    #[test]
    fn default_config_initial_silence_and_reset() {
        let cfg = VadConfig::default();
        assert_eq!(cfg.sample_rate, 16_000);
        assert_eq!(cfg.frame_duration_ms, 30);
        assert!((cfg.energy_threshold - 0.006).abs() < 1e-12);
        assert_eq!(cfg.silence_duration_ms, 1_200);
        assert_eq!(cfg.initial_silence_duration_ms, 4_000);
        assert_eq!(cfg.max_duration_ms, 15_000);

        assert!(VadDetector::calculate_rms(&[]).abs() < 1e-12);

        let mut detector = VadDetector::new(VadConfig { initial_silence_duration_ms: 90, ..cfg });
        let silence = vec![0_i16; detector.frame_size()];
        assert!(!detector.process_frame(&silence).done);
        assert!(!detector.process_frame(&silence).done);
        let final_step = detector.process_frame(&silence);
        assert!(final_step.done);
        assert!(!detector.has_spoken());

        detector.reset();
        assert!(detector.samples().is_empty());
        assert!(!detector.has_spoken());
    }
}
