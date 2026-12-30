//! Audio capture: microphone and loopback to 16 kHz mono chunks, dual-channel recorder.
//!
//! `format`, `level`, `core` and `recorder` are platform-free and unit-tested; `wasapi` and
//! `session` hold the WASAPI glue (Windows only).

pub mod core;
pub mod format;
pub mod level;
pub mod polyphase;
pub mod recorder;
#[cfg(windows)]
pub mod sys;

#[cfg(windows)]
pub mod session;
#[cfg(windows)]
pub mod wasapi;

pub use self::core::{CaptureEvent, CHUNK};
pub use self::level::{Level, LevelMeter};
