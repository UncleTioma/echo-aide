use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::recorder::{limit_sample, playback_gains, SAMPLE_RATE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChannelMute {
    pub left_mic: bool,
    pub right_other: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerStatus {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackEvent {
    Started,
    Finished,
    Stopped,
    Failed(String),
}

#[cfg(windows)]
impl From<crate::playback::PlayerEvent> for PlaybackEvent {
    fn from(ev: crate::playback::PlayerEvent) -> Self {
        match ev {
            crate::playback::PlayerEvent::Started => Self::Started,
            crate::playback::PlayerEvent::Finished => Self::Finished,
            crate::playback::PlayerEvent::Stopped => Self::Stopped,
            crate::playback::PlayerEvent::Failed(e) => Self::Failed(e),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerState {
    pub recording_id: Option<String>,
    pub status: PlayerStatus,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub rate: u32,
    pub mute: ChannelMute,
    pub error: Option<String>,
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            recording_id: None,
            status: PlayerStatus::Stopped,
            position_ms: 0,
            duration_ms: 0,
            rate: SAMPLE_RATE,
            mute: ChannelMute::default(),
            error: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct PlayerControls {
    current_frame: AtomicU64,
    left_muted: AtomicBool,
    right_muted: AtomicBool,
}

impl PlayerControls {
    pub fn set_frame(&self, frame: u64) {
        self.current_frame.store(frame, Ordering::Release);
    }

    pub fn current_frame(&self) -> u64 {
        self.current_frame.load(Ordering::Acquire)
    }

    pub fn set_mute(&self, mute: ChannelMute) {
        self.left_muted.store(mute.left_mic, Ordering::Release);
        self.right_muted.store(mute.right_other, Ordering::Release);
    }

    pub fn mute(&self) -> ChannelMute {
        ChannelMute {
            left_mic: self.left_muted.load(Ordering::Acquire),
            right_other: self.right_muted.load(Ordering::Acquire),
        }
    }
}

struct TrackMeta {
    data_offset: u64,
    frames: u64,
    rate: u32,
}

fn bad_wav(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn inspect_mono_wav(file: &mut File) -> io::Result<TrackMeta> {
    let file_len = file.metadata()?.len();
    file.seek(SeekFrom::Start(0))?;
    let mut head = [0_u8; 12];
    file.read_exact(&mut head)?;
    if &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Err(bad_wav("not a WAV file"));
    }
    let mut format: Option<(u16, u32)> = None;
    loop {
        let mut h = [0_u8; 8];
        file.read_exact(&mut h)?;
        let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
        if &h[..4] == b"data" {
            let Some((channels, rate)) = format else {
                return Err(bad_wav("data before fmt"));
            };
            if channels != 1 {
                return Err(bad_wav("dictaphone track must be mono"));
            }
            let data_offset = file.stream_position()?;
            let available = file_len.saturating_sub(data_offset).min(size);
            return Ok(TrackMeta { data_offset, frames: available / 2, rate });
        }
        let mut skip = size + (size & 1);
        if &h[..4] == b"fmt " && size >= 16 {
            let mut f = [0_u8; 16];
            file.read_exact(&mut f)?;
            skip -= 16;
            let tag = u16::from_le_bytes([f[0], f[1]]);
            let channels = u16::from_le_bytes([f[2], f[3]]);
            let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            let bits = u16::from_le_bytes([f[14], f[15]]);
            if tag != 1 || bits != 16 || channels != 1 || rate == 0 {
                return Err(bad_wav("only 16-bit mono PCM WAV supported"));
            }
            format = Some((channels, rate));
        }
        let jump = i64::try_from(skip).map_err(|_| bad_wav("chunk too large"))?;
        file.seek(SeekFrom::Current(jump))?;
    }
}

fn read_exact_or_eof(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        let n = file.read(&mut buf[filled..])?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Ok(filled)
}

/// Stereo PCM stream for a recording: left channel = microphone, right channel = other side.
pub struct StereoTrackSource {
    files: [Option<File>; 2],
    data_offsets: [u64; 2],
    frame_counts: [u64; 2],
    total_frames: u64,
    position_frame: u64,
    rate: u32,
    gains: [f64; 2],
    controls: Arc<PlayerControls>,
    scratch: [Vec<u8>; 2],
}

impl StereoTrackSource {
    pub fn open(dir: &Path, start_frame: u64, controls: Arc<PlayerControls>) -> io::Result<Self> {
        let mut files: [Option<File>; 2] = [None, None];
        let mut data_offsets = [0_u64; 2];
        let mut frame_counts = [0_u64; 2];
        let mut rate: Option<u32> = None;
        let mut total_frames = 0_u64;

        for (i, name) in ["mic.wav", "system.wav"].iter().enumerate() {
            let mut file = match File::open(dir.join(name)) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            let meta = inspect_mono_wav(&mut file)?;
            if let Some(prev) = rate {
                if prev != meta.rate {
                    return Err(bad_wav("recording tracks must have equal sample rates"));
                }
            } else {
                rate = Some(meta.rate);
            }
            data_offsets[i] = meta.data_offset;
            frame_counts[i] = meta.frames;
            total_frames = total_frames.max(meta.frames);
            files[i] = Some(file);
        }

        let Some(rate) = rate else {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        };
        if total_frames == 0 {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }

        let gains = playback_gains(dir, &mut files)?;
        let clamped_start = start_frame.min(total_frames);
        for (i, slot) in files.iter_mut().enumerate() {
            if let Some(f) = slot.as_mut() {
                let offset_frames = clamped_start.min(frame_counts[i]);
                f.seek(SeekFrom::Start(data_offsets[i] + offset_frames * 2))?;
            }
        }
        controls.set_frame(clamped_start);

        Ok(Self {
            files,
            data_offsets,
            frame_counts,
            total_frames,
            position_frame: clamped_start,
            rate,
            gains,
            controls,
            scratch: [Vec::new(), Vec::new()],
        })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn total_frames(&self) -> u64 {
        self.total_frames
    }

    pub fn duration_ms(&self) -> u64 {
        self.total_frames.saturating_mul(1000) / u64::from(self.rate)
    }

    pub fn data_offsets(&self) -> [u64; 2] {
        self.data_offsets
    }

    pub fn fill_interleaved(&mut self, dst: &mut [i16]) -> usize {
        let max_frames = dst.len() / 2;
        let remaining = self.total_frames.saturating_sub(self.position_frame);
        let frames = max_frames.min(remaining as usize);
        if frames == 0 {
            return 0;
        }

        for (ch, slot) in self.files.iter_mut().enumerate() {
            self.scratch[ch].clear();
            let Some(f) = slot.as_mut() else {
                continue;
            };
            let track_rem = self.frame_counts[ch].saturating_sub(self.position_frame);
            let track_frames = frames.min(track_rem as usize);
            if track_frames == 0 {
                continue;
            }
            self.scratch[ch].resize(track_frames * 2, 0);
            if let Ok(read) = read_exact_or_eof(f, &mut self.scratch[ch]) {
                self.scratch[ch].truncate(read & !1);
            } else {
                self.scratch[ch].clear();
            }
        }

        let mute = self.controls.mute();
        for (i, out) in dst.as_chunks_mut::<2>().0.iter_mut().take(frames).enumerate() {
            out[0] = if mute.left_mic { 0 } else { sample_at(&self.scratch[0], i, self.gains[0]) };
            out[1] = if mute.right_other { 0 } else { sample_at(&self.scratch[1], i, self.gains[1]) };
        }

        self.position_frame += frames as u64;
        self.controls.set_frame(self.position_frame);
        frames
    }
}

fn sample_at(buf: &[u8], frame_idx: usize, gain: f64) -> i16 {
    let idx = frame_idx * 2;
    if idx + 1 >= buf.len() {
        return 0;
    }
    let raw = i16::from_le_bytes([buf[idx], buf[idx + 1]]);
    limit_sample((f64::from(raw) / 32768.0) * gain)
}

#[cfg(windows)]
impl crate::playback::PcmSource for StereoTrackSource {
    fn fill(&mut self, dst: &mut [i16]) -> usize {
        self.fill_interleaved(dst)
    }
}

pub trait PlaybackBackend: Send + Sync {
    fn play_stereo(&self, source: StereoTrackSource);
    fn stop(&self);
}

#[cfg(windows)]
pub struct WasapiPlaybackBackend {
    player: crate::playback::Player,
}

#[cfg(windows)]
impl WasapiPlaybackBackend {
    pub fn new(on_event: impl Fn(PlaybackEvent) + Send + 'static) -> windows::core::Result<Self> {
        let player = crate::playback::Player::new(move |ev| on_event(ev.into()))?;
        Ok(Self { player })
    }
}

#[cfg(windows)]
impl PlaybackBackend for WasapiPlaybackBackend {
    fn play_stereo(&self, source: StereoTrackSource) {
        let rate = source.rate();
        let req = crate::playback::PlayRequest::new(Box::new(source), rate, 2);
        self.player.play(req);
    }

    fn stop(&self) {
        self.player.stop();
    }
}

struct PlayerInner {
    recording_dir: Option<PathBuf>,
    recording_id: Option<String>,
    status: PlayerStatus,
    position_frame: u64,
    total_frames: u64,
    rate: u32,
    error: Option<String>,
    generation: u64,
}

impl Default for PlayerInner {
    fn default() -> Self {
        Self {
            recording_dir: None,
            recording_id: None,
            status: PlayerStatus::Stopped,
            position_frame: 0,
            total_frames: 0,
            rate: SAMPLE_RATE,
            error: None,
            generation: 0,
        }
    }
}

pub struct DictaphonePlayer {
    backend: Arc<dyn PlaybackBackend>,
    controls: Arc<PlayerControls>,
    inner: Mutex<PlayerInner>,
}

impl DictaphonePlayer {
    pub fn new(backend: Arc<dyn PlaybackBackend>) -> Self {
        Self { backend, controls: Arc::new(PlayerControls::default()), inner: Mutex::new(PlayerInner::default()) }
    }

    pub fn load(&self, recordings_dir: &Path, id: &str) -> io::Result<PlayerState> {
        let dir = recordings_dir.join(id);
        let probe = StereoTrackSource::open(&dir, 0, Arc::clone(&self.controls))?;
        let rate = probe.rate();
        let total_frames = probe.total_frames();
        drop(probe);

        {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.generation = st.generation.wrapping_add(1);
            st.recording_dir = Some(dir);
            st.recording_id = Some(id.to_string());
            st.status = PlayerStatus::Stopped;
            st.position_frame = 0;
            st.total_frames = total_frames;
            st.rate = rate;
            st.error = None;
        }
        self.controls.set_frame(0);
        self.backend.stop();
        Ok(self.state())
    }

    pub fn play(&self) -> io::Result<PlayerState> {
        let (dir, start_frame) = {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let Some(dir) = st.recording_dir.clone() else {
                return Err(io::Error::new(io::ErrorKind::NotFound, "no recording loaded"));
            };
            if st.position_frame >= st.total_frames {
                st.position_frame = 0;
            }
            st.generation = st.generation.wrapping_add(1);
            st.status = PlayerStatus::Playing;
            st.error = None;
            (dir, st.position_frame)
        };
        let src = StereoTrackSource::open(&dir, start_frame, Arc::clone(&self.controls))?;
        self.backend.play_stereo(src);
        Ok(self.state())
    }

    pub fn pause(&self) -> PlayerState {
        let should_stop = {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if st.status != PlayerStatus::Playing {
                return snapshot_state(&st, &self.controls);
            }
            st.generation = st.generation.wrapping_add(1);
            st.position_frame = self.controls.current_frame().min(st.total_frames);
            st.status = PlayerStatus::Paused;
            true
        };
        if should_stop {
            self.backend.stop();
        }
        self.state()
    }

    pub fn toggle(&self) -> io::Result<PlayerState> {
        let status = self.inner.lock().unwrap_or_else(|e| e.into_inner()).status;
        if status == PlayerStatus::Playing {
            Ok(self.pause())
        } else {
            self.play()
        }
    }

    pub fn stop(&self) -> PlayerState {
        {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            st.generation = st.generation.wrapping_add(1);
            st.status = PlayerStatus::Stopped;
            st.position_frame = 0;
        }
        self.controls.set_frame(0);
        self.backend.stop();
        self.state()
    }

    pub fn seek_ms(&self, position_ms: u64) -> io::Result<PlayerState> {
        let (restart_dir, target_frame) = {
            let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let target = position_ms.saturating_mul(u64::from(st.rate)).saturating_div(1000).min(st.total_frames);
            st.position_frame = target;
            self.controls.set_frame(target);
            if st.status == PlayerStatus::Playing {
                st.generation = st.generation.wrapping_add(1);
                (st.recording_dir.clone(), target)
            } else {
                (None, target)
            }
        };
        if let Some(dir) = restart_dir {
            let src = StereoTrackSource::open(&dir, target_frame, Arc::clone(&self.controls))?;
            self.backend.play_stereo(src);
        }
        Ok(self.state())
    }

    pub fn set_mute(&self, mute: ChannelMute) -> PlayerState {
        self.controls.set_mute(mute);
        self.state()
    }

    pub fn generation(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).generation
    }

    pub fn handle_event(&self, generation: u64, event: PlaybackEvent) {
        let mut st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if generation != st.generation {
            return;
        }
        match event {
            PlaybackEvent::Started => {}
            PlaybackEvent::Finished => {
                st.status = PlayerStatus::Stopped;
                st.position_frame = 0;
                self.controls.set_frame(0);
            }
            PlaybackEvent::Stopped => {
                if st.status == PlayerStatus::Playing {
                    st.position_frame = self.controls.current_frame().min(st.total_frames);
                    st.status = PlayerStatus::Paused;
                }
            }
            PlaybackEvent::Failed(err) => {
                st.status = PlayerStatus::Stopped;
                st.error = Some(err);
            }
        }
    }

    pub fn state(&self) -> PlayerState {
        let st = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        snapshot_state(&st, &self.controls)
    }
}

fn snapshot_state(st: &PlayerInner, controls: &PlayerControls) -> PlayerState {
    let frame = if st.status == PlayerStatus::Playing {
        controls.current_frame().min(st.total_frames)
    } else {
        st.position_frame.min(st.total_frames)
    };
    let rate = u64::from(st.rate.max(1));
    PlayerState {
        recording_id: st.recording_id.clone(),
        status: st.status,
        position_ms: frame.saturating_mul(1000) / rate,
        duration_ms: st.total_frames.saturating_mul(1000) / rate,
        rate: st.rate,
        mute: controls.mute(),
        error: st.error.clone(),
    }
}
