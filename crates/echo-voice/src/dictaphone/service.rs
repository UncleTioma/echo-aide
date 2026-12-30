use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_core::i18n::{tr, tr_args};

use crate::capture::level::Level;
use crate::recorder::{
    CaptureSource, EmitFn, LiveItem, LiveState, Meta, NotifyFn, NowFn, RecorderConfig, RecorderError, RecorderEvent,
    RecorderService, RecordingActivity, Segment, Segmenter, SourceFactory, StartOptions, Status, Timestamp, Track,
};
use crate::stt::{BatchTranscriber, CancelToken, SttError};

use super::library::{
    import_recordings, list_recent_recordings, summarize_recording, ImportReport, RecentRecording, RecordingEntry,
};
use super::transcribe::{recognize_items, transcribe_recording, TranscribeCallbacks, TranscribeError};

pub(crate) const LIVE_QUEUE_CAP: usize = 32;
const LIVE_LAG_LIMIT_MS: i64 = 60_000;
const LIVE_GATHER_WINDOW: Duration = Duration::from_secs(1);
const LIVE_BATCH_MAX: usize = 8;

#[derive(Clone, Default)]
pub struct DictaphoneConfig {
    pub recorder: RecorderConfig,
    pub transcriber: Option<Arc<dyn BatchTranscriber>>,
}

impl DictaphoneConfig {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { recorder: RecorderConfig::new(dir), transcriber: None }
    }

    #[cfg(windows)]
    pub fn with_wasapi(dir: impl Into<PathBuf>, mic_device: Option<String>) -> Self {
        Self { recorder: RecorderConfig::with_wasapi(dir, mic_device), transcriber: None }
    }
}

#[derive(Default)]
pub(crate) struct LiveQueueState {
    pub(crate) queue: VecDeque<LiveItem>,
    pub(crate) stopped: bool,
    pub(crate) lagging: bool,
    pub(crate) active_id: Option<String>,
    pub(crate) last: Vec<Segment>,
}

pub(crate) struct LiveHub {
    pub(crate) queue_state: Mutex<LiveQueueState>,
    cv: Condvar,
    paused: AtomicBool,
    live_enabled: AtomicBool,
    snapshot: Mutex<(bool, Vec<Segment>)>,
    worker: Mutex<Option<JoinHandle<()>>>,
    cancel: Mutex<CancelToken>,
}

impl Default for LiveHub {
    fn default() -> Self {
        Self {
            queue_state: Mutex::new(LiveQueueState::default()),
            cv: Condvar::new(),
            paused: AtomicBool::new(false),
            live_enabled: AtomicBool::new(false),
            snapshot: Mutex::new((false, Vec::new())),
            worker: Mutex::new(None),
            cancel: Mutex::new(CancelToken::new()),
        }
    }
}

impl LiveHub {
    /// Must run before the sources start: the tap threads may push speech at once.
    fn reset_for_run(&self, live_enabled: bool, live_unavailable: bool) -> CancelToken {
        let cancel = CancelToken::new();
        *self.cancel.lock().unwrap_or_else(|e| e.into_inner()) = cancel.clone();
        self.paused.store(false, Ordering::Release);
        self.live_enabled.store(live_enabled && !live_unavailable, Ordering::Release);
        {
            let mut st = self.queue_state.lock().unwrap_or_else(|e| e.into_inner());
            st.queue.clear();
            st.stopped = !live_enabled || live_unavailable;
            st.lagging = live_unavailable;
            st.active_id = None;
            st.last.clear();
        }
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = (live_unavailable, Vec::new());
        cancel
    }

    pub(crate) fn snapshot(&self) -> (bool, Vec<Segment>) {
        self.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn push_item(&self, item: LiveItem) -> bool {
        let mut st = self.queue_state.lock().unwrap_or_else(|e| e.into_inner());
        if st.stopped {
            return false;
        }
        if st.queue.len() >= LIVE_QUEUE_CAP {
            st.stopped = true;
            st.lagging = true;
            st.queue.clear();
            let last = st.last.clone();
            drop(st);
            *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = (true, last);
            self.cv.notify_all();
            return true;
        }
        st.queue.push_back(item);
        self.cv.notify_one();
        false
    }

    fn signal_stop(&self) {
        self.cancel.lock().unwrap_or_else(|e| e.into_inner()).cancel();
        {
            let mut st = self.queue_state.lock().unwrap_or_else(|e| e.into_inner());
            st.stopped = true;
            st.queue.clear();
        }
        self.cv.notify_all();
    }

    fn join_worker(&self) {
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

struct TapSource {
    track_id: String,
    inner: Arc<dyn CaptureSource>,
    hub: Arc<LiveHub>,
    now_fn: Option<NowFn>,
    service: Arc<RecorderService>,
    emit: Option<EmitFn>,
    relay: Mutex<Option<JoinHandle<()>>>,
}

impl CaptureSource for TapSource {
    fn start(&self, origin: u64) -> Result<mpsc::Receiver<Vec<i16>>, String> {
        let rx_in = self.inner.start(origin)?;
        if !self.hub.live_enabled.load(Ordering::Acquire) {
            return Ok(rx_in);
        }
        let (tx, rx_out) = mpsc::channel();
        let track_id = self.track_id.clone();
        let hub = Arc::clone(&self.hub);
        let now_fn = self.now_fn.clone();
        let service = Arc::clone(&self.service);
        let emit = self.emit.clone();

        let handle = std::thread::Builder::new()
            .name(format!("echo-tap-{track_id}"))
            .spawn(move || {
                let mut segmenter = Segmenter::new(false);
                while let Ok(pcm) = rx_in.recv() {
                    if !hub.paused.load(Ordering::Acquire) {
                        let chunks = segmenter.push(&pcm);
                        if !chunks.is_empty() {
                            let now = Timestamp::from_system_time(
                                now_fn.as_ref().map_or_else(std::time::SystemTime::now, |f| f()),
                            );
                            for chunk in chunks {
                                let overflowed =
                                    hub.push_item(LiveItem { track: track_id.clone(), chunk, queued: now });
                                if overflowed {
                                    mark_live_lagging(&service, &hub, emit.as_ref());
                                }
                            }
                        }
                    }
                    if tx.send(pcm).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        *self.relay.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        Ok(rx_out)
    }

    fn stop(&self) {
        self.inner.stop();
        if let Some(h) = self.relay.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = h.join();
        }
    }

    fn level(&self) -> Level {
        self.inner.level()
    }

    fn device_name(&self) -> String {
        self.inner.device_name()
    }

    fn error(&self) -> Option<String> {
        self.inner.error()
    }

    fn dropped_ms(&self) -> u64 {
        self.inner.dropped_ms()
    }

    fn reconnected(&self) -> bool {
        self.inner.reconnected()
    }

    fn fallback_note(&self) -> Option<String> {
        self.inner.fallback_note()
    }
}

fn mark_live_lagging(service: &RecorderService, hub: &LiveHub, emit: Option<&EmitFn>) {
    let active_id = hub.queue_state.lock().unwrap_or_else(|e| e.into_inner()).active_id.clone();
    if let Some(id) = active_id {
        let _ = service.mutate(&id, |m| {
            m.live_lagging = true;
            Ok(())
        });
    }
    if let Some(cb) = emit {
        let mut st = service.state();
        let (lag, last) = hub.snapshot();
        st.live_lagging = st.live_lagging || lag;
        st.last_lines = last;
        cb(RecorderEvent::State(Box::new(st)));
    }
}

#[derive(Default)]
struct JobTracker {
    active: HashSet<String>,
    finals: HashMap<String, Meta>,
    handles: Vec<JoinHandle<()>>,
    closed: bool,
}

struct DictaphoneInner {
    service: Arc<RecorderService>,
    cfg: Mutex<DictaphoneConfig>,
    live_hub: Arc<LiveHub>,
    jobs: Mutex<JobTracker>,
    jobs_cancel: CancelToken,
    explicit_stop: AtomicBool,
}

pub struct DictaphoneService {
    inner: Arc<DictaphoneInner>,
}

impl DictaphoneService {
    pub fn new(cfg: DictaphoneConfig) -> Self {
        let live_hub = Arc::new(LiveHub::default());
        live_hub
            .live_enabled
            .store(cfg.recorder.live && cfg.transcriber.is_some() && !cfg.recorder.live_unavailable, Ordering::Release);
        let service_holder: Arc<Mutex<Option<Arc<RecorderService>>>> = Arc::new(Mutex::new(None));
        let inner_holder: Arc<Mutex<Option<Arc<DictaphoneInner>>>> = Arc::new(Mutex::new(None));

        let user_emit = cfg.recorder.emit.clone();
        let inner_weak = Arc::clone(&inner_holder);
        let wrapped_emit: EmitFn = Arc::new(move |ev| {
            let maybe_inner = inner_weak.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let Some(strong) = maybe_inner else {
                return;
            };
            match ev {
                RecorderEvent::State(mut st) => {
                    let (lag, last) = strong.live_hub.snapshot();
                    st.live_lagging = st.live_lagging || lag;
                    st.last_lines = last;
                    if let Some(cb) = &user_emit {
                        cb(RecorderEvent::State(st));
                    }
                }
                RecorderEvent::Done(meta) => {
                    if strong.explicit_stop.load(Ordering::Acquire) {
                        return;
                    }
                    strong.live_hub.signal_stop();
                    if meta.status == Status::Done {
                        let s2 = Arc::clone(&strong);
                        let id = meta.id.clone();
                        let _ = std::thread::Builder::new().name("echo-dict-autotranscribe".into()).spawn(move || {
                            s2.live_hub.join_worker();
                            if let Ok(trans_meta) = s2.service.mutate(&id, |m| {
                                m.status = Status::Transcribing;
                                m.progress = 0.0;
                                Ok(())
                            }) {
                                enqueue_job(&s2, trans_meta);
                            }
                        });
                    } else if let Some(cb) = &user_emit {
                        cb(RecorderEvent::Done(meta));
                    }
                }
                other => {
                    if let Some(cb) = &user_emit {
                        cb(other);
                    }
                }
            }
        });

        let mut wired_rec = cfg.recorder.clone();
        wired_rec.live = false;
        wired_rec.emit = Some(wrapped_emit);
        wired_rec.mic_factory = cfg.recorder.mic_factory.clone().map(|f| {
            make_deferred_tap(
                "mic",
                f,
                Arc::clone(&live_hub),
                cfg.recorder.now.clone(),
                Arc::clone(&service_holder),
                cfg.recorder.emit.clone(),
            )
        });
        wired_rec.system_factory = cfg.recorder.system_factory.clone().map(|f| {
            make_deferred_tap(
                "system",
                f,
                Arc::clone(&live_hub),
                cfg.recorder.now.clone(),
                Arc::clone(&service_holder),
                cfg.recorder.emit.clone(),
            )
        });

        let service = Arc::new(RecorderService::new(wired_rec));
        *service_holder.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&service));

        let inner = Arc::new(DictaphoneInner {
            service,
            cfg: Mutex::new(cfg),
            live_hub,
            jobs: Mutex::new(JobTracker::default()),
            jobs_cancel: CancelToken::new(),
            explicit_stop: AtomicBool::new(false),
        });
        *inner_holder.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&inner));
        Self { inner }
    }

    pub fn configure(
        &self,
        engine: impl Into<String>,
        transcriber: Option<Arc<dyn BatchTranscriber>>,
        live: bool,
        max_minutes: u32,
    ) {
        let engine = engine.into();
        self.inner.service.configure(engine.clone(), false, max_minutes);
        let mut cfg = self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner());
        cfg.recorder.engine = engine;
        cfg.recorder.live = live;
        cfg.recorder.max_minutes = max_minutes;
        self.inner
            .live_hub
            .live_enabled
            .store(live && transcriber.is_some() && !cfg.recorder.live_unavailable, Ordering::Release);
        cfg.transcriber = transcriber;
    }

    pub fn set_live_unavailable(&self, unavailable: bool) {
        self.inner.service.set_live_unavailable(unavailable);
        let mut cfg = self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner());
        cfg.recorder.live_unavailable = unavailable;
        self.inner
            .live_hub
            .live_enabled
            .store(cfg.recorder.live && cfg.transcriber.is_some() && !unavailable, Ordering::Release);
    }

    pub fn set_mic_device(&self, mic_device: Option<String>) {
        self.inner.service.set_mic_device(mic_device);
    }

    pub fn start(&self, opts: StartOptions) -> Result<Meta, RecorderError> {
        if self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner()).closed {
            return Err(RecorderError::Message(tr("Recorder service is stopped").into()));
        }
        let cfg = self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.inner
            .live_hub
            .live_enabled
            .store(cfg.recorder.live && cfg.transcriber.is_some() && !cfg.recorder.live_unavailable, Ordering::Release);
        // A rejected second start must not wipe the running recording's live draft.
        let armed = (self.inner.service.state().status == Status::None).then(|| {
            self.inner
                .live_hub
                .reset_for_run(cfg.recorder.live && cfg.transcriber.is_some(), cfg.recorder.live_unavailable)
        });
        let meta = self.inner.service.start(opts)?;
        let cancel = armed.unwrap_or_default();
        self.inner.live_hub.queue_state.lock().unwrap_or_else(|e| e.into_inner()).active_id = Some(meta.id.clone());
        if cfg.recorder.live && !cfg.recorder.live_unavailable {
            if let Some(stt) = cfg.transcriber {
                let inner = Arc::clone(&self.inner);
                let rec_dir = cfg.recorder.dir.join(&meta.id);
                let id = meta.id.clone();
                let handle = std::thread::Builder::new()
                    .name("echo-dict-live".into())
                    .spawn(move || live_worker(&inner, &rec_dir, &id, stt, cancel))
                    .map_err(|e| RecorderError::Io(io::Error::other(e.to_string())))?;
                *self.inner.live_hub.worker.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
            }
        }
        Ok(meta)
    }

    pub fn pause(&self) -> Result<(), RecorderError> {
        self.inner.live_hub.paused.store(true, Ordering::Release);
        self.inner.service.pause()
    }

    pub fn resume(&self) -> Result<(), RecorderError> {
        self.inner.live_hub.paused.store(false, Ordering::Release);
        self.inner.service.resume()
    }

    pub fn stop(&self) -> Result<Meta, RecorderError> {
        struct ResetStop<'a>(&'a AtomicBool);
        impl Drop for ResetStop<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }

        self.inner.explicit_stop.store(true, Ordering::Release);
        let _reset = ResetStop(&self.inner.explicit_stop);
        self.inner.live_hub.signal_stop();
        let res = self.inner.service.stop();
        self.inner.live_hub.join_worker();

        let meta = res?;
        if meta.status != Status::Done {
            return Ok(meta);
        }
        let trans_meta = self.inner.service.mutate(&meta.id, |m| {
            m.status = Status::Transcribing;
            m.progress = 0.0;
            Ok(())
        })?;
        if let Some(emit) = &self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).recorder.emit {
            emit(RecorderEvent::State(Box::new(LiveState {
                id: trans_meta.id.clone(),
                status: Status::Transcribing,
                elapsed_ms: trans_meta.duration_ms,
                ..Default::default()
            })));
        }
        enqueue_job(&self.inner, trans_meta.clone());
        Ok(trans_meta)
    }

    /// Query or subscribe "a recording is running" (TTS stays silent then).
    pub fn recording_activity(&self) -> RecordingActivity {
        self.inner.service.activity()
    }

    /// Where messages for the user go; the call watcher shares it.
    pub fn notifier(&self) -> Option<NotifyFn> {
        self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).recorder.notify.clone()
    }

    pub fn state(&self) -> LiveState {
        let mut st = self.inner.service.state();
        if st.status != Status::None {
            let (lag, last) = self.inner.live_hub.snapshot();
            st.live_lagging = st.live_lagging || lag;
            st.last_lines = last;
        }
        st
    }

    pub fn list(&self) -> Result<Vec<Meta>, RecorderError> {
        self.inner.service.list()
    }

    pub fn list_recent(&self, limit: usize) -> Result<Vec<RecentRecording>, RecorderError> {
        let dir = self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).recorder.dir.clone();
        let mut recent = list_recent_recordings(&dir, limit)?;
        let st = self.inner.service.state();
        if st.status != Status::None {
            if let Some(item) = recent.iter_mut().find(|r| r.id == st.id) {
                item.status = st.status;
                item.duration_ms = st.elapsed_ms;
            }
        }
        Ok(recent)
    }

    pub fn list_entries(&self) -> Result<Vec<RecordingEntry>, RecorderError> {
        let metas = self.list()?;
        let mut out = Vec::with_capacity(metas.len());
        for m in metas {
            let segs = self.get(&m.id).map(|(_, s)| s).unwrap_or_default();
            out.push(summarize_recording(&m, &segs));
        }
        Ok(out)
    }

    pub fn get(&self, id: &str) -> Result<(Meta, Vec<Segment>), RecorderError> {
        self.inner.service.get(id)
    }

    pub fn delete(&self, id: &str) -> Result<(), RecorderError> {
        if self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner()).active.contains(id) {
            return Err(RecorderError::Message(tr("Recording is currently in use").into()));
        }
        self.inner.service.delete(id)
    }

    pub fn delete_audio(&self, id: &str) -> Result<(), RecorderError> {
        if self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner()).active.contains(id) {
            return Err(RecorderError::Message(tr("Recording is currently in use").into()));
        }
        self.inner.service.delete_audio(id)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<(), RecorderError> {
        self.inner.service.rename(id, title)
    }

    pub fn rename_speaker(&self, id: &str, track_id: &str, label: &str) -> Result<(), RecorderError> {
        self.inner.service.rename_speaker(id, track_id, label)
    }

    pub fn set_chat_session(&self, id: &str, chat_id: &str) -> Result<(), RecorderError> {
        self.inner.service.set_chat_session(id, chat_id)
    }

    pub fn cleanup_audio(&self, days: i32) -> Result<(), RecorderError> {
        self.inner.service.cleanup_audio(days)
    }

    pub fn import_from(&self, from_dir: &Path) -> Result<ImportReport, RecorderError> {
        let dir = self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).recorder.dir.clone();
        import_recordings(from_dir, &dir)
    }

    pub fn retranscribe(&self, id: &str) -> Result<(), RecorderError> {
        {
            let jobs = self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if jobs.closed {
                return Err(RecorderError::Message(tr("Recorder service is stopped").into()));
            }
            if jobs.active.contains(id) {
                return Err(RecorderError::Message(tr("Recording is currently in use").into()));
            }
        }
        let _ = self.inner.service.validate_retranscribe(id)?;
        let engine = self.inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).recorder.engine.clone();
        let meta = self.inner.service.mutate(id, |m| {
            m.status = Status::Transcribing;
            m.progress = 0.0;
            m.error.clear();
            m.stt_engine = engine;
            Ok(())
        })?;
        enqueue_job(&self.inner, meta);
        Ok(())
    }

    pub fn recover(&self) -> Result<Vec<Meta>, RecorderError> {
        let recovered = self.inner.service.recover()?;
        let all = self.inner.service.list()?;
        for meta in all {
            if meta.status == Status::Transcribing {
                enqueue_job(&self.inner, meta);
            }
        }
        Ok(recovered)
    }

    pub fn bar_snapshot(&self) -> (Option<Meta>, Option<Vec<Track>>) {
        let (_, active_tracks) = self.inner.service.bar_snapshot();
        let jobs = self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let mut final_meta: Option<Meta> = None;
        for m in jobs.finals.values() {
            if m.status == Status::Transcribing {
                let replace = match &final_meta {
                    None => true,
                    Some(cur) => m.started_at < cur.started_at || (m.started_at == cur.started_at && m.id < cur.id),
                };
                if replace {
                    final_meta = Some(m.clone());
                }
            }
        }
        (final_meta, active_tracks)
    }

    pub fn close(&self) {
        {
            let mut jobs = self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
            jobs.closed = true;
        }
        self.inner.jobs_cancel.cancel();
        let _ = self.stop();
        self.inner.service.close();
        let handles = {
            let mut jobs = self.inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut jobs.handles)
        };
        for h in handles {
            let _ = h.join();
        }
    }
}

impl Drop for DictaphoneService {
    fn drop(&mut self) {
        self.close();
    }
}

fn make_deferred_tap(
    track_id: &'static str,
    inner_factory: SourceFactory,
    hub: Arc<LiveHub>,
    now_fn: Option<NowFn>,
    service_holder: Arc<Mutex<Option<Arc<RecorderService>>>>,
    emit: Option<EmitFn>,
) -> SourceFactory {
    Arc::new(move || -> Arc<dyn CaptureSource> {
        let maybe_svc = service_holder.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match maybe_svc {
            Some(service) => Arc::new(TapSource {
                track_id: track_id.to_string(),
                inner: inner_factory(),
                hub: Arc::clone(&hub),
                now_fn: now_fn.clone(),
                service,
                emit: emit.clone(),
                relay: Mutex::new(None),
            }),
            None => inner_factory(),
        }
    })
}

fn live_worker(inner: &DictaphoneInner, rec_dir: &Path, id: &str, stt: Arc<dyn BatchTranscriber>, cancel: CancelToken) {
    let Ok(mut live_file) = OpenOptions::new().create(true).append(true).open(rec_dir.join("live.jsonl")) else {
        return;
    };
    let cfg = inner.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let now_fn = cfg.recorder.now.clone();
    let emit = cfg.recorder.emit.clone();

    loop {
        let first = {
            let mut st = inner.live_hub.queue_state.lock().unwrap_or_else(|e| e.into_inner());
            while st.queue.is_empty() && !st.stopped && !cancel.is_cancelled() {
                st = inner.live_hub.cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            if st.stopped || cancel.is_cancelled() {
                return;
            }
            st.queue.pop_front()
        };
        let Some(first) = first else {
            continue;
        };

        let now = Timestamp::from_system_time(now_fn.as_ref().map_or_else(std::time::SystemTime::now, |f| f()));
        if now.duration_ms_since(first.queued) > LIVE_LAG_LIMIT_MS {
            drop_live_and_emit(inner, id, emit.as_ref());
            return;
        }

        let mut items = vec![first];
        let deadline = std::time::Instant::now() + LIVE_GATHER_WINDOW;
        while items.len() < LIVE_BATCH_MAX {
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            if rem.is_zero() {
                break;
            }
            let mut st = inner.live_hub.queue_state.lock().unwrap_or_else(|e| e.into_inner());
            if st.stopped || cancel.is_cancelled() {
                return;
            }
            if let Some(next) = st.queue.pop_front() {
                items.push(next);
                continue;
            }
            let (next_st, wait_res) = inner.live_hub.cv.wait_timeout(st, rem).unwrap_or_else(|e| e.into_inner());
            st = next_st;
            if st.stopped || cancel.is_cancelled() {
                return;
            }
            if let Some(next) = st.queue.pop_front() {
                items.push(next);
            } else if wait_res.timed_out() {
                break;
            }
        }

        let segments = match recognize_items(rec_dir, &items, stt.as_ref(), "live", &cancel) {
            Ok(segs) => segs,
            Err(_) => {
                if !cancel.is_cancelled() {
                    drop_live_and_emit(inner, id, emit.as_ref());
                }
                return;
            }
        };

        for seg in segments {
            if cancel.is_cancelled() {
                return;
            }
            let Ok(mut line) = serde_json::to_vec(&seg) else {
                return;
            };
            line.push(b'\n');
            if live_file.write_all(&line).is_err() {
                return;
            }
            let snapshot_last = {
                let mut st = inner.live_hub.queue_state.lock().unwrap_or_else(|e| e.into_inner());
                st.last.push(seg.clone());
                if st.last.len() > 3 {
                    let drop_count = st.last.len() - 3;
                    st.last.drain(..drop_count);
                }
                (st.lagging, st.last.clone())
            };
            *inner.live_hub.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = snapshot_last;
            if let Some(cb) = &emit {
                cb(RecorderEvent::Segment { id: id.to_string(), segment: seg });
            }
        }
    }
}

fn drop_live_and_emit(inner: &DictaphoneInner, id: &str, emit: Option<&EmitFn>) {
    let last = {
        let mut st = inner.live_hub.queue_state.lock().unwrap_or_else(|e| e.into_inner());
        st.stopped = true;
        st.lagging = true;
        st.queue.clear();
        st.last.clone()
    };
    *inner.live_hub.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = (true, last);
    let _ = inner.service.mutate(id, |m| {
        m.live_lagging = true;
        Ok(())
    });
    if let Some(cb) = emit {
        let mut state = inner.service.state();
        let (lag, last) = inner.live_hub.snapshot();
        state.live_lagging = state.live_lagging || lag;
        state.last_lines = last;
        cb(RecorderEvent::State(Box::new(state)));
    }
}

fn enqueue_job(inner: &Arc<DictaphoneInner>, meta: Meta) {
    let id = meta.id.clone();
    {
        let mut jobs = inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
        if jobs.closed || jobs.active.contains(&id) {
            return;
        }
        jobs.active.insert(id.clone());
        jobs.finals.insert(id.clone(), meta);
    }

    let i2 = Arc::clone(inner);
    let job_id = id.clone();
    if let Ok(handle) = std::thread::Builder::new().name("echo-dict-final".into()).spawn(move || {
        let cfg = i2.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let user_emit = cfg.recorder.emit.clone();
        let forwarded_emit: Option<EmitFn> = user_emit.clone().map(|cb| {
            let i3 = Arc::clone(&i2);
            let jid = job_id.clone();
            Arc::new(move |ev: RecorderEvent| {
                if let RecorderEvent::Progress { progress, .. } = &ev {
                    if let Some(m) = i3.jobs.lock().unwrap_or_else(|e| e.into_inner()).finals.get_mut(&jid) {
                        m.progress = *progress;
                    }
                }
                cb(ev);
            }) as EmitFn
        });

        let callbacks = TranscribeCallbacks {
            emit: forwarded_emit,
            update_chat: cfg.recorder.update_chat.clone(),
            notify: cfg.recorder.notify.clone(),
        };
        let res = transcribe_recording(
            &i2.service,
            &cfg.recorder.dir,
            &job_id,
            cfg.transcriber.as_deref(),
            &i2.jobs_cancel,
            &callbacks,
        );
        if let Err(err) = res {
            if !i2.jobs_cancel.is_cancelled() {
                let err_msg = format_transcription_error(&err);
                if let Ok(failed) = i2.service.mutate(&job_id, |m| {
                    m.status = Status::Failed;
                    m.error = err_msg.clone();
                    Ok(())
                }) {
                    if let Some(cb) = &cfg.recorder.update_chat {
                        cb(&failed, &[]);
                    }
                    if let Some(cb) = &user_emit {
                        cb(RecorderEvent::Done(Box::new(failed)));
                    }
                }
            }
        }

        let mut jobs = i2.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.active.remove(&job_id);
        jobs.finals.remove(&job_id);
    }) {
        inner.jobs.lock().unwrap_or_else(|e| e.into_inner()).handles.push(handle);
    } else {
        let mut jobs = inner.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.active.remove(&id);
        jobs.finals.remove(&id);
    }
}

fn format_transcription_error(err: &TranscribeError) -> String {
    let err_str = err.to_string();
    match err {
        TranscribeError::Stt(SttError::RuntimeMissing) => err_str,
        _ => tr_args("Transcription failed: {err}", &[("err", &err_str)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_missing_error_is_not_wrapped() {
        let rt = TranscribeError::Stt(SttError::RuntimeMissing);
        assert_eq!(format_transcription_error(&rt), SttError::RuntimeMissing.to_string());
        let other = TranscribeError::Stt(SttError::Timeout);
        assert_ne!(format_transcription_error(&other), SttError::Timeout.to_string());
        assert!(format_transcription_error(&other).contains(&SttError::Timeout.to_string()));
    }
}
