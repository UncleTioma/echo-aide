pub mod callwatch;
pub mod library;
pub mod player;
pub mod service;
pub mod transcribe;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_callwatch;

#[cfg(windows)]
pub use callwatch::WindowsMicrophoneRegistry;
pub use callwatch::{
    call_app_name, CallWatchConfig, CallWatchHandle, CallWatchOptions, CallWatcher, MicrophoneRegistry, MicrophoneUse,
};
pub use library::{
    import_recordings, list_recent_recordings, summarize_recording, ImportReport, RecentRecording, RecordingEntry,
};
#[cfg(windows)]
pub use player::WasapiPlaybackBackend;
pub use player::{
    ChannelMute, DictaphonePlayer, PlaybackBackend, PlaybackEvent, PlayerState, PlayerStatus, StereoTrackSource,
};
pub use service::{DictaphoneConfig, DictaphoneService};
pub use transcribe::{
    deduplicate_echo, merge_segments_by_time, recognize_items, scan_wav, transcribe_recording, TranscribeCallbacks,
    TranscribeError,
};
