use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_core::i18n::{tr, tr_args};

use super::activity::{ActivityGuard, RecordingActivity};
use super::gain::QuietMeter;
use super::readretry::write_json_atomic;
use super::segmenter::{Segmenter, SpeechChunk, SAMPLE_RATE};
use super::source::CaptureSource;
use super::time::Timestamp;
use super::types::{
    is_valid_id, LiveState, Meta, RecorderConfig, RecorderError, RecorderEvent, Segment, Status, ONE_GIB,
};
use crate::wav::WavWriter;

const LIVE_QUEUE_CAP: usize = 32;

pub(crate) struct SourceRun {
    pub(crate) source: Arc<dyn CaptureSource>,
    pub(crate) writer: WavWriter,
    pub(crate) samples: u64,
    pub(crate) segmenter: Segmenter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveItem {
    pub track: String,
    pub chunk: SpeechChunk,
    pub queued: Timestamp,
}

pub(crate) struct ActiveRun {
    pub(crate) quiet: QuietMeter,
    pub(crate) meta: Meta,
    pub(crate) tracks: HashMap<String, SourceRun>,
    pub(crate) last: Vec<Segment>,
    pub(crate) live_queue: VecDeque<LiveItem>,
    pub(crate) live_stopped: bool,
    pub(crate) stopping: bool,
    pub(crate) cfg: RecorderConfig,
    pub(crate) stop_signal: Arc<(Mutex<bool>, Condvar)>,
    pub(crate) capture_threads: Vec<JoinHandle<()>>,
    pub(crate) monitor_thread: Option<JoinHandle<()>>,
    /// Held for as long as the recording lives (TTS stays silent).
    pub(crate) _activity: Option<ActivityGuard>,
}

pub(crate) struct ServiceState {
    pub(crate) closed: bool,
    pub(crate) cfg: RecorderConfig,
    pub(crate) active: Option<ActiveRun>,
    pub(crate) jobs: HashSet<String>,
    pub(crate) finals: HashMap<String, Meta>,
}

pub(crate) struct ServiceInner {
    pub(crate) state: Mutex<ServiceState>,
    pub(crate) op_mu: Mutex<()>,
    pub(crate) persist_mu: Mutex<()>,
    pub(crate) activity: RecordingActivity,
}

impl ServiceInner {
    pub(crate) fn new(cfg: RecorderConfig) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(ServiceState {
                closed: false,
                cfg,
                active: None,
                jobs: HashSet::new(),
                finals: HashMap::new(),
            }),
            op_mu: Mutex::new(()),
            persist_mu: Mutex::new(()),
            activity: RecordingActivity::default(),
        })
    }

    pub(crate) fn lock_state(&self) -> MutexGuard<'_, ServiceState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) fn record_dir(base_dir: &Path, id: &str) -> Result<PathBuf, RecorderError> {
    if !is_valid_id(id) {
        return Err(RecorderError::Message(tr("Invalid recording ID").into()));
    }
    Ok(base_dir.join(id))
}

pub(crate) fn is_safe_track_file(file: &str) -> bool {
    !file.is_empty()
        && !file.contains('/')
        && !file.contains('\\')
        && Path::new(file).file_name().and_then(|s| s.to_str()) == Some(file)
}

pub(crate) fn save_meta(inner: &ServiceInner, base_dir: &Path, meta: &Meta) -> Result<(), RecorderError> {
    let d = record_dir(base_dir, &meta.id)?;
    let _persist = inner.persist_mu.lock().unwrap_or_else(|e| e.into_inner());
    write_json_atomic(&d.join("meta.json"), meta)?;
    Ok(())
}

pub(crate) fn write_zeros(
    writer: &mut WavWriter,
    mut count: u64,
    mut segmenter: Option<&mut Segmenter>,
) -> io::Result<()> {
    let zeros = [0_i16; 1600];
    while count > 0 {
        let n = count.min(zeros.len() as u64) as usize;
        writer.write(&zeros[..n])?;
        if let Some(seg) = segmenter.as_deref_mut() {
            let _ = seg.push(&zeros[..n]);
        }
        count -= n as u64;
    }
    Ok(())
}

pub(crate) fn drop_live(run: &mut ActiveRun) {
    run.live_stopped = true;
    run.meta.live_lagging = true;
    run.live_queue.clear();
}

pub(crate) fn push_live_item(run: &mut ActiveRun, item: LiveItem) {
    if run.live_stopped {
        return;
    }
    if run.live_queue.len() >= LIVE_QUEUE_CAP {
        drop_live(run);
    } else {
        run.live_queue.push_back(item);
    }
}

pub(crate) fn snapshot_live_state(active: Option<&ActiveRun>) -> LiveState {
    let Some(r) = active else {
        return LiveState::default();
    };
    let mut v = LiveState {
        id: r.meta.id.clone(),
        status: r.meta.status,
        elapsed_ms: r.meta.duration_ms,
        live_lagging: r.meta.live_lagging,
        last_lines: r.last.clone(),
        notes: r.meta.notes.clone(),
        ..Default::default()
    };
    if let Some(t) = r.tracks.get("mic") {
        let lvl = t.source.level();
        v.mic_level = lvl.rms;
        v.mic_peak = lvl.peak;
        v.mic_quiet = r.meta.mic_quiet;
        if t.source.reconnected() {
            let dropped = t.source.dropped_ms();
            let sec = format!("{:.1}", dropped as f64 / 1000.0);
            let note = tr_args("Microphone reconnected (Bluetooth): {sec}s gap", &[("sec", &sec)]);
            if !v.notes.contains(&note) {
                v.notes.push(note);
            }
        }
    }
    if let Some(t) = r.tracks.get("system") {
        let lvl = t.source.level();
        v.system_level = lvl.rms;
        v.system_peak = lvl.peak;
    }
    v
}

fn emit_event(emit: Option<&super::types::EmitFn>, ev: RecorderEvent) {
    if let Some(cb) = emit {
        cb(ev);
    }
}

pub(crate) fn capture_loop(inner: &Arc<ServiceInner>, track_id: &str, rx: mpsc::Receiver<Vec<i16>>, live: bool) {
    while let Ok(pcm) = rx.recv() {
        let mut st = inner.lock_state();
        let Some(run) = st.active.as_mut() else {
            break;
        };
        if run.stopping {
            break;
        }
        if run.meta.status != Status::Recording {
            continue;
        }
        let now = run.cfg.now_timestamp();
        if track_id == "mic" {
            let quiet = run.quiet.push(&pcm, now.into());
            run.meta.mic_quiet = quiet;
        }
        let mut live_chunks = Vec::new();
        let write_res = if let Some(trk) = run.tracks.get_mut(track_id) {
            let res = trk.writer.write(&pcm);
            if res.is_ok() {
                trk.samples += pcm.len() as u64;
                let ms = (trk.samples * 1000 / u64::from(SAMPLE_RATE)) as i64;
                if ms > run.meta.duration_ms {
                    run.meta.duration_ms = ms;
                }
            }
            if live && !run.live_stopped {
                live_chunks = trk.segmenter.push(&pcm);
            }
            res
        } else {
            Ok(())
        };
        for chunk in live_chunks {
            push_live_item(run, LiveItem { track: track_id.to_string(), chunk, queued: now });
        }
        if let Err(err) = write_res {
            run.meta.error = err.to_string();
            drop(st);
            spawn_stop(Arc::clone(inner));
            return;
        }
    }

    if track_id == "mic" {
        let unexpected = {
            let mut st = inner.lock_state();
            if let Some(run) = st.active.as_mut() {
                if !run.stopping {
                    let msg = run
                        .tracks
                        .get("mic")
                        .and_then(|t| t.source.error())
                        .unwrap_or_else(|| tr("Microphone stopped recording").into());
                    run.meta.error = msg;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if unexpected {
            spawn_stop(Arc::clone(inner));
        }
    }
}

fn spawn_stop(inner: Arc<ServiceInner>) {
    let _ = std::thread::Builder::new().name("echo-rec-autostop".into()).spawn(move || {
        let _ = stop_impl(&inner);
    });
}

pub(crate) fn monitor_loop(inner: &Arc<ServiceInner>, stop_signal: &Arc<(Mutex<bool>, Condvar)>) {
    let mut ticks = 0_u64;
    loop {
        {
            let guard = stop_signal.0.lock().unwrap_or_else(|e| e.into_inner());
            if *guard {
                return;
            }
            let (guard, _) =
                stop_signal.1.wait_timeout(guard, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner());
            if *guard {
                return;
            }
        }

        let (limit, snapshot, emit, cfg_snapshot, save_meta_copy) = {
            let mut st = inner.lock_state();
            let base_dir = st.cfg.dir.clone();
            let Some(run) = st.active.as_mut() else {
                return;
            };
            if run.stopping {
                return;
            }
            let limit = run.meta.duration_ms >= i64::from(run.cfg.max_minutes) * 60_000;
            ticks += 1;
            let mut track_errors = Vec::new();
            for (id, trk) in &run.tracks {
                track_errors.push((id.clone(), trk.source.error()));
            }
            for (id, err) in track_errors {
                if let Some(t) = run.meta.tracks.iter_mut().find(|t| t.id == id) {
                    t.available = err.is_none();
                }
                if let Some(msg) = err {
                    run.meta.error = msg;
                }
            }
            let save_meta_copy = if ticks.is_multiple_of(5) { Some((base_dir, run.meta.clone())) } else { None };
            let snapshot = snapshot_live_state(Some(run));
            let emit = run.cfg.emit.clone();
            let cfg_snapshot = run.cfg.clone();
            (limit, snapshot, emit, cfg_snapshot, save_meta_copy)
        };

        if let Some((base_dir, meta)) = save_meta_copy {
            let _ = save_meta(inner, &base_dir, &meta);
        }

        emit_event(emit.as_ref(), RecorderEvent::State(Box::new(snapshot)));

        let mut reason: Option<&str> = None;
        if limit {
            reason = Some(tr("duration limit reached"));
        } else if ticks.is_multiple_of(5) {
            if let Some(free_fn) = &cfg_snapshot.free_bytes {
                if let Ok(n) = free_fn(&cfg_snapshot.dir) {
                    if n < ONE_GIB {
                        reason = Some(tr("less than 1 GB free on disk"));
                    }
                }
            }
        }

        if let Some(r_text) = reason {
            let _ = stop_impl(inner);
            if let Some(notify) = &cfg_snapshot.notify {
                notify(&tr_args("Recording stopped: {reason}", &[("reason", r_text)]));
            }
            return;
        }
    }
}

pub(crate) fn stop_impl(inner: &Arc<ServiceInner>) -> Result<Meta, RecorderError> {
    let (sources, capture_threads, monitor_thread, stop_signal) = {
        let mut st = inner.lock_state();
        let Some(run) = st.active.as_mut() else {
            return Err(RecorderError::Message(tr("No recording in progress").into()));
        };
        if run.stopping {
            return Err(RecorderError::Message(tr("Recording is already stopping").into()));
        }
        run.stopping = true;
        let sources: Vec<Arc<dyn CaptureSource>> = run.tracks.values().map(|t| Arc::clone(&t.source)).collect();
        let capture_threads = std::mem::take(&mut run.capture_threads);
        let monitor_thread = run.monitor_thread.take();
        let stop_signal = Arc::clone(&run.stop_signal);
        (sources, capture_threads, monitor_thread, stop_signal)
    };

    if let Ok(mut guard) = stop_signal.0.lock() {
        *guard = true;
        stop_signal.1.notify_all();
    }
    for s in &sources {
        s.stop();
    }
    for h in capture_threads {
        let _ = h.join();
    }
    if let Some(h) = monitor_thread {
        if h.thread().id() != std::thread::current().id() {
            let _ = h.join();
        }
    }

    let (meta, base_dir, emit, close_err) = {
        let mut st = inner.lock_state();
        let base_dir = st.cfg.dir.clone();
        let Some(mut run) = st.active.take() else {
            return Err(RecorderError::Message(tr("Recording is already stopped").into()));
        };

        let longest = run.tracks.values().map(|t| t.samples).max().unwrap_or(0);
        let mut close_err: Option<io::Error> = None;

        for (id, trk) in &mut run.tracks {
            if trk.samples < longest {
                if let Err(err) = write_zeros(&mut trk.writer, longest - trk.samples, None) {
                    close_err.get_or_insert(err);
                } else {
                    trk.samples = longest;
                }
            }
            if let Err(err) = trk.writer.close() {
                close_err.get_or_insert(err);
            }
            let dropped = trk.source.dropped_ms();
            run.meta.dropped_ms += dropped as i64;
            if id == "mic" && trk.source.reconnected() {
                let sec = format!("{:.1}", dropped as f64 / 1000.0);
                let note = tr_args("Microphone reconnected (Bluetooth): {sec}s gap", &[("sec", &sec)]);
                if !run.meta.notes.contains(&note) {
                    run.meta.notes.push(note);
                }
            }
            if let Some(err) = trk.source.error() {
                run.meta.error = err;
                if let Some(t) = run.meta.tracks.iter_mut().find(|t| t.id == *id) {
                    t.available = false;
                }
            }
        }

        run.meta.duration_ms = (longest * 1000 / u64::from(SAMPLE_RATE)) as i64;
        run.meta.progress = 0.0;
        if let Some(err) = &close_err {
            run.meta.status = Status::Failed;
            run.meta.error = err.to_string();
        } else {
            run.meta.status = Status::Done;
        }
        let emit = run.cfg.emit.clone();
        (run.meta, base_dir, emit, close_err)
    };

    let save_res = save_meta(inner, &base_dir, &meta);
    emit_event(
        emit.as_ref(),
        RecorderEvent::State(Box::new(LiveState {
            id: meta.id.clone(),
            status: meta.status,
            elapsed_ms: meta.duration_ms,
            ..Default::default()
        })),
    );
    emit_event(emit.as_ref(), RecorderEvent::Done(Box::new(meta.clone())));
    save_res?;
    if let Some(err) = close_err {
        return Err(RecorderError::Io(err));
    }
    Ok(meta)
}

pub(crate) fn read_live(path: &Path) -> Vec<Segment> {
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let reader = BufReader::new(file);
    let mut out = Vec::new();
    for line in reader.lines().map_while(Result::ok) {
        if let Ok(seg) = serde_json::from_str::<Segment>(&line) {
            out.push(seg);
        }
    }
    out
}
