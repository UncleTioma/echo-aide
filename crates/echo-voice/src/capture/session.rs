//! Threads around the capture core: one audio thread per source, one writer thread per recording.

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use windows::core::{Error, Result};
use windows::Win32::Foundation::{E_FAIL, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, WaitForMultipleObjects,
};

use super::core::{CaptureCore, CaptureEvent, CoreOptions, SharedState, TICKS_PER_SAMPLE};
use super::level::Level;
use super::recorder::{Channel, DualWriter, RecorderState, Summary};
use super::sys::{qpc_now, ComGuard, Event};
use super::wasapi::{resolve_devices, resolve_ids, CaptureKind, WasapiEndpoint};
use crate::devices::{device_id, new_enumerator, Registration};
use crate::wav::WavWriter;

#[derive(Debug, Clone)]
pub struct CaptureConfig {
    pub kind: CaptureKind,
    /// Endpoint id to use; `None` or a vanished id falls back to the Windows default.
    pub device: Option<String>,
    /// QPC time (100 ns) of timeline sample 0. Share it between sources that must stay in sync.
    pub origin: u64,
}

/// One running capture source. Chunks and status go to the callback on the audio thread: keep it
/// short (send into a channel).
pub struct CaptureHandle {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
    shared: Arc<SharedState>,
}

impl CaptureHandle {
    pub fn start(cfg: CaptureConfig, mut sink: impl FnMut(CaptureEvent) + Send + 'static) -> Result<Self> {
        let stop = Arc::new(Event::new(true)?);
        let shared = Arc::new(SharedState::default());
        let (st, sh) = (stop.clone(), shared.clone());
        let thread = std::thread::Builder::new()
            .name(format!("echo-capture-{:?}", cfg.kind).to_lowercase())
            .spawn(move || {
                if let Err(e) = run(cfg, st, sh.clone(), &mut sink) {
                    sink(CaptureEvent::Failed(e.to_string()));
                    if let Ok(mut g) = sh.error.lock() {
                        *g = Some(e.to_string());
                    }
                }
            })
            .map_err(|_| Error::from(E_FAIL))?;
        Ok(Self { stop, thread: Some(thread), shared })
    }

    pub fn level(&self) -> Level {
        self.shared.level.get()
    }

    pub fn shared(&self) -> &Arc<SharedState> {
        &self.shared
    }

    pub fn device_name(&self) -> String {
        self.shared.name()
    }

    pub fn error(&self) -> Option<String> {
        self.shared.error()
    }

    /// Stops the audio thread and waits for it (a few milliseconds).
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.set();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(
    cfg: CaptureConfig,
    stop: Arc<Event>,
    shared: Arc<SharedState>,
    sink: &mut impl FnMut(CaptureEvent),
) -> Result<()> {
    let _com = ComGuard::init()?;
    let enumerator = new_enumerator()?;
    let wake = Arc::new(Event::new(false)?);
    let dirty = Arc::new(AtomicBool::new(false));
    let (w2, d2) = (wake.clone(), dirty.clone());
    // Device added/removed/default changed: re-check which endpoints we should be on.
    let _reg = Registration::new(
        &enumerator,
        Arc::new(move |_| {
            d2.store(true, Ordering::Release);
            w2.set();
        }),
    )?;
    let mut task = 0_u32;
    // SAFETY: MMCSS registration for this thread, reverted at the end.
    let mmcss = unsafe { AvSetMmThreadCharacteristicsW(windows::core::w!("Audio"), &mut task) }.ok();

    let opts = match cfg.kind {
        CaptureKind::Microphone => CoreOptions::microphone(),
        CaptureKind::Loopback => CoreOptions::loopback(),
    };
    let mut core: CaptureCore<WasapiEndpoint> = CaptureCore::new(cfg.origin, opts, shared);
    // What the last open asked for. Compared (not the opened ids) so that one endpoint that
    // refuses to open does not make us reopen the other every two seconds.
    let wanted = RefCell::new(Vec::<String>::new());
    let mut open = || -> std::result::Result<Vec<WasapiEndpoint>, String> {
        let devices = resolve_devices(&enumerator, cfg.kind, cfg.device.as_deref())?;
        *wanted.borrow_mut() = devices.iter().filter_map(|d| device_id(d).ok()).collect();
        let mut out = Vec::new();
        let mut err = None;
        for d in &devices {
            match WasapiEndpoint::open(d, cfg.kind) {
                Ok(ep) => out.push(ep),
                Err(e) => err = Some(e),
            }
        }
        if out.is_empty() {
            Err(err.unwrap_or_else(|| "no endpoint".to_string()))
        } else {
            Ok(out)
        }
    };

    let mut next_check = qpc_now() + 20_000_000;
    loop {
        let now = qpc_now();
        core.step(now, &mut open, sink);
        // Notifications are the fast path; a 2 s poll catches whatever they miss.
        if dirty.swap(false, Ordering::AcqRel) || now >= next_check {
            next_check = now + 20_000_000;
            if core.is_open() {
                let want = resolve_ids(&enumerator, cfg.kind, cfg.device.as_deref());
                if !want.is_empty() && !super::core::device_sets_equal(&want, &wanted.borrow()) {
                    core.reopen_now(now);
                    continue;
                }
            }
        }
        let mut handles: Vec<HANDLE> = vec![stop.handle(), wake.handle()];
        handles.extend(core.endpoints().map(WasapiEndpoint::wait_handle));
        let wait_ms = (core.next_deadline().saturating_sub(qpc_now()) / 10_000).clamp(1, 50) as u32;
        // SAFETY: all handles are live events owned by this thread or Arcs held above.
        let r = unsafe { WaitForMultipleObjects(&handles, false, wait_ms) };
        if r == WAIT_OBJECT_0 {
            break;
        }
    }
    core.flush(qpc_now(), sink);
    if let Some(h) = mmcss {
        // SAFETY: handle returned by AvSetMmThreadCharacteristicsW on this thread.
        let _ = unsafe { AvRevertMmThreadCharacteristics(h) };
    }
    Ok(())
}

// ---- recorder -------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RecorderOptions {
    pub me_path: PathBuf,
    /// `None` records the microphone only.
    pub them_path: Option<PathBuf>,
    pub mic_device: Option<String>,
}

enum Msg {
    Chunk(Channel, u64, Vec<i16>),
    Pause(u64),
    Resume(u64),
    Stop,
}

/// Source status changes (never chunks) for the UI.
pub type StatusCallback = Arc<dyn Fn(Channel, &CaptureEvent) + Send + Sync>;

pub struct Recorder {
    origin: u64,
    mic: Option<CaptureHandle>,
    loopback: Option<CaptureHandle>,
    tx: Sender<Msg>,
    writer: Option<JoinHandle<io::Result<Summary>>>,
    state: Arc<AtomicU8>,
    write_error: Arc<Mutex<Option<io::ErrorKind>>>,
}

fn encode(s: RecorderState) -> u8 {
    s as u8
}

impl Recorder {
    pub fn start(opts: RecorderOptions, status: Option<StatusCallback>) -> io::Result<Self> {
        let me = WavWriter::create(&opts.me_path, 16_000, 1)?;
        let them = opts.them_path.as_ref().map(|p| WavWriter::create(p, 16_000, 1)).transpose()?;
        let has_them = them.is_some();
        let (tx, rx) = channel::<Msg>();
        let state = Arc::new(AtomicU8::new(encode(RecorderState::Recording)));
        let write_error = Arc::new(Mutex::new(None));
        let (st, we) = (state.clone(), write_error.clone());
        let writer = std::thread::Builder::new().name("echo-recorder-writer".into()).spawn(move || {
            let mut w = DualWriter::new(me, them);
            while let Ok(msg) = rx.recv() {
                match msg {
                    Msg::Chunk(ch, start, pcm) => w.push(ch, start, &pcm),
                    Msg::Pause(p) => {
                        let _ = w.pause(p);
                    }
                    Msg::Resume(p) => {
                        let _ = w.resume(p);
                    }
                    Msg::Stop => break,
                }
                if let (Some(k), Ok(mut g)) = (w.error(), we.lock()) {
                    *g = Some(k);
                }
            }
            let r = w.finish();
            st.store(encode(RecorderState::Stopped), Ordering::Release);
            r
        })?;

        let origin = qpc_now();
        let make_sink = |ch: Channel| {
            let tx = tx.clone();
            let status = status.clone();
            move |ev: CaptureEvent| match ev {
                CaptureEvent::Chunk { start, pcm } => {
                    let _ = tx.send(Msg::Chunk(ch, start, pcm));
                }
                other => {
                    if let Some(cb) = &status {
                        cb(ch, &other);
                    }
                }
            }
        };
        let to_io = |e: Error| io::Error::other(e.to_string());
        let mic = CaptureHandle::start(
            CaptureConfig { kind: CaptureKind::Microphone, device: opts.mic_device.clone(), origin },
            make_sink(Channel::Me),
        )
        .map_err(to_io)?;
        let loopback = if has_them {
            Some(
                CaptureHandle::start(
                    CaptureConfig { kind: CaptureKind::Loopback, device: None, origin },
                    make_sink(Channel::Them),
                )
                .map_err(to_io)?,
            )
        } else {
            None
        };
        Ok(Self { origin, mic: Some(mic), loopback, tx, writer: Some(writer), state, write_error })
    }

    fn position(&self) -> u64 {
        qpc_now().saturating_sub(self.origin) / TICKS_PER_SAMPLE
    }

    pub fn state(&self) -> RecorderState {
        match self.state.load(Ordering::Acquire) {
            x if x == encode(RecorderState::Recording) => RecorderState::Recording,
            x if x == encode(RecorderState::Paused) => RecorderState::Paused,
            _ => RecorderState::Stopped,
        }
    }

    /// Both sources keep running while paused; their audio is simply not written.
    pub fn pause(&self) -> bool {
        if self.state() != RecorderState::Recording {
            return false;
        }
        self.state.store(encode(RecorderState::Paused), Ordering::Release);
        self.tx.send(Msg::Pause(self.position())).is_ok()
    }

    pub fn resume(&self) -> bool {
        if self.state() != RecorderState::Paused {
            return false;
        }
        self.state.store(encode(RecorderState::Recording), Ordering::Release);
        self.tx.send(Msg::Resume(self.position())).is_ok()
    }

    pub fn level(&self, ch: Channel) -> Level {
        match ch {
            Channel::Me => self.mic.as_ref().map(CaptureHandle::level),
            Channel::Them => self.loopback.as_ref().map(CaptureHandle::level),
        }
        .unwrap_or_default()
    }

    pub fn device_name(&self, ch: Channel) -> String {
        match ch {
            Channel::Me => self.mic.as_ref().map(CaptureHandle::device_name),
            Channel::Them => self.loopback.as_ref().map(CaptureHandle::device_name),
        }
        .unwrap_or_default()
    }

    /// Seconds recorded so far on the timeline (including pauses).
    pub fn elapsed_samples(&self) -> u64 {
        self.position()
    }

    pub fn write_error(&self) -> Option<io::ErrorKind> {
        self.write_error.lock().ok().and_then(|g| *g)
    }

    pub fn stop(mut self) -> io::Result<Summary> {
        self.finish()
    }

    fn finish(&mut self) -> io::Result<Summary> {
        // Capture threads first: after they are joined no chunk can arrive after Stop.
        if let Some(m) = self.mic.take() {
            m.stop();
        }
        if let Some(l) = self.loopback.take() {
            l.stop();
        }
        let _ = self.tx.send(Msg::Stop);
        match self.writer.take() {
            Some(w) => w.join().unwrap_or_else(|_| Err(io::Error::other("writer thread panicked"))),
            None => Err(io::Error::other("recorder already stopped")),
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.writer.is_some() {
            let _ = self.finish();
        }
    }
}
