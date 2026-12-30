use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::source::{CaptureSource, SourceFactory};
use super::time::Timestamp;

pub const ONE_GIB: u64 = 1 << 30;
pub const DEFAULT_MAX_MINUTES: u32 = 240;

pub fn is_valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 20
        && b[0..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'-'
        && b[16..20].iter().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(c))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    #[serde(rename = "")]
    None,
    Recording,
    Paused,
    Transcribing,
    Done,
    Interrupted,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: String,
    pub label: String,
    pub device: String,
    pub file: String,
    pub available: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub mic_quiet: bool,
    pub id: String,
    pub title: String,
    pub started_at: Timestamp,
    pub duration_ms: i64,
    pub status: Status,
    pub tracks: Vec<Track>,
    pub stt_engine: String,
    pub chat_session_id: String,
    pub source: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub call_app: String,
    pub dropped_ms: i64,
    pub progress: f64,
    pub live_lagging: bool,
    pub audio_deleted: bool,
    #[serde(skip_serializing_if = "is_zero_i64")]
    pub audio_bytes: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_i64(v: &i64) -> bool {
    *v == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Segment {
    pub track: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartOptions {
    pub system_audio: bool,
    pub source: String,
    pub call_app: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveState {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    pub mic_quiet: bool,
    pub status: Status,
    pub id: String,
    pub elapsed_ms: i64,
    pub mic_level: f32,
    pub system_level: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub mic_peak: f32,
    #[serde(skip_serializing_if = "is_zero_f32")]
    pub system_peak: f32,
    pub live_lagging: bool,
    pub last_lines: Vec<Segment>,
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

#[derive(Debug, Clone, PartialEq)]
pub enum RecorderEvent {
    State(Box<LiveState>),
    Progress { id: String, progress: f64 },
    Segment { id: String, segment: Segment },
    Done(Box<Meta>),
}

#[derive(Debug)]
pub enum RecorderError {
    Message(String),
    Io(io::Error),
    Json(serde_json::Error),
}

impl fmt::Display for RecorderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Message(m) => f.write_str(m),
            Self::Io(e) => e.fmt(f),
            Self::Json(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RecorderError {}

impl From<io::Error> for RecorderError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for RecorderError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

impl From<String> for RecorderError {
    fn from(m: String) -> Self {
        Self::Message(m)
    }
}

pub type FreeBytesFn = Arc<dyn Fn(&Path) -> io::Result<u64> + Send + Sync>;
pub type CreateChatFn = Arc<dyn Fn(&Meta) -> Result<String, String> + Send + Sync>;
pub type UpdateChatFn = Arc<dyn Fn(&Meta, &[Segment]) + Send + Sync>;
pub type DeleteChatFn = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;
pub type EmitFn = Arc<dyn Fn(RecorderEvent) + Send + Sync>;
pub type NotifyFn = Arc<dyn Fn(&str) + Send + Sync>;
pub type NowFn = Arc<dyn Fn() -> SystemTime + Send + Sync>;

#[derive(Clone)]
pub struct RecorderConfig {
    pub dir: PathBuf,
    pub mic_factory: Option<SourceFactory>,
    pub system_factory: Option<SourceFactory>,
    /// Shared selected mic id for WASAPI capture so settings updates apply without rebuilding factories.
    pub mic_device_slot: Option<Arc<Mutex<Option<String>>>>,
    pub engine: String,
    pub live: bool,
    pub live_unavailable: bool,
    pub max_minutes: u32,
    pub free_bytes: Option<FreeBytesFn>,
    pub create_chat: Option<CreateChatFn>,
    pub update_chat: Option<UpdateChatFn>,
    pub delete_chat: Option<DeleteChatFn>,
    pub emit: Option<EmitFn>,
    pub notify: Option<NotifyFn>,
    pub now: Option<NowFn>,
    pub local_offset_secs: Option<i64>,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        #[cfg(windows)]
        let free_bytes: Option<FreeBytesFn> = Some(Arc::new(crate::capture::sys::free_disk_bytes));
        #[cfg(not(windows))]
        let free_bytes: Option<FreeBytesFn> = None;

        Self {
            dir: PathBuf::new(),
            mic_factory: None,
            system_factory: None,
            mic_device_slot: None,
            engine: String::new(),
            live: false,
            live_unavailable: false,
            max_minutes: DEFAULT_MAX_MINUTES,
            free_bytes,
            create_chat: None,
            update_chat: None,
            delete_chat: None,
            emit: None,
            notify: None,
            now: None,
            local_offset_secs: None,
        }
    }
}

impl RecorderConfig {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), ..Self::default() }
    }

    #[cfg(windows)]
    pub fn with_wasapi(dir: impl Into<PathBuf>, mic_device: Option<String>) -> Self {
        use super::source::{CaptureDeviceEnumerator, WasapiCaptureSource, WindowsDeviceEnumerator};
        use crate::capture::wasapi::CaptureKind;

        let mic_slot = Arc::new(Mutex::new(mic_device));
        let slot_for_source = Arc::clone(&mic_slot);
        let enumerator: Arc<dyn CaptureDeviceEnumerator> = Arc::new(WindowsDeviceEnumerator);
        let mic_factory: SourceFactory = Arc::new(move || -> Arc<dyn CaptureSource> {
            Arc::new(WasapiCaptureSource::with_shared_device(
                CaptureKind::Microphone,
                Arc::clone(&slot_for_source),
                Arc::clone(&enumerator),
            ))
        });
        let system_factory: SourceFactory =
            Arc::new(|| -> Arc<dyn CaptureSource> { Arc::new(WasapiCaptureSource::new(CaptureKind::Loopback, None)) });
        Self {
            dir: dir.into(),
            mic_factory: Some(mic_factory),
            system_factory: Some(system_factory),
            mic_device_slot: Some(mic_slot),
            ..Self::default()
        }
    }

    pub(crate) fn now_timestamp(&self) -> Timestamp {
        let sys = self.now.as_ref().map_or_else(SystemTime::now, |f| f());
        Timestamp::from_system_time(sys)
    }
}
