//! The real microphone for voice mode.

use std::any::Any;

use super::CaptureSink;
use crate::capture::session::{CaptureConfig, CaptureHandle};
use crate::capture::sys::qpc_now;
use crate::capture::wasapi::CaptureKind;
use crate::capture::CaptureEvent;

/// Drops the first `skip` samples, so the listening cue from the speakers is not heard as speech.
pub fn after_cue(mut sink: CaptureSink, skip: usize) -> CaptureSink {
    let mut left = skip;
    Box::new(move |event| match event {
        CaptureEvent::Chunk { ref pcm, .. } if left > 0 => left = left.saturating_sub(pcm.len()),
        other => sink(other),
    })
}

/// The cue (80 ms) and the start of `PlaySound`, in 16 kHz samples.
pub const CUE_SKIP: usize = 2400;

/// `device` is the endpoint id; `None` (or a vanished id) is the Windows default.
pub fn open(device: Option<String>, sink: CaptureSink) -> Result<Box<dyn Any>, String> {
    let cfg = CaptureConfig { kind: CaptureKind::Microphone, device, origin: qpc_now() };
    CaptureHandle::start(cfg, sink).map(|h| Box::new(h) as Box<dyn Any>).map_err(|e| e.to_string())
}
