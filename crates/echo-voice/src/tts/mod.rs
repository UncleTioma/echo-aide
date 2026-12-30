//! Spoken replies: Piper sidecar, sentence by sentence, over the WASAPI player.
//! Silent while the dictaphone records.

mod chunk;
pub mod piper;
#[cfg(windows)]
pub mod sink;
mod speaker;
pub mod voices;

#[cfg(test)]
mod tests;

use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use echo_core::i18n::{tr, tr_args};

pub use chunk::{speech_chunks, MAX_CHUNK_CHARS};
pub use piper::PiperConfig;
#[cfg(windows)]
pub use piper::PiperSynth;
pub use speaker::Speaker;
pub use voices::VoicePaths;

/// 16-bit PCM of one synthesized piece.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub samples: Vec<i16>,
    pub rate: u32,
    pub channels: u16,
}

pub trait Synthesizer: Send + Sync {
    /// Blocks until the piece is ready. `cancel` is set before `abort` is called.
    fn synthesize(&self, sentence: &str, cancel: &AtomicBool) -> Result<Clip, TtsError>;
    /// Makes a running `synthesize` return soon. Must not block.
    fn abort(&self);
}

/// `true` if the clip was played to the end.
pub type DoneFn = Box<dyn FnOnce(bool) + Send>;

pub trait AudioSink: Send + Sync {
    /// Starts the clip and returns. `done` is called once, possibly from inside `stop`.
    fn play(&self, clip: Clip, done: DoneFn);
    /// Cuts the sound. Must not block.
    fn stop(&self);
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsEvent {
    Started,
    Finished,
    /// Cut by `stop`, a newer text or a recording.
    Stopped,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsError {
    PiperMissing(PathBuf),
    VoiceMissing(PathBuf),
    RuntimeMissing,
    /// The dictaphone is recording.
    Recording,
    Cancelled,
    Synthesis(String),
    Playback(String),
}

#[cfg(windows)]
fn runtime_missing_message() -> &'static str {
    echo_platform::vc_runtime::message()
}

#[cfg(not(windows))]
fn runtime_missing_message() -> &'static str {
    echo_core::i18n::tr("The Microsoft Visual C++ library is missing. Get it in Settings > Voice")
}

impl fmt::Display for TtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = |key: &str, p: &PathBuf| tr_args(key, &[("path", &p.display().to_string())]);
        match self {
            Self::PiperMissing(p) => f.write_str(&path("Piper is not installed: {path}", p)),
            Self::VoiceMissing(p) => f.write_str(&path("Voice model not found: {path}", p)),
            Self::RuntimeMissing => f.write_str(runtime_missing_message()),
            Self::Recording => f.write_str(tr("Speech is off while recording")),
            Self::Cancelled => f.write_str(tr("Speech was stopped")),
            Self::Synthesis(e) => f.write_str(&tr_args("Speech synthesis failed: {err}", &[("err", e)])),
            Self::Playback(e) => f.write_str(&tr_args("Audio playback failed: {err}", &[("err", e)])),
        }
    }
}

impl std::error::Error for TtsError {}
