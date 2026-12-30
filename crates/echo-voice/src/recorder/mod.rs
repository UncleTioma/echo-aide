pub mod activity;
pub mod bar;
pub mod gain;
pub mod readretry;
pub mod segmenter;
pub mod service;
pub mod source;
pub mod time;
pub mod types;
mod worker;

#[cfg(test)]
mod tests;

pub use activity::{ActivityGuard, RecordingActivity};
pub use gain::{
    limit_sample, normalize_segment, open_stereo, playback_gains, speech_gain, QuietMeter, StereoReader,
};
pub use readretry::{read_file_retry, write_json_atomic};
pub use segmenter::{Segmenter, SpeechChunk, FRAME_SAMPLES, SAMPLE_RATE};
pub use service::{default_recording_title, RecorderService};
pub use worker::LiveItem;
#[cfg(windows)]
pub use source::{WasapiCaptureSource, WindowsDeviceEnumerator};
pub use source::{resolve_mic_target, CaptureDeviceEnumerator, CaptureSource, FakeDeviceEnumerator, FakeSource, SourceFactory};
pub use time::Timestamp;
pub use types::{
    is_valid_id, CreateChatFn, DeleteChatFn, EmitFn, FreeBytesFn, LiveState, Meta, NotifyFn, NowFn, RecorderConfig,
    RecorderError, RecorderEvent, Segment, StartOptions, Status, Track, UpdateChatFn, DEFAULT_MAX_MINUTES, ONE_GIB,
};
