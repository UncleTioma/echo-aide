use std::collections::{HashMap, VecDeque};
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard};

use echo_core::i18n::{tr, tr_args};

use super::activity::RecordingActivity;
use super::gain::QuietMeter;
use super::readretry::{read_file_retry, write_json_atomic};
use super::segmenter::{Segmenter, SAMPLE_RATE};
use super::time::Timestamp;
use super::types::{
    is_valid_id, LiveState, Meta, RecorderConfig, RecorderError, Segment, StartOptions, Status, Track,
    DEFAULT_MAX_MINUTES, ONE_GIB,
};
use super::worker::{
    capture_loop, is_safe_track_file, monitor_loop, read_live, record_dir, save_meta, snapshot_live_state, stop_impl,
    write_zeros, ActiveRun, ServiceInner, ServiceState, SourceRun,
};
use crate::wav::{repair_wav, WavWriter};

static ID_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct RecorderService {
    inner: Arc<ServiceInner>,
}

impl RecorderService {
    pub fn new(mut cfg: RecorderConfig) -> Self {
        if cfg.max_minutes == 0 {
            cfg.max_minutes = DEFAULT_MAX_MINUTES;
        }
        Self { inner: ServiceInner::new(cfg) }
    }

    pub(crate) fn lock_state(&self) -> MutexGuard<'_, ServiceState> {
        self.inner.lock_state()
    }

    /// Query or subscribe "a recording is running".
    pub fn activity(&self) -> RecordingActivity {
        self.inner.activity.clone()
    }

    pub fn configure(&self, engine: impl Into<String>, live: bool, max_minutes: u32) {
        let mut st = self.lock_state();
        st.cfg.engine = engine.into();
        st.cfg.live = live;
        st.cfg.max_minutes = if max_minutes == 0 { DEFAULT_MAX_MINUTES } else { max_minutes };
    }

    pub fn set_live_unavailable(&self, unavailable: bool) {
        let mut st = self.lock_state();
        st.cfg.live_unavailable = unavailable;
    }

    pub fn set_mic_device(&self, mic_device: Option<String>) {
        let slot = self.lock_state().cfg.mic_device_slot.clone();
        if let Some(slot) = slot {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = mic_device;
        }
    }

    pub fn start(&self, opts: StartOptions) -> Result<Meta, RecorderError> {
        let st = self.lock_state();
        if st.active.is_some() {
            return Err(RecorderError::Message(tr("Recording is already in progress").into()));
        }
        if st.closed {
            return Err(RecorderError::Message(tr("Recorder service is stopped").into()));
        }
        let cfg = st.cfg.clone();
        drop(st);
        // Before the microphone opens; dropped by every early return below.
        let activity = self.inner.activity.begin();

        fs::create_dir_all(&cfg.dir)?;
        if let Some(free_fn) = &cfg.free_bytes {
            let free = free_fn(&cfg.dir)?;
            if free < ONE_GIB {
                return Err(RecorderError::Message(tr("Not enough disk space").into()));
            }
        }

        let now = cfg.now_timestamp();
        let id = generate_id(now);
        let dir = record_dir(&cfg.dir, &id)?;
        fs::create_dir_all(dir.join("tmp"))?;

        let offset = cfg.local_offset_secs.unwrap_or_else(Timestamp::current_local_zone_secs);
        let stamp = now.format_local_title_stamp(offset);
        let title = default_recording_title(&opts.call_app, &stamp);
        let source_kind = if opts.source.is_empty() { "manual".to_string() } else { opts.source.clone() };

        let mut meta = Meta {
            id: id.clone(),
            title,
            started_at: now,
            status: Status::Recording,
            stt_engine: cfg.engine.clone(),
            source: source_kind,
            call_app: opts.call_app.clone(),
            live_lagging: cfg.live_unavailable,
            tracks: vec![
                Track { id: "mic".into(), label: tr("Me").into(), file: "mic.wav".into(), ..Default::default() },
                Track {
                    id: "system".into(),
                    label: tr("Other side").into(),
                    file: "system.wav".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut tracks: HashMap<String, SourceRun> = HashMap::new();
        let mut receivers: Vec<(String, mpsc::Receiver<Vec<i16>>)> = Vec::new();
        #[cfg(windows)]
        let origin = crate::capture::sys::qpc_now();
        #[cfg(not(windows))]
        let origin = 0_u64;

        let cleanup_fail =
            |tracks: &mut HashMap<String, SourceRun>, chat_id: &str, err: RecorderError| -> RecorderError {
                for trk in tracks.values_mut() {
                    trk.source.stop();
                    let _ = trk.writer.close();
                }
                if !chat_id.is_empty() {
                    if let Some(del) = &cfg.delete_chat {
                        let _ = del(chat_id);
                    }
                }
                let _ = fs::remove_dir_all(&dir);
                err
            };

        let factories: [Option<&super::source::SourceFactory>; 2] =
            [cfg.mic_factory.as_ref(), cfg.system_factory.as_ref()];
        for (i, factory) in factories.into_iter().enumerate() {
            if i == 1 && !opts.system_audio {
                continue;
            }
            let Some(factory) = factory else {
                if i == 0 {
                    return Err(cleanup_fail(
                        &mut tracks,
                        "",
                        RecorderError::Message(tr("Microphone is unavailable").into()),
                    ));
                }
                meta.error = tr("Failed to capture PC audio").into();
                continue;
            };
            let source = factory();
            let rx = match source.start(origin) {
                Ok(rx) => rx,
                Err(err) => {
                    if i == 0 {
                        return Err(cleanup_fail(&mut tracks, "", RecorderError::Message(err)));
                    }
                    meta.error = tr_args("Failed to capture PC audio: {err}", &[("err", &err)]);
                    continue;
                }
            };
            let track_path = dir.join(&meta.tracks[i].file);
            let mut writer = match WavWriter::create(&track_path, SAMPLE_RATE, 1) {
                Ok(w) => w,
                Err(err) => {
                    source.stop();
                    return Err(cleanup_fail(&mut tracks, "", RecorderError::Io(err)));
                }
            };
            meta.tracks[i].available = true;
            meta.tracks[i].device = source.device_name();
            if let Some(note) = source.fallback_note() {
                if !meta.notes.contains(&note) {
                    meta.notes.push(note.clone());
                }
                if let Some(notify) = &cfg.notify {
                    notify(&note);
                }
            }

            let mut segmenter = Segmenter::new(false);
            let mut samples = 0_u64;
            // Both timelines share `started_at` even when opening the second endpoint takes longer.
            let gap_ms = cfg.now_timestamp().duration_ms_since(now).max(0) as u64;
            let gap_samples = gap_ms * 16;
            if gap_samples > 0 {
                if let Err(err) = write_zeros(&mut writer, gap_samples, Some(&mut segmenter)) {
                    source.stop();
                    let _ = writer.close();
                    return Err(cleanup_fail(&mut tracks, "", RecorderError::Io(err)));
                }
                samples = gap_samples;
            }

            let track_id = meta.tracks[i].id.clone();
            tracks.insert(track_id.clone(), SourceRun { source, writer, samples, segmenter });
            receivers.push((track_id, rx));
        }

        if let Some(create_chat) = &cfg.create_chat {
            match create_chat(&meta) {
                Ok(chat_id) => meta.chat_session_id = chat_id,
                Err(err) => return Err(cleanup_fail(&mut tracks, "", RecorderError::Message(err))),
            }
        }

        if let Err(err) = save_meta(&self.inner, &cfg.dir, &meta) {
            return Err(cleanup_fail(&mut tracks, &meta.chat_session_id, err));
        }

        let stop_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let mut st = self.lock_state();
        if st.closed {
            drop(st);
            return Err(cleanup_fail(
                &mut tracks,
                &meta.chat_session_id,
                RecorderError::Message(tr("Recorder service is stopped").into()),
            ));
        }
        if st.active.is_some() {
            drop(st);
            return Err(cleanup_fail(
                &mut tracks,
                &meta.chat_session_id,
                RecorderError::Message(tr("Recording is already in progress").into()),
            ));
        }

        let mut capture_threads = Vec::with_capacity(receivers.len());
        for (track_id, rx) in receivers {
            let inner = Arc::clone(&self.inner);
            let live = cfg.live;
            let tid = track_id.clone();
            let handle = std::thread::Builder::new()
                .name(format!("echo-rec-{track_id}"))
                .spawn(move || capture_loop(&inner, &tid, rx, live))
                .map_err(|e| RecorderError::Io(io::Error::other(e.to_string())))?;
            capture_threads.push(handle);
        }

        let monitor_inner = Arc::clone(&self.inner);
        let monitor_signal = Arc::clone(&stop_signal);
        let monitor_thread = std::thread::Builder::new()
            .name("echo-rec-monitor".into())
            .spawn(move || monitor_loop(&monitor_inner, &monitor_signal))
            .map_err(|e| RecorderError::Io(io::Error::other(e.to_string())))?;

        st.active = Some(ActiveRun {
            quiet: QuietMeter::default(),
            meta: meta.clone(),
            tracks,
            last: Vec::new(),
            live_queue: VecDeque::new(),
            live_stopped: false,
            stopping: false,
            cfg,
            stop_signal,
            capture_threads,
            monitor_thread: Some(monitor_thread),
            _activity: Some(activity),
        });

        Ok(meta)
    }

    pub fn stop(&self) -> Result<Meta, RecorderError> {
        stop_impl(&self.inner)
    }

    pub fn pause(&self) -> Result<(), RecorderError> {
        self.set_pause(true)
    }

    pub fn resume(&self) -> Result<(), RecorderError> {
        self.set_pause(false)
    }

    fn set_pause(&self, paused: bool) -> Result<(), RecorderError> {
        let mut st = self.lock_state();
        let dir = st.cfg.dir.clone();
        let Some(run) = st.active.as_mut() else {
            return Err(RecorderError::Message(tr("No recording in progress").into()));
        };
        run.quiet.reset();
        run.meta.mic_quiet = false;
        run.meta.status = if paused { Status::Paused } else { Status::Recording };
        let snapshot = run.meta.clone();
        drop(st);
        save_meta(&self.inner, &dir, &snapshot)
    }

    pub fn state(&self) -> LiveState {
        let st = self.lock_state();
        snapshot_live_state(st.active.as_ref())
    }

    pub fn list(&self) -> Result<Vec<Meta>, RecorderError> {
        let dir = self.lock_state().cfg.dir.clone();
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(RecorderError::Io(e)),
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(id) = name.to_str() else {
                continue;
            };
            if !is_valid_id(id) {
                continue;
            }
            if let Ok((m, _)) = self.get(id) {
                out.push(m);
            }
        }
        out.sort_by_key(|m| std::cmp::Reverse(m.started_at));
        Ok(out)
    }

    pub fn get(&self, id: &str) -> Result<(Meta, Vec<Segment>), RecorderError> {
        let base_dir = self.lock_state().cfg.dir.clone();
        let d = record_dir(&base_dir, id)?;
        let bytes = read_file_retry(&d.join("meta.json"))?;
        let mut meta: Meta = serde_json::from_slice(&bytes)?;

        {
            let st = self.lock_state();
            if let Some(run) = &st.active {
                if run.meta.id == id {
                    meta = run.meta.clone();
                }
            }
        }

        meta.audio_bytes = 0;
        if !meta.audio_deleted {
            for t in &meta.tracks {
                if !is_safe_track_file(&t.file) {
                    continue;
                }
                if let Ok(info) = fs::metadata(d.join(&t.file)) {
                    meta.audio_bytes += info.len() as i64;
                }
            }
        }

        match read_file_retry(&d.join("transcript.json")) {
            Ok(seg_bytes) => {
                let segs: Vec<Segment> = serde_json::from_slice(&seg_bytes)?;
                Ok((meta, segs))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((meta, read_live(&d.join("live.jsonl")))),
            Err(e) => Err(RecorderError::Io(e)),
        }
    }

    fn check_mutable(&self, id: &str) -> Result<Meta, RecorderError> {
        let (meta, _) = self.get(id)?;
        let st = self.lock_state();
        let busy = st.active.as_ref().is_some_and(|r| r.meta.id == id) || st.jobs.contains(id);
        if busy {
            return Err(RecorderError::Message(tr("Recording is currently in use").into()));
        }
        Ok(meta)
    }

    pub fn delete(&self, id: &str) -> Result<(), RecorderError> {
        let _op = self.inner.op_mu.lock().unwrap_or_else(|e| e.into_inner());
        let meta = self.check_mutable(id)?;
        let cfg = self.lock_state().cfg.clone();
        if !meta.chat_session_id.is_empty() {
            if let Some(del) = &cfg.delete_chat {
                del(&meta.chat_session_id).map_err(RecorderError::Message)?;
            }
        }
        let d = record_dir(&cfg.dir, id)?;
        fs::remove_dir_all(d)?;
        Ok(())
    }

    pub fn delete_audio(&self, id: &str) -> Result<(), RecorderError> {
        let _op = self.inner.op_mu.lock().unwrap_or_else(|e| e.into_inner());
        let mut meta = self.check_mutable(id)?;
        let base_dir = self.lock_state().cfg.dir.clone();
        let d = record_dir(&base_dir, id)?;
        for name in ["mic.wav", "system.wav"] {
            if let Err(err) = fs::remove_file(d.join(name)) {
                if err.kind() != io::ErrorKind::NotFound {
                    return Err(RecorderError::Io(err));
                }
            }
        }
        meta.audio_deleted = true;
        save_meta(&self.inner, &base_dir, &meta)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<(), RecorderError> {
        if title.is_empty() {
            return Err(RecorderError::Message(tr("Please specify a title").into()));
        }
        let title = title.to_string();
        self.edit(id, move |m| {
            m.title = title;
            Ok(())
        })
    }

    pub fn rename_speaker(&self, id: &str, track_id: &str, label: &str) -> Result<(), RecorderError> {
        if label.is_empty() {
            return Err(RecorderError::Message(tr("Please specify a speaker name").into()));
        }
        let track_id = track_id.to_string();
        let label = label.to_string();
        self.edit(id, move |m| {
            for t in &mut m.tracks {
                if t.id == track_id {
                    t.label = label;
                    return Ok(());
                }
            }
            Err(RecorderError::Message(tr("Track not found").into()))
        })
    }

    /// Relinks a recording to another chat without calling `update_chat` (safe inside that callback).
    pub fn set_chat_session(&self, id: &str, chat_id: &str) -> Result<(), RecorderError> {
        let chat_id = chat_id.to_string();
        self.mutate(id, move |m| {
            m.chat_session_id = chat_id;
            Ok(())
        })
        .map(|_| ())
    }

    fn edit(&self, id: &str, change: impl FnOnce(&mut Meta) -> Result<(), RecorderError>) -> Result<(), RecorderError> {
        let (_, segs) = self.get(id)?;
        let meta = self.mutate(id, change)?;
        let update_chat = self.lock_state().cfg.update_chat.clone();
        if let Some(cb) = update_chat {
            cb(&meta, &segs);
        }
        Ok(())
    }

    pub fn mutate(
        &self,
        id: &str,
        change: impl FnOnce(&mut Meta) -> Result<(), RecorderError>,
    ) -> Result<Meta, RecorderError> {
        let mut st = self.lock_state();
        let base_dir = st.cfg.dir.clone();
        let d = record_dir(&base_dir, id)?;
        let _persist = self.inner.persist_mu.lock().unwrap_or_else(|e| e.into_inner());

        let mut meta = match st.active.as_ref().filter(|run| run.meta.id == id) {
            Some(run) => run.meta.clone(),
            None => serde_json::from_slice(&read_file_retry(&d.join("meta.json"))?)?,
        };

        change(&mut meta)?;
        write_json_atomic(&d.join("meta.json"), &meta)?;

        if let Some(run) = st.active.as_mut() {
            if run.meta.id == id {
                run.meta = meta.clone();
            }
        }
        if st.jobs.contains(id) {
            st.finals.insert(id.to_string(), meta.clone());
        }
        Ok(meta)
    }

    /// Validates that an existing recording still has audio before a retranscription job starts.
    pub fn validate_retranscribe(&self, id: &str) -> Result<Meta, RecorderError> {
        let _op = self.inner.op_mu.lock().unwrap_or_else(|e| e.into_inner());
        if self.lock_state().closed {
            return Err(RecorderError::Message(tr("Recorder service is stopped").into()));
        }
        let meta = self.check_mutable(id)?;
        if meta.audio_deleted {
            return Err(RecorderError::Message(tr("Audio has been deleted").into()));
        }
        Ok(meta)
    }

    /// Recovers recordings left in `recording` or `paused` state after a crash:
    /// repairs their WAV headers, marks them `interrupted`, and returns them so the UI can offer them.
    pub fn recover(&self) -> Result<Vec<Meta>, RecorderError> {
        let all = self.list()?;
        let (base_dir, update_chat) = {
            let st = self.lock_state();
            (st.cfg.dir.clone(), st.cfg.update_chat.clone())
        };

        let mut recovered = Vec::new();
        for mut m in all {
            if matches!(m.status, Status::Recording | Status::Paused) {
                let d = record_dir(&base_dir, &m.id)?;
                for t in &m.tracks {
                    if t.available && is_safe_track_file(&t.file) {
                        let track_path = d.join(&t.file);
                        if let Err(err) = repair_wav(&track_path) {
                            m.error = err.to_string();
                        }
                        if let Ok(info) = fs::metadata(&track_path) {
                            let ms = (info.len().saturating_sub(44) * 1000 / 32_000) as i64;
                            m.duration_ms = m.duration_ms.max(ms);
                        }
                    }
                }
                m.status = Status::Interrupted;
                save_meta(&self.inner, &base_dir, &m)?;
                if let Some(cb) = &update_chat {
                    cb(&m, &[]);
                }
                recovered.push(m);
            }
        }
        Ok(recovered)
    }

    pub fn cleanup_audio(&self, days: i32) -> Result<(), RecorderError> {
        if days <= 0 {
            return Ok(());
        }
        let all = self.list()?;
        let cut = self.lock_state().cfg.now_timestamp().sub_days(days as u32);
        for m in all {
            if !m.audio_deleted
                && m.started_at < cut
                && !matches!(m.status, Status::Recording | Status::Paused | Status::Transcribing)
            {
                self.delete_audio(&m.id)?;
            }
        }
        Ok(())
    }

    pub fn close(&self) {
        let has_active = {
            let mut st = self.lock_state();
            if st.closed && st.active.is_none() {
                return;
            }
            st.closed = true;
            st.active.is_some()
        };
        if has_active {
            let _ = self.stop();
        }
    }

    #[cfg(test)]
    pub(crate) fn insert_final_for_test(&self, meta: Meta) {
        let mut st = self.lock_state();
        st.jobs.insert(meta.id.clone());
        st.finals.insert(meta.id.clone(), meta);
    }

    #[cfg(test)]
    pub(crate) fn remove_final_for_test(&self, id: &str) {
        let mut st = self.lock_state();
        st.jobs.remove(id);
        st.finals.remove(id);
    }

    #[cfg(test)]
    pub(crate) fn save_meta_for_test(&self, meta: &Meta) -> Result<(), RecorderError> {
        let dir = self.lock_state().cfg.dir.clone();
        save_meta(&self.inner, &dir, meta)
    }
}

impl Drop for RecorderService {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn default_recording_title(call_app: &str, stamp: &str) -> String {
    if call_app.is_empty() {
        tr_args("Conversation {time}", &[("time", stamp)])
    } else {
        tr_args("Call {app} {time}", &[("app", call_app), ("time", stamp)])
    }
}

fn generate_id(now: Timestamp) -> String {
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    let rand_bits = std::collections::hash_map::RandomState::new().build_hasher().finish();
    let nonce = ((rand_bits ^ seq) & 0xffff) as u16;
    format!("{}-{nonce:04x}", now.format_id_prefix())
}
