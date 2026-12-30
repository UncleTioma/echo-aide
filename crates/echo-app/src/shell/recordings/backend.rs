//! What the recordings panel asks of the engine, and the real implementation.

use std::{
    collections::{HashSet, VecDeque},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Mutex,
    },
};

use echo_brain::{
    http::CancelToken,
    summary::{
        format_transcript_for_lang, prepare_recording_prompt, LlmSummaryGenerator, RecordingPromptRequest,
        SummaryGenerator, TranscriptMeta, TranscriptSegment, TranscriptTrack,
    },
};
use echo_core::{
    i18n::{self, tr},
    old_data,
    recordings::{self, DraftSegment, ImportCounts, Made, Rec, RecStatus, Source, Speaker, SummaryKind},
    settings::Settings,
};
use echo_platform::{
    save_dialog,
    uiloop::{self, Event},
    warn,
};
use echo_voice::{
    dictaphone::{
        ChannelMute, DictaphonePlayer, DictaphoneService, PlaybackEvent, PlayerState, PlayerStatus,
        WasapiPlaybackBackend,
    },
    recorder::{Meta, Segment, Status, Timestamp},
};

use crate::shell::{
    chat::{one_shot_client, system_factory, Factory},
    privacy::{Desk, Masker},
};

/// Bumped by the recorder's events, so the panel reads the disk only when something changed.
pub static CHANGES: AtomicU64 = AtomicU64::new(0);

pub struct Answer {
    pub id: String,
    pub kind: SummaryKind,
    pub result: Result<Made, String>,
}

/// Shared across openings of the recordings panel so closing it does not lose in-flight answers.
#[derive(Default)]
pub struct SummaryHub {
    state: Mutex<SummaryState>,
}

#[derive(Default)]
struct SummaryState {
    in_flight: HashSet<(String, SummaryKind)>,
    ready: VecDeque<Answer>,
}

impl SummaryHub {
    pub fn pending_for(&self, id: &str) -> Option<SummaryKind> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight.iter().find(|(rec_id, _)| rec_id == id).map(|(_, kind)| *kind)
    }

    fn start(&self, id: &str, kind: SummaryKind) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight.insert((id.to_string(), kind))
    }

    fn finish(&self, answer: Answer) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight.remove(&(answer.id.clone(), answer.kind));
        state.ready.push_back(answer);
    }

    fn take_ready(&self) -> Option<Answer> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).ready.pop_front()
    }
}

pub trait Backend {
    /// True when the list or a transcript may differ from the last call.
    fn changed(&mut self) -> bool;
    fn list(&mut self) -> Vec<Rec>;
    fn transcript(&mut self, id: &str) -> String;
    /// The utterances behind the transcript.
    fn segments(&mut self, id: &str) -> Vec<DraftSegment>;
    /// The chat linked to the recording, created on first use in `data_dir`.
    fn link_chat(&mut self, data_dir: &Path, id: &str) -> io::Result<String>;
    fn rename(&mut self, id: &str, title: &str) -> Result<(), String>;
    fn rename_speaker(&mut self, id: &str, track_id: &str, label: &str) -> Result<(), String>;
    fn retranscribe(&mut self, id: &str) -> Result<(), String>;
    fn delete_audio(&mut self, id: &str) -> Result<(), String>;
    fn delete(&mut self, id: &str) -> Result<(), String>;
    /// Loads `id` into the player; stops what was playing.
    fn load(&mut self, id: &str) -> Result<(), String>;
    fn toggle_play(&mut self) -> Result<(), String>;
    fn seek_ms(&mut self, ms: u64);
    fn mute(&mut self, mute: ChannelMute);
    fn player(&mut self) -> PlayerState;
    fn stop_playback(&mut self);
    fn cached(&mut self, id: &str, kind: SummaryKind) -> Option<Made>;
    fn pending_for(&self, id: &str) -> Option<SummaryKind>;
    /// Starts making a summary or spec; the result comes from [`Backend::answer`].
    fn ask(&mut self, id: &str, kind: SummaryKind, settings: &Settings);
    fn answer(&mut self) -> Option<Answer>;
    /// Asks where to save and writes there; the message comes from [`Backend::notice`].
    fn export(&mut self, title: &str, markdown: String);
    fn notice(&mut self) -> Option<String>;
    fn import_old(&mut self);
    fn import_result(&mut self) -> Option<Result<ImportCounts, String>>;
    fn cleanup(&mut self, days: i32);
}

fn rec(meta: &Meta, zone: i64) -> Rec {
    let started = meta.started_at.unix_secs();
    let mut speakers: Vec<Speaker> = meta
        .tracks
        .iter()
        .filter(|t| t.available)
        .map(|t| Speaker { id: t.id.clone(), label: t.label.clone() })
        .collect();
    if speakers.is_empty() {
        speakers = meta.tracks.iter().map(|t| Speaker { id: t.id.clone(), label: t.label.clone() }).collect();
    }
    let status = match meta.status {
        Status::Recording => RecStatus::Recording,
        Status::Paused => RecStatus::Paused,
        Status::Transcribing => RecStatus::Transcribing,
        Status::Done | Status::None => RecStatus::Done,
        Status::Interrupted => RecStatus::Interrupted,
        Status::Failed => RecStatus::Failed,
    };
    Rec {
        id: meta.id.clone(),
        title: meta.title.clone(),
        started_ms: started * 1000,
        date: meta.started_at.format_local_title_stamp(zone),
        duration_ms: meta.duration_ms,
        has_audio: !meta.audio_deleted && meta.audio_bytes > 0,
        busy: matches!(meta.status, Status::Recording | Status::Paused | Status::Transcribing),
        status,
        percent: match meta.status {
            Status::Transcribing => echo_core::bar_actions::percent(meta.progress).into(),
            _ => 0,
        },
        live_lagging: meta.live_lagging,
        mic_quiet: meta.mic_quiet,
        notes: meta.notes.clone(),
        error: meta.error.clone(),
        speakers,
    }
}

/// The transcript as the model and the reader see it, plus what the prompt builder needs.
pub(crate) fn transcript_of(meta: &Meta, segments: &[Segment]) -> (TranscriptMeta, Vec<TranscriptSegment>, String) {
    let tm = TranscriptMeta {
        tracks: meta.tracks.iter().map(|t| TranscriptTrack { id: t.id.clone(), label: t.label.clone() }).collect(),
        is_draft: meta.status != Status::Done,
    };
    let segments: Vec<_> = segments
        .iter()
        .map(|s| TranscriptSegment {
            track: s.track.clone(),
            start_ms: s.start_ms,
            end_ms: s.end_ms,
            text: s.text.clone(),
        })
        .collect();
    let text = format_transcript_for_lang(&tm, &segments, i18n::language());
    (tm, segments, text)
}

fn lang_code() -> &'static str {
    match i18n::language() {
        i18n::Language::Uk => "uk",
        i18n::Language::En => "en",
    }
}

type ImportChannel = (Sender<Result<ImportCounts, String>>, Receiver<Result<ImportCounts, String>>);

pub struct EngineBackend {
    service: Arc<DictaphoneService>,
    dir: PathBuf,
    old_dir: Option<PathBuf>,
    player: Option<DictaphonePlayer>,
    events: Option<Receiver<PlaybackEvent>>,
    factory: Factory,
    summaries: Arc<SummaryHub>,
    notices: (Sender<String>, Receiver<String>),
    imports: ImportChannel,
    seen: u64,
}

impl EngineBackend {
    /// `dir` is the folder the service records into.
    #[cfg(test)]
    pub fn new(service: Arc<DictaphoneService>, dir: PathBuf) -> Self {
        Self::with_summaries(service, dir, Arc::new(SummaryHub::default()))
    }

    pub fn with_summaries(service: Arc<DictaphoneService>, dir: PathBuf, summaries: Arc<SummaryHub>) -> Self {
        Self {
            service,
            dir,
            old_dir: old_data::old_recordings_dir(std::env::var_os("APPDATA").as_deref()),
            player: None,
            events: None,
            factory: system_factory(),
            summaries,
            notices: mpsc::channel(),
            imports: mpsc::channel(),
            seen: CHANGES.load(Ordering::Relaxed),
        }
    }

    #[cfg(test)]
    pub(super) fn with_factory(mut self, factory: Factory) -> Self {
        self.factory = factory;
        self
    }

    #[cfg(test)]
    pub(super) fn with_old_dir(mut self, old_dir: Option<PathBuf>) -> Self {
        self.old_dir = old_dir;
        self
    }

    fn player_mut(&mut self) -> Result<&DictaphonePlayer, String> {
        if self.player.is_none() {
            let (tx, rx) = mpsc::channel();
            let backend = WasapiPlaybackBackend::new(move |e| {
                let _ = tx.send(e);
                uiloop::post(Event::DialogInput);
            })
            .map_err(|e| e.to_string())?;
            self.player = Some(DictaphonePlayer::new(Arc::new(backend)));
            self.events = Some(rx);
        }
        self.player.as_ref().ok_or_else(|| tr("Unavailable").into())
    }
}

impl Drop for EngineBackend {
    fn drop(&mut self) {
        self.stop_playback();
    }
}

impl Backend for EngineBackend {
    fn changed(&mut self) -> bool {
        let now = CHANGES.load(Ordering::Relaxed);
        std::mem::replace(&mut self.seen, now) != now
    }

    fn list(&mut self) -> Vec<Rec> {
        let now = Timestamp::now().unix_secs();
        let (h, m, _, _) = uiloop::local_time();
        let zone = recordings::zone_secs_from_local(now, h, m);
        match self.service.list() {
            Ok(metas) => metas.iter().map(|m| rec(m, zone)).collect(),
            Err(e) => {
                warn!("recordings: {e}");
                Vec::new()
            }
        }
    }

    fn transcript(&mut self, id: &str) -> String {
        match self.service.get(id) {
            Ok((meta, segments)) => transcript_of(&meta, &segments).2,
            Err(e) => {
                warn!("recordings: {e}");
                String::new()
            }
        }
    }

    fn segments(&mut self, id: &str) -> Vec<DraftSegment> {
        let Ok((_, segments)) = self.service.get(id) else { return Vec::new() };
        segments
            .into_iter()
            .map(|s| DraftSegment { track: s.track, start_ms: s.start_ms, end_ms: s.end_ms, text: s.text })
            .collect()
    }

    fn link_chat(&mut self, data_dir: &Path, id: &str) -> io::Result<String> {
        crate::shell::recorder_chat::ensure(data_dir, &self.service, id)
    }

    fn rename(&mut self, id: &str, title: &str) -> Result<(), String> {
        self.service.rename(id, title).map_err(|e| e.to_string())
    }

    fn rename_speaker(&mut self, id: &str, track_id: &str, label: &str) -> Result<(), String> {
        self.service.rename_speaker(id, track_id, label).map_err(|e| e.to_string())
    }

    fn retranscribe(&mut self, id: &str) -> Result<(), String> {
        self.service.retranscribe(id).map_err(|e| e.to_string())
    }

    fn delete_audio(&mut self, id: &str) -> Result<(), String> {
        self.stop_playback();
        self.service.delete_audio(id).map_err(|e| e.to_string())
    }

    fn delete(&mut self, id: &str) -> Result<(), String> {
        self.stop_playback();
        self.service.delete(id).map_err(|e| e.to_string())
    }

    fn load(&mut self, id: &str) -> Result<(), String> {
        let dir = self.dir.clone();
        self.player_mut()?.load(&dir, id).map(drop).map_err(|e| e.to_string())
    }

    fn toggle_play(&mut self) -> Result<(), String> {
        self.player_mut()?.toggle().map(drop).map_err(|e| e.to_string())
    }

    fn seek_ms(&mut self, ms: u64) {
        if let Some(Err(e)) = self.player.as_ref().map(|p| p.seek_ms(ms)) {
            warn!("recordings: seek: {e}");
        }
    }

    fn mute(&mut self, mute: ChannelMute) {
        if let Some(p) = &self.player {
            p.set_mute(mute);
        }
    }

    fn player(&mut self) -> PlayerState {
        let Some(player) = &self.player else { return PlayerState::default() };
        for event in self.events.iter().flat_map(|r| r.try_iter()) {
            // "Stopped" also follows a seek's restart; pause and stop set the state themselves.
            if !matches!(event, PlaybackEvent::Stopped) {
                player.handle_event(player.generation(), event);
            }
        }
        player.state()
    }

    fn stop_playback(&mut self) {
        if let Some(p) = &self.player {
            if p.state().status != PlayerStatus::Stopped {
                p.stop();
            }
        }
    }

    fn cached(&mut self, id: &str, kind: SummaryKind) -> Option<Made> {
        let (meta, segments) = self.service.get(id).ok()?;
        let text = transcript_of(&meta, &segments).2;
        let key = recordings::cache_key(kind, lang_code(), &text);
        recordings::read_cached(&self.dir.join(id), kind, &key)
    }

    fn pending_for(&self, id: &str) -> Option<SummaryKind> {
        self.summaries.pending_for(id)
    }

    fn ask(&mut self, id: &str, kind: SummaryKind, settings: &Settings) {
        if !self.summaries.start(id, kind) {
            return;
        }
        let data = self.service.get(id).map_err(|e| e.to_string());
        let (summaries, factory) = (self.summaries.clone(), self.factory.clone());
        let notices = self.notices.0.clone();
        let (settings, dir, job_id) = (settings.clone(), self.dir.join(id), id.to_string());
        let job = move || {
            let cancel = CancelToken::new();
            let mut warning = String::new();
            let result = data.and_then(|(meta, segments)| {
                make_with(&factory, &settings, &dir, &meta, &segments, kind, &cancel, Desk::global(), &mut warning)
            });
            if result.is_ok() && !warning.is_empty() {
                let _ = notices.send(warning);
            }
            summaries.finish(Answer { id: job_id, kind, result });
            uiloop::post(Event::DialogInput);
        };
        if let Err(e) = std::thread::Builder::new().name("echo-summary".into()).spawn(job) {
            warn!("recordings: {e}");
            self.summaries.finish(Answer { id: id.to_string(), kind, result: Err(e.to_string()) });
        }
    }

    fn answer(&mut self) -> Option<Answer> {
        self.summaries.take_ready()
    }

    fn export(&mut self, title: &str, markdown: String) {
        let (tx, title) = (self.notices.0.clone(), title.to_string());
        let job = move || {
            let name = recordings::file_name(&title);
            let filters = [(tr("Word document"), "docx"), (tr("Text"), "txt"), (tr("Markdown"), "md")];
            let Some(path) = save_dialog::pick_save_path(&name, &filters) else { return };
            let message = match std::fs::write(&path, export_bytes(&path, &title, markdown)) {
                Ok(()) => format!("{} {}", tr("Saved:"), path.display()),
                Err(e) => e.to_string(),
            };
            let _ = tx.send(message);
            uiloop::post(Event::DialogInput);
        };
        if let Err(e) = std::thread::Builder::new().name("echo-export".into()).spawn(job) {
            warn!("recordings: {e}");
        }
    }

    fn notice(&mut self) -> Option<String> {
        self.notices.1.try_recv().ok()
    }

    fn import_old(&mut self) {
        let tx = self.imports.0.clone();
        let service = self.service.clone();
        let old_dir = self.old_dir.clone();
        let job = move || {
            let res = match old_dir {
                Some(dir) => service
                    .import_from(&dir)
                    .map(|r| {
                        ImportCounts::from_counts(r.imported.len(), r.skipped_existing.len(), r.skipped_invalid.len())
                    })
                    .map_err(|e| e.to_string()),
                None => Ok(ImportCounts::default()),
            };
            let _ = tx.send(res);
            uiloop::post(Event::DialogInput);
        };
        if let Err(e) = std::thread::Builder::new().name("echo-rec-import".into()).spawn(job) {
            warn!("recordings: import: {e}");
            let _ = self.imports.0.send(Err(e.to_string()));
        }
    }

    fn import_result(&mut self) -> Option<Result<ImportCounts, String>> {
        self.imports.1.try_recv().ok()
    }

    fn cleanup(&mut self, days: i32) {
        if let Err(e) = self.service.cleanup_audio(days) {
            warn!("recordings: cleanup: {e}");
        }
    }
}

/// The file's content by its extension; Word when it is none of ours.
pub(super) fn export_bytes(path: &std::path::Path, title: &str, markdown: String) -> Vec<u8> {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("md") => markdown.into_bytes(),
        Some("txt") => echo_docs::export_txt(&markdown).into_bytes(),
        _ => echo_docs::export_docx(title, &markdown, Timestamp::now().unix_secs()),
    }
}

/// Cached answer, or ask the chat's provider chain. Runs on a worker thread.
#[cfg(test)]
pub(super) fn make(
    factory: &Factory,
    settings: &Settings,
    dir: &std::path::Path,
    meta: &Meta,
    segments: &[Segment],
    kind: SummaryKind,
    cancel: &CancelToken,
) -> Result<String, String> {
    make_with(factory, settings, dir, meta, segments, kind, cancel, Desk::global(), &mut String::new()).map(|m| m.text)
}

/// As `make`; `desk` takes the preview, `warning` gets the anonymizer's one.
#[allow(clippy::too_many_arguments)]
pub(crate) fn make_with(
    factory: &Factory,
    settings: &Settings,
    dir: &std::path::Path,
    meta: &Meta,
    segments: &[Segment],
    kind: SummaryKind,
    cancel: &CancelToken,
    desk: Arc<Desk>,
    warning: &mut String,
) -> Result<Made, String> {
    let (mut tm, mut segments, text) = transcript_of(meta, segments);
    if text.is_empty() {
        return Err(tr("There is no transcript yet.").into());
    }
    let key = recordings::cache_key(kind, lang_code(), &text);
    if let Some(cached) = recordings::read_cached(dir, kind, &key).filter(|m| !recordings::needs_remake(settings, m)) {
        return Ok(cached);
    }
    let lang = i18n::language();
    let masker = Masker::for_recording(settings, dir, desk);
    // From here on the chain knows only the switch of the recordings: a cloud fallback of a
    // local model masks by it too.
    let anonymize = recordings::anonymize(settings);
    let mut chain_settings = Settings { privacy_anonymize: anonymize, ..settings.clone() };
    let mut map = None;
    if anonymize && echo_core::privacy::cloud_provider(&settings.ai_provider) {
        // The whole transcript is masked and reviewed once; what follows is built from it.
        // One line per utterance, so no entity spans two of them.
        let lines: Vec<String> =
            segments.iter().map(|s| format_transcript_for_lang(&tm, std::slice::from_ref(s), lang)).collect();
        let task = match kind {
            SummaryKind::Summary => tr("Summary"),
            SummaryKind::Spec => tr("Technical specification"),
        };
        let found = masker.recording(&lines.join("\n"), task, &[], cancel).map_err(|e| e.message())?;
        for segment in &mut segments {
            segment.text = found.apply(&segment.text);
        }
        for track in &mut tm.tracks {
            track.label = found.apply(&track.label);
        }
        warning.clone_from(&found.warning);
        chain_settings.privacy_anonymize = false;
        map = Some(found);
    }
    let generator = LlmSummaryGenerator::new(one_shot_client(factory, &chain_settings, &masker)?, lang);
    let request = RecordingPromptRequest {
        dir,
        meta: &tm,
        segments: &segments,
        question_or_task: kind.task(),
        provider: &settings.ai_provider,
        lang,
    };
    let (prompt, _) = prepare_recording_prompt(&request, Some(&generator), cancel).map_err(|e| e.to_string())?;
    let mut answer = generator.generate(&prompt, cancel).map_err(|e| e.to_string())?;
    if answer.trim().is_empty() {
        return Err(tr("The model returned an empty answer.").into());
    }
    let source = if map.is_some() || masker.answered() {
        Source::Anonymized
    } else if anonymize || !recordings::may_reach_cloud(settings) {
        Source::Local
    } else {
        Source::Plain
    };
    if let Some(map) = map.filter(|_| settings.privacy_restore_names) {
        answer = map.restore(&answer);
    }
    let made = Made { text: answer, source };
    if let Err(e) = recordings::write_cached(dir, kind, &key, &made) {
        warn!("recordings: cache: {e}");
    }
    Ok(made)
}
