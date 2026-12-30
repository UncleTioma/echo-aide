use std::collections::VecDeque;

pub const SAMPLE_RATE: u32 = 16_000;
pub const FRAME_SAMPLES: usize = 480;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechChunk {
    pub start_ms: i64,
    pub pcm: Vec<i16>,
    pub speech_ms: i64,
}

/// Retains at most one bounded utterance and ten seconds of noise RMS.
pub struct Segmenter {
    final_pass: bool,
    pending: Vec<i16>,
    frames: VecDeque<Vec<i16>>,
    rms: VecDeque<f64>,
    noise: VecDeque<f64>,
    offset: i64,
    start: i64,
    active: bool,
    above: usize,
    speech: usize,
    silent: usize,
    threshold: f64,
}

impl Segmenter {
    pub fn new(final_pass: bool) -> Self {
        Self {
            final_pass,
            pending: Vec::new(),
            frames: VecDeque::new(),
            rms: VecDeque::new(),
            noise: VecDeque::new(),
            offset: 0,
            start: 0,
            active: false,
            above: 0,
            speech: 0,
            silent: 0,
            threshold: 0.0,
        }
    }

    pub fn push(&mut self, pcm: &[i16]) -> Vec<SpeechChunk> {
        self.pending.extend_from_slice(pcm);
        let mut out = Vec::new();
        while self.pending.len() >= FRAME_SAMPLES {
            let frame: Vec<i16> = self.pending.drain(..FRAME_SAMPLES).collect();
            if let Some(chunk) = self.frame(frame) {
                out.push(chunk);
            }
        }
        out
    }

    fn frame(&mut self, frame: Vec<i16>) -> Option<SpeechChunk> {
        let mut sum = 0.0_f64;
        for &v in &frame {
            let f = f64::from(v) / 32768.0;
            sum += f * f;
        }
        let rms = (sum / frame.len() as f64).sqrt();

        // Freeze the noise estimate during an utterance: sustained speech must not
        // become its own noise floor after the ten-second history rolls over.
        if !self.active && self.above == 0 {
            let mut n: Vec<f64> = self.noise.iter().copied().collect();
            n.sort_by(f64::total_cmp);
            self.threshold = 0.004;
            if !n.is_empty() {
                self.threshold = self.threshold.max(3.0 * n[n.len() / 10]);
            }
        }
        let threshold = self.threshold;
        self.noise.push_back(rms);
        if self.noise.len() > 334 {
            self.noise.pop_front();
        }

        let voiced = rms > threshold;
        if voiced {
            self.above += 1;
            self.silent = 0;
        } else {
            self.above = 0;
            self.silent += 1;
        }

        let frame_len = frame.len() as i64;
        self.frames.push_back(frame);
        self.rms.push_back(rms);
        self.offset += frame_len;

        if !self.active {
            if self.above >= 3 {
                self.active = true;
                self.start = self.offset - (self.frames.len() * FRAME_SAMPLES) as i64;
                self.speech = 3;
            } else {
                if self.frames.len() > 13 {
                    self.frames.pop_front();
                    self.rms.pop_front();
                }
                return None;
            }
        } else if voiced {
            self.speech += 1;
        }

        let (max_frames, silence_frames) = if self.final_pass { (1000, 40) } else { (666, 24) };
        if self.frames.len() >= max_frames {
            let mut cut = self.frames.len();
            let mut lowest = f64::MAX;
            for (i, &r) in self.rms.iter().enumerate().skip(self.frames.len() - 100) {
                if i > 0 && r < lowest {
                    lowest = r;
                    cut = i + 1;
                }
            }
            return self.emit(cut, false);
        }
        if self.silent >= silence_frames {
            let cut = (self.frames.len() as isize - self.silent as isize + 7).max(1) as usize;
            return self.emit(cut, true);
        }
        None
    }

    fn emit(&mut self, cut: usize, ended: bool) -> Option<SpeechChunk> {
        let mut pcm = Vec::with_capacity(cut * FRAME_SAMPLES);
        for f in self.frames.iter().take(cut) {
            pcm.extend_from_slice(f);
        }
        let chunk = SpeechChunk {
            start_ms: self.start * 1000 / i64::from(SAMPLE_RATE),
            pcm,
            speech_ms: (self.speech * 30) as i64,
        };
        let valid = self.speech >= 10;
        self.start += (cut * FRAME_SAMPLES) as i64;
        self.frames.drain(..cut);
        self.rms.drain(..cut);
        self.speech = 0;
        self.above = 0;
        if ended {
            self.frames.clear();
            self.rms.clear();
            self.active = false;
            self.silent = 0;
        } else {
            for &r in &self.rms {
                if r > 0.004 {
                    self.speech += 1;
                }
            }
        }
        if valid {
            Some(chunk)
        } else {
            None
        }
    }

    pub fn flush(&mut self) -> Vec<SpeechChunk> {
        let mut out = Vec::new();
        if !self.pending.is_empty() {
            let mut f = vec![0_i16; FRAME_SAMPLES];
            let n = self.pending.len().min(FRAME_SAMPLES);
            f[..n].copy_from_slice(&self.pending[..n]);
            self.pending.clear();
            if let Some(chunk) = self.frame(f) {
                out.push(chunk);
                return out;
            }
        }
        if self.active && !self.frames.is_empty() {
            if let Some(chunk) = self.emit(self.frames.len(), true) {
                out.push(chunk);
            }
        }
        out
    }
}
