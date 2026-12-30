//! Playback of PCM to the default render device (WASAPI shared, event-driven).
//! Used for TTS replies and the stereo player of recordings (left = me, right = them).

use std::fs::File;
use std::io::{self, BufReader, Read, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::core::{Error, Result, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HANDLE};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, PlaySoundW, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, SND_ALIAS, SND_MEMORY, SND_NODEFAULT, SND_SYNC, SND_SYSTEM, WAVEFORMATEX,
};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, WaitForMultipleObjects, WaitForSingleObject,
    INFINITE,
};

use crate::capture::sys::{ComGuard, Event};
use crate::devices::new_enumerator;

/// The old Echo's listening cue: 80 ms, played when listening starts and when the request is over.
pub const CUE_WAV: &[u8] = include_bytes!("../assets/bloop.wav");

/// Plays [`CUE_WAV`] on a thread of its own, as the old Echo did (`PlaySound`); silent when quiet.
pub fn play_cue() {
    if echo_platform::quiet::quiet() {
        return;
    }
    let _ = std::thread::Builder::new().name("echo-cue".into()).spawn(|| {
        // SAFETY: with SND_MEMORY the pointer is the WAV image itself; it is static.
        let _ = unsafe { PlaySoundW(PCWSTR(CUE_WAV.as_ptr().cast()), None, SND_MEMORY | SND_NODEFAULT | SND_SYNC) };
    });
}

/// Plays the Default Beep of the user's sound scheme on a thread of its own; drops overlapping
/// calls and stays silent when quiet.
pub fn play_volume_sound() {
    static PLAYING: AtomicBool = AtomicBool::new(false);
    if echo_platform::quiet::quiet() || PLAYING.swap(true, Ordering::AcqRel) {
        return;
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            PLAYING.store(false, Ordering::Release);
        }
    }
    let spawned = std::thread::Builder::new().name("echo-volume-sound".into()).spawn(|| {
        let _guard = Guard;
        // SAFETY: `w!(".Default")` is a static null-terminated UTF-16 alias name for PlaySoundW.
        let _ = unsafe {
            PlaySoundW(windows::core::w!(".Default"), None, SND_ALIAS | SND_NODEFAULT | SND_SYNC | SND_SYSTEM)
        };
    });
    if spawned.is_err() {
        PLAYING.store(false, Ordering::Release);
    }
}

/// Frames of interleaved 16-bit PCM, pulled by the render thread.
pub trait PcmSource: Send {
    /// Fills whole frames of `dst`, returns how many; fewer than fit means the end.
    fn fill(&mut self, dst: &mut [i16]) -> usize;
}

/// A buffer in memory (TTS replies, sounds).
pub struct BufferSource {
    samples: Vec<i16>,
    channels: usize,
    pos: usize,
}

impl BufferSource {
    pub fn new(samples: Vec<i16>, channels: u16) -> Self {
        Self { samples, channels: usize::from(channels.max(1)), pos: 0 }
    }
}

impl PcmSource for BufferSource {
    fn fill(&mut self, dst: &mut [i16]) -> usize {
        let frames = (dst.len() / self.channels).min((self.samples.len() - self.pos) / self.channels);
        let n = frames * self.channels;
        dst[..n].copy_from_slice(&self.samples[self.pos..self.pos + n]);
        self.pos += n;
        frames
    }
}

/// A 16-bit PCM WAV read from disk as it plays: a two hour recording is not loaded into memory.
pub struct WavSource {
    reader: BufReader<File>,
    /// Bytes of sample data left.
    left: u64,
    pub rate: u32,
    pub channels: u16,
    bytes: Vec<u8>,
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl WavSource {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut reader = BufReader::new(file);
        let mut head = [0_u8; 12];
        reader.read_exact(&mut head)?;
        if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
            return Err(bad("not a WAV file"));
        }
        let mut format = None;
        loop {
            let mut h = [0_u8; 8];
            reader.read_exact(&mut h)?;
            let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
            if &h[..4] == b"data" {
                let Some((channels, rate)) = format else { return Err(bad("data before fmt")) };
                let left = size.min(len.saturating_sub(reader.stream_position()?));
                return Ok(Self { reader, left, rate, channels, bytes: Vec::new() });
            }
            let mut skip = size + (size & 1);
            if &h[..4] == b"fmt " && size >= 16 {
                let mut f = [0_u8; 16];
                reader.read_exact(&mut f)?;
                skip -= 16;
                let tag = u16::from_le_bytes([f[0], f[1]]);
                let channels = u16::from_le_bytes([f[2], f[3]]);
                let rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
                let bits = u16::from_le_bytes([f[14], f[15]]);
                if tag != 1 || bits != 16 || !(1..=2).contains(&channels) || rate == 0 {
                    return Err(bad("only 16-bit mono or stereo PCM can be played"));
                }
                format = Some((channels, rate));
            }
            reader.seek_relative(i64::try_from(skip).map_err(|_| bad("chunk too large"))?)?;
        }
    }
}

impl PcmSource for WavSource {
    fn fill(&mut self, dst: &mut [i16]) -> usize {
        let block = usize::from(self.channels) * 2;
        let want = (dst.len() / usize::from(self.channels)).min((self.left / block as u64) as usize) * block;
        self.bytes.resize(want, 0);
        if self.reader.read_exact(&mut self.bytes).is_err() {
            // A truncated or unreadable file just ends here.
            self.left = 0;
            return 0;
        }
        self.left -= want as u64;
        for (d, b) in dst.iter_mut().zip(self.bytes.as_chunks::<2>().0) {
            *d = i16::from_le_bytes(*b);
        }
        want / block
    }
}

/// Two mono sources as one stereo stream: left = first, right = second; the shorter is padded.
pub struct StereoPair {
    left: Box<dyn PcmSource>,
    right: Box<dyn PcmSource>,
    a: Vec<i16>,
    b: Vec<i16>,
}

impl StereoPair {
    pub fn new(left: Box<dyn PcmSource>, right: Box<dyn PcmSource>) -> Self {
        Self { left, right, a: Vec::new(), b: Vec::new() }
    }
}

impl PcmSource for StereoPair {
    fn fill(&mut self, dst: &mut [i16]) -> usize {
        let frames = dst.len() / 2;
        self.a.clear();
        self.a.resize(frames, 0);
        self.b.clear();
        self.b.resize(frames, 0);
        let n = self.left.fill(&mut self.a).max(self.right.fill(&mut self.b));
        for (i, out) in dst.as_chunks_mut::<2>().0.iter_mut().take(n).enumerate() {
            out[0] = self.a[i];
            out[1] = self.b[i];
        }
        n
    }
}

/// Something to play.
pub struct PlayRequest {
    source: Box<dyn PcmSource>,
    rate: u32,
    /// 1 or 2; the engine converts to the device layout.
    channels: u16,
}

impl PlayRequest {
    pub fn new(source: Box<dyn PcmSource>, rate: u32, channels: u16) -> Self {
        Self { source, rate, channels }
    }

    /// Interleaved samples in memory.
    pub fn pcm(samples: Vec<i16>, rate: u32, channels: u16) -> Self {
        Self::new(Box::new(BufferSource::new(samples, channels)), rate, channels)
    }

    pub fn wav_file(path: impl AsRef<Path>) -> io::Result<Self> {
        let w = WavSource::open(path)?;
        let (rate, channels) = (w.rate, w.channels);
        Ok(Self::new(Box::new(w), rate, channels))
    }

    /// Recording player: microphone on the left, the PC audio on the right.
    pub fn recording(me: impl AsRef<Path>, them: impl AsRef<Path>) -> io::Result<Self> {
        let (a, b) = (WavSource::open(me)?, WavSource::open(them)?);
        if a.rate != b.rate || a.channels != 1 || b.channels != 1 {
            return Err(bad("recording channels must be mono with equal rates"));
        }
        let rate = a.rate;
        Ok(Self::new(Box::new(StereoPair::new(Box::new(a), Box::new(b))), rate, 2))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    Started,
    /// Played to the end.
    Finished,
    /// Interrupted by `stop` or by a newer request.
    Stopped,
    Failed(String),
}

struct Shared {
    wake: Event,
    pending: Mutex<Option<PlayRequest>>,
    cancel: AtomicBool,
    quit: AtomicBool,
    playing: AtomicBool,
    /// Generation counter: every play/stop bumps it so a stale request is never started.
    gen: AtomicU64,
}

pub struct Player {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// The audio thread is created now but sleeps (no timers) until something is played.
    pub fn new(on_event: impl Fn(PlayerEvent) + Send + 'static) -> Result<Self> {
        let shared = Arc::new(Shared {
            wake: Event::new(false)?,
            pending: Mutex::new(None),
            cancel: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            gen: AtomicU64::new(0),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("echo-playback".into())
            .spawn(move || worker(&s, &on_event))
            .map_err(|_| Error::from(E_FAIL))?;
        Ok(Self { shared, thread: Some(thread) })
    }

    /// Starts playing; whatever plays now is interrupted.
    pub fn play(&self, req: PlayRequest) {
        if let Ok(mut p) = self.shared.pending.lock() {
            *p = Some(req);
        }
        self.shared.gen.fetch_add(1, Ordering::AcqRel);
        self.shared.cancel.store(true, Ordering::Release);
        self.shared.wake.set();
    }

    /// Cuts the sound within one engine buffer (~30 ms). Does not block.
    pub fn stop(&self) {
        if let Ok(mut p) = self.shared.pending.lock() {
            *p = None;
        }
        self.shared.gen.fetch_add(1, Ordering::AcqRel);
        self.shared.cancel.store(true, Ordering::Release);
        self.shared.wake.set();
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Acquire)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::Release);
        self.shared.cancel.store(true, Ordering::Release);
        self.shared.wake.set();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

enum Outcome {
    Finished,
    Cancelled,
}

fn worker(shared: &Shared, on_event: &dyn Fn(PlayerEvent)) {
    let Ok(_com) = ComGuard::init() else { return };
    let mut task = 0_u32;
    // SAFETY: MMCSS registration for this thread, reverted on exit.
    let mmcss = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Audio"), &mut task) }.ok();
    // `quit` is checked before every wait: the render loop may have consumed the wake signal.
    while !shared.quit.load(Ordering::Acquire) {
        // SAFETY: waiting on our own live event.
        unsafe { WaitForSingleObject(shared.wake.handle(), INFINITE) };
        if shared.quit.load(Ordering::Acquire) {
            break;
        }
        // A request may have been replaced while we were starting; loop until none is left.
        loop {
            shared.cancel.store(false, Ordering::Release);
            let req = shared.pending.lock().ok().and_then(|mut p| p.take());
            let Some(req) = req else { break };
            shared.playing.store(true, Ordering::Release);
            on_event(PlayerEvent::Started);
            let r = play_once(shared, req);
            shared.playing.store(false, Ordering::Release);
            match r {
                Ok(Outcome::Finished) => on_event(PlayerEvent::Finished),
                Ok(Outcome::Cancelled) => on_event(PlayerEvent::Stopped),
                Err(e) => on_event(PlayerEvent::Failed(e.to_string())),
            }
            if shared.quit.load(Ordering::Acquire) {
                break;
            }
        }
    }
    if let Some(h) = mmcss {
        // SAFETY: handle from AvSetMmThreadCharacteristicsW on this thread.
        let _ = unsafe { AvRevertMmThreadCharacteristics(h) };
    }
}

struct Stream {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: Event,
    buffer_frames: u32,
}

fn open_stream(req: &PlayRequest) -> Result<Stream> {
    let block = req.channels * 2;
    let fmt = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: req.channels,
        nSamplesPerSec: req.rate,
        nAvgBytesPerSec: req.rate * u32::from(block),
        nBlockAlign: block,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: activation and initialisation of a fresh client on the default render endpoint.
    unsafe {
        let e = new_enumerator()?;
        let dev = e.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            300_000,
            0,
            &fmt,
            None,
        )?;
        let event = Event::new(false)?;
        client.SetEventHandle(event.handle())?;
        let render: IAudioRenderClient = client.GetService()?;
        let buffer_frames = client.GetBufferSize()?;
        Ok(Stream { client, render, event, buffer_frames })
    }
}

/// Writes as much as fits. Returns false once the source ended and the engine played it out.
fn pump(st: &Stream, req: &mut PlayRequest, ended: &mut bool) -> Result<bool> {
    let channels = usize::from(req.channels);
    // SAFETY: GetBuffer/ReleaseBuffer pair; the slice covers exactly the frames requested.
    unsafe {
        let padding = st.client.GetCurrentPadding()?;
        let free = st.buffer_frames.saturating_sub(padding);
        if free > 0 && !*ended {
            let ptr = st.render.GetBuffer(free)?;
            let dst = std::slice::from_raw_parts_mut(ptr as *mut i16, free as usize * channels);
            let frames = req.source.fill(dst).min(free as usize);
            st.render.ReleaseBuffer(frames as u32, 0)?;
            *ended = frames < free as usize;
            return Ok(true);
        }
        Ok(!*ended || padding > 0)
    }
}

fn play_once(shared: &Shared, mut req: PlayRequest) -> Result<Outcome> {
    if req.rate == 0 || !(1..=2).contains(&req.channels) {
        return Err(Error::from(E_FAIL));
    }
    let mut ended = false;
    let mut retries = 0;
    'reopen: loop {
        let st = open_stream(&req)?;
        pump(&st, &mut req, &mut ended)?;
        // SAFETY: the client is initialised and prefilled.
        unsafe { st.client.Start()? };
        let handles: [HANDLE; 2] = [shared.wake.handle(), st.event.handle()];
        loop {
            // SAFETY: both handles are live; the timeout guards against a missed event at the tail.
            unsafe { WaitForMultipleObjects(&handles, false, 200) };
            if shared.cancel.load(Ordering::Acquire) || shared.quit.load(Ordering::Acquire) {
                // SAFETY: stop and drop the queued audio at once.
                unsafe {
                    let _ = st.client.Stop();
                    let _ = st.client.Reset();
                }
                return Ok(Outcome::Cancelled);
            }
            match pump(&st, &mut req, &mut ended) {
                Ok(true) => {}
                Ok(false) => {
                    // SAFETY: engine drained; stop the client.
                    let _ = unsafe { st.client.Stop() };
                    return Ok(Outcome::Finished);
                }
                Err(e) if e.code() == AUDCLNT_E_DEVICE_INVALIDATED && retries < 3 => {
                    // Default device changed mid-sentence: continue on the new one.
                    retries += 1;
                    continue 'reopen;
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buf(v: &[i16], channels: u16) -> Box<dyn PcmSource> {
        Box::new(BufferSource::new(v.to_vec(), channels))
    }

    #[test]
    fn buffer_hands_out_whole_frames_until_the_end() {
        let mut c = BufferSource::new(vec![1, 2, 3, 4, 5, 6, 7], 2);
        let mut out = [9_i16; 4];
        assert_eq!(c.fill(&mut out), 2);
        assert_eq!(out, [1, 2, 3, 4]);
        assert_eq!(c.fill(&mut out), 1);
        assert_eq!(&out[..2], &[5, 6]);
        assert_eq!(c.fill(&mut out), 0, "a trailing half frame is dropped");
    }

    #[test]
    fn stereo_pair_pads_the_shorter() {
        let mut p = StereoPair::new(buf(&[1, 2, 3], 1), buf(&[10], 1));
        let mut out = [9_i16; 4];
        assert_eq!(p.fill(&mut out), 2);
        assert_eq!(out, [1, 10, 2, 0]);
        assert_eq!(p.fill(&mut out), 1);
        assert_eq!(&out[..2], &[3, 0]);
        assert_eq!(p.fill(&mut out), 0);
    }

    #[test]
    fn wav_files_are_streamed() {
        use crate::wav::WavWriter;
        let dir = std::env::temp_dir().join(format!("echo-play-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
        for (p, data) in [(&a, vec![1_i16; 1000]), (&b, vec![2_i16; 600])] {
            let mut w = WavWriter::create(p, 16_000, 1).unwrap();
            w.write(&data).unwrap();
            w.close().unwrap();
        }
        let mut src = WavSource::open(&a).unwrap();
        assert_eq!((src.rate, src.channels), (16_000, 1));
        let mut out = [0_i16; 300];
        let mut total = 0;
        loop {
            let n = src.fill(&mut out);
            assert!(out[..n].iter().all(|&v| v == 1));
            total += n;
            if n < out.len() {
                break;
            }
        }
        assert_eq!(total, 1000);

        let mut req = PlayRequest::recording(&a, &b).unwrap();
        assert_eq!((req.rate, req.channels), (16_000, 2));
        let mut all = vec![9_i16; 2400];
        assert_eq!(req.source.fill(&mut all), 1000);
        assert_eq!(&all[..2], &[1, 2]);
        assert_eq!(&all[1998..2000], &[1, 0]);
        assert!(WavSource::open(dir.join("missing.wav")).is_err());
        std::fs::write(dir.join("junk.wav"), b"not a wav at all").unwrap();
        assert!(WavSource::open(dir.join("junk.wav")).is_err());
        drop(req);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
