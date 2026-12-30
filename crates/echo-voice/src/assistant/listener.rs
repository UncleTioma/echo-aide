//! Feeds capture chunks into the VAD and says when the request is over.

use crate::capture::CaptureEvent;
use crate::vad::{VadConfig, VadDetector};

/// A level report every this many 30 ms chunks is smooth enough and cheap.
const LEVEL_EVERY: u32 = 3;
/// RMS of loud speech; the meter is full there.
const FULL_SCALE_RMS: f64 = 0.15;

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// Microphone level 0..=1.
    Level(f32),
    Done {
        samples: Vec<f32>,
        has_speech: bool,
    },
    Failed(String),
}

pub struct Listener {
    vad: VadDetector,
    chunks: u32,
    done: bool,
}

impl Listener {
    pub fn new(cfg: VadConfig) -> Self {
        Self { vad: VadDetector::new(cfg), chunks: 0, done: false }
    }

    /// After `Done` or `Failed` the rest of the stream is ignored.
    pub fn push(&mut self, event: CaptureEvent) -> Option<Heard> {
        if self.done {
            return None;
        }
        match event {
            CaptureEvent::Chunk { pcm, .. } => {
                self.chunks += 1;
                if self.vad.process_frame(&pcm).done {
                    self.done = true;
                    let has_speech = self.vad.has_spoken();
                    let samples = if has_speech { self.vad.to_f32() } else { Vec::new() };
                    self.vad.reset();
                    return Some(Heard::Done { samples, has_speech });
                }
                self.chunks
                    .is_multiple_of(LEVEL_EVERY)
                    .then(|| Heard::Level((VadDetector::calculate_rms(&pcm) / FULL_SCALE_RMS).min(1.0) as f32))
            }
            CaptureEvent::Failed(message) => {
                self.done = true;
                Some(Heard::Failed(message))
            }
            // A lost device gives silence, which ends the request by itself.
            CaptureEvent::Opened { .. } | CaptureEvent::Disconnected(_) | CaptureEvent::Reconnected => None,
        }
    }
}
