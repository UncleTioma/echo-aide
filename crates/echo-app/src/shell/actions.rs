//! State behind the action widgets: timers, the media worker, the dictaphone service and
//! what their clicks do. Owned by the loop thread; nothing here ticks by itself.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use echo_core::alias_form::is_protected_workflow;
use echo_core::bar_actions::{self as core, RecorderChip};
use echo_core::commands::timers::{PomodoroSettings, TimerEvent, TimerNotice, TimerState};
use echo_core::i18n::tr;
use echo_core::music_player::Absence;
use echo_core::projects::AliasStore;
use echo_core::recordings::{live_draft_allowed, recent_draft_lines, recorder_message_due, DraftSegment};
use echo_core::settings::Settings;
use echo_core::voice::migrate_microphone;
use echo_core::workflows::WorkflowAlias;
use echo_motion::bar::BarMotionPrefs;
use echo_platform::icons::{IconBitmap, IconService, IconSource};
use echo_platform::media::{MediaWorker, NowPlaying};
use echo_platform::uiloop::{post, Dialog, Event};
use echo_platform::{bar_buttons, info, warn};
use echo_ui::ImageId;
use echo_voice::dictaphone::{DictaphoneConfig, DictaphoneService, RecentRecording};
use echo_voice::recorder::{RecorderEvent, StartOptions, Status};

use super::actions_view::{
    ActionMsg, ActionsData, AliasButton, MusicView, RecentRecordingView, RecorderView, TimerView, TranscribingView,
};
use super::alias_worker::{self, AliasHost};
use super::recorder_chat;
use super::recordings::CHANGES;

/// Image ids from here up belong to this module; app icons stay below.
pub const FIRST_IMAGE: u32 = 0x8000_0000;
const TIMERS_FILE: &str = "timers.json";

/// What the screen has to do after a click.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Nothing,
    ClosePanel,
    OpenAliases,
    /// Bring the player's window up.
    ActivatePlayer,
    /// Open the chat on this recording.
    OpenRecordingChat(String),
}

/// A line for the pill when a timer or phase ends.
pub struct Notice(pub String);

use super::widgets::TimerRequest;

#[derive(Clone, Debug, PartialEq, Eq)]
struct MusicClock {
    app_id: String,
    title: String,
    artist: String,
    playing: bool,
    position_ms: u64,
    duration_ms: u64,
    synced_at: Instant,
}

pub struct Actions {
    dir: PathBuf,
    timers: TimerState,
    media: Option<MediaWorker>,
    hub_media_owned: bool,
    music: Option<MusicClock>,
    /// Since when the track's session is gone; its card stays for a moment.
    absence: Absence,
    /// The place the progress line is being dragged to.
    seeking: Option<u64>,
    pub player: String,
    recorder: Option<Arc<DictaphoneService>>,
    /// Shared with voice mode, which keeps quiet while the dictaphone records.
    recording: echo_voice::recorder::RecordingActivity,
    recorder_done: Option<Instant>,
    was_transcribing: bool,
    was_recording: bool,
    /// The notice about recording other people was given, in this run or before.
    consent_shown: bool,
    consent_due: bool,
    /// "What to record" picked in the open popup; the setting applies otherwise.
    source: Option<bool>,
    recent: Vec<RecentRecordingView>,
    recent_requested: bool,
    /// Lists read by worker threads.
    recent_rx: (Sender<Vec<RecentRecordingView>>, Receiver<Vec<RecentRecordingView>>),
    recorder_error: Option<String>,
    /// What the recorder's threads want the user to know.
    recorder_messages: (Sender<String>, Receiver<String>),
    settings: Settings,
    alias_host: AliasHost,
    next_image: u32,
    toasts: Vec<TimerNotice>,
}

const RECENT_COUNT: usize = 3;

fn recent_view(item: RecentRecording) -> RecentRecordingView {
    // Old Echo pads the minutes: 04:05, 1:02:03 as 01:02:03.
    let s = item.duration_ms.max(0) / 1000;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    let duration = if h > 0 { format!("{h:02}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") };
    RecentRecordingView { id: item.id, title: item.title, duration, status: item.status }
}

fn open_recording(id: Option<&String>) -> Effect {
    id.filter(|id| !id.is_empty()).map_or(Effect::Nothing, |id| Effect::OpenRecordingChat(id.clone()))
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn image_of(bitmap: &IconBitmap) -> echo_gfx::Image {
    echo_gfx::Image::from_pbgra(bitmap.width, bitmap.height, bitmap.bgra.clone())
}

pub type Images = HashMap<ImageId, echo_gfx::Image>;

impl Actions {
    /// Loads the saved timers and fills `data`. Timers that ran out while Echo was closed
    /// come back as notices.
    pub fn new(
        dir: &Path,
        settings: &Settings,
        data: &mut ActionsData,
        images: &mut Images,
        icon_px: u32,
    ) -> (Actions, Vec<Notice>) {
        let mut notices = Vec::new();
        let timers = match std::fs::read_to_string(dir.join(TIMERS_FILE)) {
            Ok(json) => match TimerState::restore(&json, now_ms()) {
                Ok((state, missed)) => {
                    notices.extend(missed.into_iter().map(|t| Notice(TimerEvent::Finished(t).notice().pill)));
                    state
                }
                Err(e) => {
                    warn!("timers: {e}");
                    let _ = std::fs::rename(dir.join(TIMERS_FILE), dir.join("timers.json.broken"));
                    TimerState::new()
                }
            },
            Err(_) => TimerState::new(),
        };
        let items = core::action_items(&settings.bar_layout);
        let media = items
            .iter()
            .any(|i| i.kind == core::ActionKind::Music)
            .then(|| MediaWorker::start(|| post(Event::WorkerReady)).map_err(|e| warn!("media worker: {e}")).ok())
            .flatten();
        let mut actions = Actions {
            dir: dir.to_owned(),
            timers,
            media,
            hub_media_owned: false,
            music: None,
            absence: Absence::default(),
            seeking: None,
            player: String::new(),
            recorder: None,
            recording: Default::default(),
            recorder_done: None,
            was_transcribing: false,
            was_recording: false,
            consent_shown: settings.recorder_consent_shown,
            consent_due: false,
            source: None,
            recent: Vec::new(),
            recent_requested: false,
            recent_rx: channel(),
            recorder_error: None,
            recorder_messages: channel(),
            settings: settings.clone(),
            alias_host: AliasHost::default(),
            next_image: FIRST_IMAGE,
            toasts: Vec::new(),
        };
        data.items = items;
        data.motion = motion_prefs(settings);
        actions.load_shortcuts(data, images, icon_px);
        actions.load_aliases(data, images);
        actions.refresh(data);
        if !notices.is_empty() {
            actions.save();
        }
        (actions, notices)
    }

    pub fn set_settings(&mut self, settings: &Settings) {
        let prev = &self.settings;
        let mic_changed =
            settings.input_device != prev.input_device || settings.input_device_id != prev.input_device_id;
        let stt_changed = settings.stt_engine != prev.stt_engine
            || settings.stt_language != prev.stt_language
            || settings.language != prev.language
            || settings.voice_dir != prev.voice_dir
            || settings.recorder_live != prev.recorder_live
            || settings.recorder_max_minutes != prev.recorder_max_minutes;
        if mic_changed {
            self.recorder_error = None;
            if let Some(svc) = &self.recorder {
                svc.set_mic_device((!settings.input_device.is_empty()).then(|| settings.input_device.clone()));
            }
        }
        if stt_changed {
            if let Some(svc) = &self.recorder {
                configure_dictaphone(svc, &self.dir, settings);
            }
        }
        self.consent_shown |= settings.recorder_consent_shown;
        self.settings = settings.clone();
    }

    /// The bar layout changed.
    pub fn apply(&mut self, settings: &Settings, data: &mut ActionsData, images: &mut Images, icon_px: u32) {
        self.set_settings(settings);
        data.items = core::action_items(&settings.bar_layout);
        data.motion = motion_prefs(settings);
        let music = data.items.iter().any(|i| i.kind == core::ActionKind::Music);
        if music {
            self.hub_media_owned = false;
        }
        if music && self.media.is_none() {
            self.media = MediaWorker::start(|| post(Event::WorkerReady)).map_err(|e| warn!("media worker: {e}")).ok();
        } else if !music {
            self.media = None;
            self.music = None;
            self.absence.end();
            data.music = None;
        }
        self.load_shortcuts(data, images, icon_px);
        self.load_aliases(data, images);
        self.refresh(data);
    }

    fn image(&mut self, images: &mut Images, image: echo_gfx::Image) -> ImageId {
        let id = ImageId(self.next_image);
        self.next_image = self.next_image.wrapping_add(1).max(FIRST_IMAGE);
        images.insert(id, image);
        id
    }

    fn load_shortcuts(&mut self, data: &mut ActionsData, images: &mut Images, icon_px: u32) {
        for (_, icon) in &data.shortcuts {
            icon.inspect(|id| {
                images.remove(id);
            });
        }
        // Read once per layout change; the icon service caches on disk.
        let icons = IconService::new(&self.dir, 512 * 1024);
        data.shortcuts = core::shortcuts(&self.settings.bar_layout)
            .into_iter()
            .map(|s| {
                let icon = icons.get(&IconSource::from_target(&s.path), icon_px, true);
                let id = icon.map(|b| self.image(images, image_of(&b)));
                (s, id)
            })
            .collect();
    }

    /// A hub-only subscription ends when its card leaves the screen.
    pub fn hub_media(&mut self, visible: bool, _data: &mut ActionsData) {
        if visible && self.media.is_none() {
            self.ensure_media();
            self.hub_media_owned = self.media.is_some();
        } else if !visible && self.hub_media_owned {
            self.media = None;
            self.absence.end();
            self.hub_media_owned = false;
        }
    }

    pub fn ensure_media(&mut self) {
        self.hub_media_owned = false;
        if self.media.is_none() {
            self.media = MediaWorker::start(|| post(Event::WorkerReady)).map_err(|e| warn!("media worker: {e}")).ok();
        }
    }

    pub fn load_aliases(&mut self, data: &mut ActionsData, images: &mut Images) {
        let list = alias_worker::load_all_workflows(&self.dir);
        AliasHost::sync_custom_icons(&list, &mut data.aliases_panel, images, &mut self.next_image, FIRST_IMAGE);
        data.aliases = list.iter().map(alias_button).collect();
        data.aliases_panel.set_workflows(list);
        data.confirm = None;
    }

    /// A file dialog, a test run or a save belongs to the aliases popup.
    pub fn aliases_busy(data: &ActionsData) -> bool {
        data.aliases_panel.is_busy()
    }

    pub fn take_workflow_notices(&mut self) -> Vec<Notice> {
        self.alias_host.take_notices().into_iter().map(Notice).collect()
    }

    pub fn apply_alias_effects(&mut self, data: &mut ActionsData, images: &mut Images) -> Effect {
        let effects = data.aliases_panel.take_effects();
        if effects.is_empty() {
            return Effect::Nothing;
        }
        let mut close = false;
        let mut reloaded = None;
        self.alias_host.dispatch(&self.dir, effects, &mut data.aliases_panel, &mut close, &mut reloaded);
        if let Some(list) = reloaded {
            AliasHost::sync_custom_icons(&list, &mut data.aliases_panel, images, &mut self.next_image, FIRST_IMAGE);
            data.aliases = list.iter().map(alias_button).collect();
            data.confirm = None;
        }
        if close {
            Effect::ClosePanel
        } else {
            Effect::Nothing
        }
    }

    /// Takes what the media and recorder threads produced. True if the picture changed.
    pub fn receive(&mut self, data: &mut ActionsData, images: &mut Images) -> bool {
        let latest = self.media.as_ref().and_then(|m| m.rx.try_iter().last());
        let mut changed = false;
        if let Some(now) = latest {
            changed |= self.media_changed(data, images, now, Instant::now());
        }
        changed |= self.alias_host.poll(&mut data.aliases_panel);
        let before =
            (data.timer.clone(), data.recorder, data.recorder_view.clone(), data.music.as_ref().map(|m| m.progress));
        self.refresh(data);
        changed
            || before
                != (
                    data.timer.clone(),
                    data.recorder,
                    data.recorder_view.clone(),
                    data.music.as_ref().map(|m| m.progress),
                )
    }

    /// A track shows at once; its end waits, as players drop the session between tracks.
    fn media_changed(
        &mut self,
        data: &mut ActionsData,
        images: &mut Images,
        playing: Option<NowPlaying>,
        now: Instant,
    ) -> bool {
        if playing.is_none() {
            if data.music.is_some() {
                self.absence.begin(now);
            }
            return false;
        }
        self.absence.end();
        self.set_music(data, images, playing);
        true
    }

    /// Takes the card of a track that has been gone long enough. True if it did.
    pub fn settle_music(&mut self, data: &mut ActionsData, images: &mut Images, now: Instant) -> bool {
        let over = self.absence.over(now);
        if over {
            self.set_music(data, images, None);
        }
        over
    }

    fn current_music_progress(&self) -> Option<f32> {
        let m = self.music.as_ref()?;
        if let Some(at) = self.seeking {
            return core::media_progress(at, m.duration_ms, false, 0);
        }
        let elapsed = m.synced_at.elapsed().as_millis() as u64;
        core::media_progress_stepped(m.position_ms, m.duration_ms, m.playing, elapsed)
    }

    fn set_music(&mut self, data: &mut ActionsData, images: &mut Images, now: Option<NowPlaying>) {
        if let Some(old) = data.music.as_ref().and_then(|m| m.cover) {
            images.remove(&old);
        }
        data.music = now.map(|n| {
            self.player = n.state.app_id.clone();
            let same_clock = self.music.as_ref().is_some_and(|c| {
                c.playing
                    && n.state.playing
                    && c.app_id == n.state.app_id
                    && c.title == n.state.title
                    && c.artist == n.state.artist
                    && Some(c.position_ms) == n.state.position_ms
                    && Some(c.duration_ms) == n.state.duration_ms
                    && c.synced_at.elapsed() < Duration::from_secs(2)
            });
            if !same_clock {
                self.music =
                    n.state.position_ms.zip(n.state.duration_ms).map(|(position_ms, duration_ms)| MusicClock {
                        app_id: n.state.app_id.clone(),
                        title: n.state.title.clone(),
                        artist: n.state.artist.clone(),
                        playing: n.state.playing,
                        position_ms,
                        duration_ms,
                        synced_at: Instant::now(),
                    });
            }
            let cover = (!n.cover.is_empty())
                .then(|| echo_gfx::Image::decode(&n.cover, Some(64)).ok())
                .flatten()
                .map(|image| self.image(images, image));
            let progress = self.current_music_progress().or_else(|| n.state.progress.map(|p| f32::from(p) / 1000.0));
            MusicView {
                title: n.state.title,
                artist: n.state.artist,
                playing: n.state.playing,
                can_play_pause: n.state.can_play_pause,
                can_prev: n.state.can_prev,
                can_next: n.state.can_next,
                cover,
                progress,
                duration_ms: n.state.duration_ms.unwrap_or(0),
                can_seek: n.state.can_seek,
            }
        });
        if data.music.is_none() {
            self.music = None;
            self.player.clear();
        }
    }

    /// Recomputes the texts of the timer and recorder.
    pub fn refresh(&mut self, data: &mut ActionsData) {
        let now = now_ms();
        let variant =
            data.items.iter().find(|i| i.kind == core::ActionKind::Timer).map_or("pomodoro", |i| i.variant.as_str());
        let status = self.timers.pomodoro_status(now);
        data.timer = TimerView {
            chip: core::chip_text(&self.timers, variant, now),
            pomodoro: status.map(|mut s| {
                // Whole seconds, so an unchanged second does not look like a change.
                s.remaining_ms = (s.remaining_ms + 999) / 1000 * 1000;
                s
            }),
            pomodoro_time: status.map_or_else(String::new, |s| core::countdown(s.remaining_ms)),
            completed: self.timers.pomodoro().map_or(0, |p| p.completed),
            long_break_every: PomodoroSettings::default().long_break_every,
            auto_advance: self.timers.auto_advance(),
            timers: self
                .timers
                .timers()
                .iter()
                .map(|t| {
                    let name = if t.title.is_empty() { tr("Timer").to_string() } else { t.title.clone() };
                    (name, core::countdown(t.expires_ms - now))
                })
                .collect(),
        };
        data.recorder = self.recorder_chip();
        data.recorder_view = self.recorder_view();
        if let Some(m) = &mut data.music {
            if let Some(p) = self.current_music_progress() {
                m.progress = Some(p);
            }
        }
    }

    /// The recorder popup opened: as old Echo, the source starts from the setting again.
    pub fn recorder_opened(&mut self, data: &mut ActionsData) {
        self.source = None;
        self.recorder_error = None;
        self.recorder();
        self.request_recent();
        self.refresh(data);
    }

    pub fn hub_recorder(&mut self, visible: bool, data: &mut ActionsData) {
        if !visible {
            self.recent_requested = false;
            return;
        }
        if visible && !self.recent_requested {
            self.request_recent();
        }
        if visible {
            data.recorder_view = self.recorder_view();
        }
    }

    /// Reads the recent recordings off the UI thread.
    fn request_recent(&mut self) {
        self.recent_requested = true;
        let dir = self.dir.join("recordings");
        let tx = self.recent_rx.0.clone();
        let spawned = std::thread::Builder::new().name("echo-dict-recent".into()).spawn(move || {
            match echo_voice::dictaphone::list_recent_recordings(&dir, RECENT_COUNT) {
                Ok(list) => {
                    let _ = tx.send(list.into_iter().map(recent_view).collect());
                    post(Event::WorkerReady);
                }
                Err(e) => warn!("recordings: {e}"),
            }
        });
        if let Err(e) = spawned {
            self.recent_requested = false;
            warn!("recordings: {e}");
        }
    }

    fn system_audio(&self) -> bool {
        self.source.unwrap_or(self.settings.recorder_system_audio)
    }

    fn recorder_view(&mut self) -> RecorderView {
        if let Some(list) = self.recent_rx.1.try_iter().last() {
            self.recent = list;
        }
        let mut rv = RecorderView {
            system_audio: self.system_audio(),
            error: self.recorder_error.clone(),
            recent: self.recent.clone(),
            ..RecorderView::default()
        };
        let Some(service) = &self.recorder else { return rv };
        let state = service.state();
        if !matches!(state.status, Status::Recording | Status::Paused) {
            rv.transcribing = service.bar_snapshot().0.map(|meta| TranscribingView {
                percent: core::percent(meta.progress),
                id: meta.id,
                title: meta.title,
            });
            return rv;
        }
        rv.active_id = state.id.clone();
        rv.live_lagging = state.live_lagging;
        rv.mic_quiet = state.mic_quiet;
        rv.mic_level = (state.mic_level * 100.0).round() / 100.0;
        rv.system_level = (state.system_level * 100.0).round() / 100.0;
        rv.notes = state.notes;
        if let (_, Some(tracks)) = service.bar_snapshot() {
            rv.system_audio = tracks.iter().any(|t| t.id == "system" && t.available);
        }
        let draft: Vec<DraftSegment> = state
            .last_lines
            .into_iter()
            .map(|s| DraftSegment { track: s.track, start_ms: s.start_ms, end_ms: s.end_ms, text: s.text })
            .collect();
        rv.draft_lines = recent_draft_lines(&draft, &[], 2);
        rv
    }

    fn recorder_chip(&mut self) -> RecorderChip {
        let Some(service) = &self.recorder else { return RecorderChip::Idle };
        let state = service.state();
        let secs = (state.elapsed_ms / 1000).max(0) as u64;
        let final_job = service.bar_snapshot().0;
        let recording = matches!(state.status, Status::Recording | Status::Paused);
        // A stopped or a transcribed recording changes the recent list.
        let stopped = self.follow_recording(recording);
        let finished = std::mem::replace(&mut self.was_transcribing, final_job.is_some()) && final_job.is_none();
        if stopped || finished {
            self.request_recent();
        }
        if finished {
            self.recorder_done = Some(Instant::now() + core::RECORDER_DONE_FOR);
        }
        match state.status {
            Status::Recording => return RecorderChip::Recording { secs },
            Status::Paused => return RecorderChip::Paused { secs },
            _ => {}
        }
        if let Some(meta) = final_job {
            return RecorderChip::Transcribing { percent: core::percent(meta.progress) };
        }
        match self.recorder_done {
            Some(until) if Instant::now() < until => RecorderChip::Done,
            _ => {
                self.recorder_done = None;
                RecorderChip::Idle
            }
        }
    }

    /// Whether a recording has just ended. However the first one was started, the notice follows it:
    /// nothing waits for an answer.
    fn follow_recording(&mut self, recording: bool) -> bool {
        let was = std::mem::replace(&mut self.was_recording, recording);
        if recording && !std::mem::replace(&mut self.consent_shown, true) {
            self.consent_due = true;
            if let Err(e) = echo_core::settings_store::update(&self.dir, |s| s.recorder_consent_shown = true) {
                warn!("cannot save the recording notice: {e}");
            }
        }
        was && !recording
    }

    /// "A recording is running", shared with voice mode.
    pub fn recording_activity(&self) -> echo_voice::recorder::RecordingActivity {
        self.recording.clone()
    }

    /// The one dictaphone service, for the recordings window and the call watcher.
    pub fn recorder_handle(&mut self) -> Arc<DictaphoneService> {
        self.recorder();
        self.recorder.clone().expect("created above")
    }

    /// Old settings hold a position in the device list; keep the endpoint id instead.
    fn migrate_mic_index(&mut self) {
        if self.settings.input_device_id < 0 {
            return;
        }
        let ids: Vec<String> = super::services::microphones().into_iter().map(|(id, _)| id).collect();
        if migrate_microphone(&mut self.settings, &ids) {
            let saved = echo_core::settings_store::update(&self.dir, |s| {
                migrate_microphone(s, &ids);
            });
            if let Err(e) = saved {
                warn!("microphone setting: {e}");
            }
        }
    }

    fn recorder(&mut self) -> &DictaphoneService {
        if self.recorder.is_none() {
            self.migrate_mic_index();
            let dir = self.dir.join("recordings");
            let mic_device = (!self.settings.input_device.is_empty()).then(|| self.settings.input_device.clone());
            let mut config = DictaphoneConfig::with_wasapi(dir, mic_device);
            // Level updates come many times a second; the recordings window only needs to hear
            // about status changes, segments, lag, and notes.
            let last = std::sync::Mutex::new(None);
            config.recorder.emit = Some(Arc::new(move |event| {
                let changed = match &event {
                    RecorderEvent::State(s) => {
                        let now = Some((s.status, s.id.clone(), s.live_lagging, s.mic_quiet, s.notes.len()));
                        let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
                        std::mem::replace(&mut *last, now.clone()) != now
                    }
                    _ => true,
                };
                if changed {
                    CHANGES.fetch_add(1, Ordering::Relaxed);
                }
                post(Event::WorkerReady);
            }));
            let messages = self.recorder_messages.0.clone();
            config.recorder.notify = Some(Arc::new(move |text| {
                let _ = messages.send(text.to_string());
                post(Event::WorkerReady);
            }));
            // A chat opened on a recording gets the final transcript when it is ready.
            let chats = self.dir.clone();
            config.recorder.update_chat = Some(Arc::new(move |meta, segments| {
                if let Err(e) = recorder_chat::update(&chats, meta, segments) {
                    warn!("recording chat: {e}");
                }
            }));
            let service = DictaphoneService::new(config);
            // Mirror the dictaphone's own activity into the handle voice mode watches.
            let shared = self.recording.clone();
            let held = std::sync::Mutex::new(None);
            service.recording_activity().subscribe(move |on| {
                *held.lock().unwrap_or_else(|e| e.into_inner()) = on.then(|| shared.begin());
            });
            configure_dictaphone(&service, &self.dir, &self.settings);
            match service.recover() {
                Ok(recovered) if !recovered.is_empty() => {
                    info!("recordings: recovered {} interrupted recording(s)", recovered.len());
                }
                Ok(_) => {}
                Err(e) => warn!("recordings: recover: {e}"),
            }
            self.recorder = Some(Arc::new(service));
        }
        self.recorder.as_ref().expect("created above")
    }

    /// A timer set or cancelled from an answer widget.
    pub fn widget_timer(&mut self, request: TimerRequest, data: &mut ActionsData) {
        match request {
            TimerRequest::Start { total_sec, title, is_remind, created_ms } => {
                self.timers.create_timer(created_ms, Duration::from_secs(total_sec), &title, is_remind);
            }
            TimerRequest::Cancel { ends_ms } => {
                let id = self.timers.timers().iter().find(|t| t.expires_ms == ends_ms).map(|t| t.id.clone());
                if let Some(id) = id {
                    self.timers.cancel_timer(&id);
                }
            }
        }
        self.save();
        self.refresh(data);
    }

    pub fn take_toasts(&mut self) -> Vec<TimerNotice> {
        std::mem::take(&mut self.toasts)
    }

    /// Fires what is due. Returns the notices and whether anything changed.
    /// `chat_open`: the user sees the chat, which shows a finished transcript itself.
    pub fn tick(&mut self, data: &mut ActionsData, chat_open: bool) -> (Vec<Notice>, bool) {
        let events = self.timers.tick(now_ms());
        let mut notices = Vec::with_capacity(events.len());
        for e in &events {
            let notice = e.notice();
            notices.push(Notice(notice.pill.clone()));
            self.toasts.push(notice);
        }
        for text in self.recorder_messages.1.try_iter().filter(|t| recorder_message_due(t, chat_open)) {
            notices.push(Notice(text.clone()));
            self.toasts.push(TimerNotice {
                pill: text.clone(),
                title: tr("Recorder").into(),
                body: text,
                is_remind: false,
            });
        }
        if !events.is_empty() {
            self.save();
        }
        let before = (data.timer.clone(), data.recorder, data.music.as_ref().map(|m| m.progress));
        self.refresh(data);
        let changed = before != (data.timer.clone(), data.recorder, data.music.as_ref().map(|m| m.progress));
        if std::mem::take(&mut self.consent_due) {
            let body = tr("Record conversations only with participants' knowledge").to_string();
            notices.push(Notice(body.clone()));
            self.toasts.push(TimerNotice { pill: body.clone(), title: tr("Recorder").into(), body, is_remind: false });
        }
        (notices, changed)
    }

    /// When to wake next; `None` while nothing runs.
    /// `progress`: a progress line is on screen, so the track is followed each second.
    pub fn next_wake(&self, visible: bool, progress: bool) -> Option<Duration> {
        let mut wake = core::next_wake(&self.timers, now_ms(), visible);
        let mut sooner = |d: Duration| wake = Some(wake.map_or(d, |w| w.min(d)));
        if let Some(d) = self.absence.wait(Instant::now()) {
            sooner(d);
        }
        if visible {
            if self.recorder.as_ref().is_some_and(|r| r.state().status == Status::Recording) {
                sooner(Duration::from_secs(1));
            }
            if let Some(until) = self.recorder_done {
                sooner(until.saturating_duration_since(Instant::now()) + Duration::from_millis(5));
            }
            if let Some(m) = self.music.as_ref().filter(|_| progress) {
                let elapsed = m.synced_at.elapsed().as_millis() as u64;
                if let Some(d) = core::next_media_wake(m.playing, visible, m.duration_ms, m.position_ms, elapsed) {
                    sooner(d);
                }
            }
            if let Some(d) = self.alias_host.next_wake() {
                sooner(d);
            }
        }
        wake
    }

    /// The pill shows the soonest countdown.
    pub fn pill_timer(&self, since_start: Duration) -> Option<echo_core::pill::Timer> {
        use echo_core::commands::timers::Phase;
        use echo_core::pill::PomodoroPhase;
        let now = now_ms();
        let timer = self.timers.timers().first().map(|t| (t.expires_ms - now, None));
        let pomodoro = self.timers.pomodoro_status(now).filter(|p| !p.paused).map(|p| {
            let phase = if p.phase == Phase::Work { PomodoroPhase::Focus } else { PomodoroPhase::Break };
            (p.remaining_ms, Some(phase))
        });
        let (left, phase) = [timer, pomodoro].into_iter().flatten().min_by_key(|t| t.0)?;
        // The pill cuts to whole seconds; round up like the chip does.
        let ends_at = since_start + Duration::from_millis(left.max(0) as u64 + 999);
        Some(echo_core::pill::Timer { ends_at, phase })
    }

    pub fn click(&mut self, action: ActionMsg, data: &mut ActionsData) -> Effect {
        let now = now_ms();
        let mut effect = Effect::Nothing;
        match action {
            ActionMsg::Start => {
                bar_buttons::toggle_start();
                effect = Effect::ClosePanel;
            }
            ActionMsg::Terminal => {
                if !bar_buttons::open_terminal() {
                    warn!("cannot open a terminal");
                }
            }
            ActionMsg::SeekLine(_) => {}
            ActionMsg::SeekPreview(at) => {
                self.seeking = Some(at);
                let progress = self.current_music_progress();
                if let Some(m) = &mut data.music {
                    m.progress = progress.or(m.progress);
                }
            }
            ActionMsg::Media(command) => {
                if let core::MediaCommand::Seek(at) = command {
                    // Shown at once; the player's own event confirms it.
                    self.seeking = None;
                    if let Some(clock) = &mut self.music {
                        (clock.position_ms, clock.synced_at) = (at, Instant::now());
                    }
                    let progress = self.current_music_progress();
                    if let Some(m) = &mut data.music {
                        m.progress = progress.or(m.progress);
                    }
                }
                if let Some(media) = &self.media {
                    media.command(command);
                }
            }
            ActionMsg::ActivatePlayer => effect = Effect::ActivatePlayer,
            ActionMsg::Shortcut(i) => {
                if let Some((s, _)) = data.shortcuts.get(i) {
                    if let Err(e) = echo_platform::launcher::open(&s.path, "", None, false) {
                        warn!("shortcut: {e}");
                    }
                }
            }
            ActionMsg::RunAlias(i) => return self.run_alias(i, data),
            ActionMsg::AliasInside => {}
            ActionMsg::PhaseStart(phase) => {
                self.timers.pomodoro_start_phase(now, phase, PomodoroSettings::default());
            }
            ActionMsg::PomodoroPause => {
                if self.timers.pomodoro_status(now).is_some_and(|p| p.paused) {
                    self.timers.pomodoro_resume(now);
                } else {
                    self.timers.pomodoro_pause(now);
                }
            }
            ActionMsg::PomodoroSkip => {
                self.timers.pomodoro_skip(now);
            }
            ActionMsg::PomodoroStop => self.timers.pomodoro_stop(),
            ActionMsg::AutoAdvance => {
                let on = self.timers.auto_advance();
                self.timers.set_auto_advance(!on);
            }
            ActionMsg::Countdown(minutes) => {
                let title = format!("{minutes} {}", tr("min"));
                self.timers.create_timer(now, Duration::from_secs(u64::from(minutes) * 60), &title, false);
            }
            ActionMsg::CustomTimer(secs) => {
                self.timers.create_timer(now, Duration::from_secs(secs.max(1)), "", false);
            }
            ActionMsg::CancelTimer(i) => {
                if let Some(id) = self.timers.timers().get(i).map(|t| t.id.clone()) {
                    self.timers.cancel_timer(&id);
                }
            }
            ActionMsg::Stopwatch => {
                let next = if self.timers.stopwatch().running { "pause" } else { "start" };
                self.timers.stopwatch_action(now, next);
            }
            ActionMsg::Recordings => {
                post(Event::OpenDialog(Dialog::Recordings));
                effect = Effect::ClosePanel;
            }
            ActionMsg::SetSystemAudio(on) => {
                if !self.recorder.as_ref().is_some_and(|r| r.state().status != Status::None) {
                    self.source = Some(on);
                    self.recorder_error = None;
                }
            }
            ActionMsg::OpenActiveRecording => {
                effect = open_recording(Some(&data.recorder_view.active_id));
            }
            ActionMsg::OpenTranscribingRecording => {
                effect = open_recording(data.recorder_view.transcribing.as_ref().map(|t| &t.id));
            }
            ActionMsg::OpenRecent(i) => {
                effect = open_recording(data.recorder_view.recent.get(i).map(|r| &r.id));
            }
            ActionMsg::RecordStart => {
                let options =
                    StartOptions { system_audio: self.system_audio(), source: "bar".into(), call_app: String::new() };
                self.recorder_done = None;
                self.recorder_error = None;
                self.recorder();
                if let Some(service) = &self.recorder {
                    // As old Echo did: a model downloaded since the last start counts.
                    configure_dictaphone(service, &self.dir, &self.settings);
                    if let Err(e) = service.start(options) {
                        warn!("recorder: {e}");
                        self.recorder_error = Some(e.to_string());
                    }
                }
            }
            ActionMsg::RecordPause => {
                if let Some(r) = &self.recorder {
                    let result = if r.state().status == Status::Paused { r.resume() } else { r.pause() };
                    if let Err(e) = result {
                        warn!("recorder: {e}");
                    }
                }
            }
            ActionMsg::RecordStop => {
                if let Some(Err(e)) = self.recorder.as_ref().map(|r| r.stop()) {
                    warn!("recorder: {e}");
                }
            }
        }
        if matches!(
            action,
            ActionMsg::PhaseStart(_)
                | ActionMsg::PomodoroPause
                | ActionMsg::PomodoroSkip
                | ActionMsg::PomodoroStop
                | ActionMsg::AutoAdvance
                | ActionMsg::Countdown(_)
                | ActionMsg::CustomTimer(_)
                | ActionMsg::CancelTimer(_)
                | ActionMsg::Stopwatch
        ) {
            self.save();
        }
        self.refresh(data);
        effect
    }

    fn run_alias(&mut self, i: usize, data: &mut ActionsData) -> Effect {
        let Some(button) = data.aliases.get(i) else { return Effect::Nothing };
        if button.guarded && data.confirm != Some(i) {
            data.confirm = Some(i);
            if let Some(wf_idx) =
                data.aliases_panel.workflows.iter().position(|w| w.alias.eq_ignore_ascii_case(&button.slash))
            {
                data.aliases_panel.error.clear();
                data.aliases_panel.view = crate::shell::alias_form_view::PanelView::ConfirmRun(wf_idx);
            }
            return Effect::OpenAliases;
        }
        data.confirm = None;
        let slug = button.slash.clone();
        let wf = data.aliases_panel.workflows.iter().find(|w| w.alias.eq_ignore_ascii_case(&slug)).cloned();
        if let Some(wf) = wf {
            data.aliases_panel.runs.insert(wf.id.clone(), crate::shell::alias_form_view::RunState::Running(None));
            self.alias_host.run_quick_workflow(&self.dir, wf);
            return Effect::ClosePanel;
        }
        let dir = self.dir.clone();
        // The catalog scan and the shell call may take a while.
        let spawned = std::thread::Builder::new().name("echo-bar-alias".into()).spawn(move || {
            run_alias(&dir, slug);
        });
        if let Err(e) = spawned {
            warn!("alias: {e}");
        }
        Effect::ClosePanel
    }

    fn save(&self) {
        let file = self.dir.join(TIMERS_FILE);
        let temp = file.with_extension("tmp");
        let written = std::fs::write(&temp, self.timers.to_json()).and_then(|()| std::fs::rename(&temp, &file));
        if let Err(e) = written {
            warn!("timers: {e}");
        }
    }
}

fn configure_dictaphone(service: &DictaphoneService, data_dir: &Path, settings: &Settings) {
    let models = super::services::voice_dir(data_dir, settings).join("models");
    let language = echo_voice::stt::choice::resolve_stt_language(&settings.language, &settings.stt_language);
    let engine = echo_voice::stt::resolve_stt_engine(&models, &language, &settings.stt_engine);
    let has_gpu = echo_voice::stt::has_nvidia_gpu();
    let (live, live_unavailable) = live_draft_allowed(settings.recorder_live, &settings.stt_engine, has_gpu);
    let max = settings.recorder_max_minutes.max(5) as u32;
    service.set_live_unavailable(live_unavailable);
    service.configure(settings.stt_engine.clone(), Some(Arc::new(engine)), live, max);
}

/// `items.motion` of the bar layout; the environment wins for trying things out.
fn motion_prefs(settings: &Settings) -> BarMotionPrefs {
    let item = settings.bar_layout.items.get("motion");
    let calm = std::env::var("ECHO_BAR_CALM").map(|v| v == "1").ok();
    let calm = calm.or_else(|| item.and_then(|m| m.get("calm")).and_then(|v| v.as_bool()));
    let speed = std::env::var("ECHO_BAR_SPEED").ok();
    let speed = speed.or_else(|| item.and_then(|m| m.get("speed")).and_then(|v| v.as_str().map(str::to_owned)));
    BarMotionPrefs::parse(calm.unwrap_or(false), speed.as_deref().unwrap_or_default())
}

fn run_alias(dir: &Path, slug: String) {
    use echo_core::projects::AliasKind;
    use echo_platform::scan::{CatalogScanner, ScanOptions, ALL_SOURCES};
    let aliases = AliasStore::in_data_dir(dir);
    let needs_apps = aliases.list().iter().any(|a| a.alias == slug && a.kind == AliasKind::App);
    let entries = if needs_apps {
        let mut scan = CatalogScanner::new(ScanOptions::default());
        scan.rescan(&ALL_SOURCES);
        scan.entries()
    } else {
        Vec::new()
    };
    let intent = echo_core::spotlight::Intent::Alias(slug);
    super::spotlight_worker::execute(intent, super::spotlight_worker::Operation::Open, &entries, &aliases, dir);
}

fn alias_button(wf: &WorkflowAlias) -> AliasButton {
    AliasButton {
        name: wf.name.clone(),
        slash: wf.alias.clone(),
        guarded: is_protected_workflow(wf),
        icon: wf.icon.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::commands::timers::Phase;
    use echo_core::settings::BarLayout;

    fn actions(dir: &Path) -> (Actions, ActionsData, Images) {
        let settings = Settings {
            // No music entry: the test must not touch real media sessions.
            bar_layout: BarLayout {
                entries: BarLayout::default().entries.into_iter().filter(|e| e.id != "music").collect(),
                ..BarLayout::default()
            },
            ..Settings::default()
        };
        let (mut data, mut images) = (ActionsData::default(), Images::new());
        let (a, _) = Actions::new(dir, &settings, &mut data, &mut images, 24);
        (a, data, images)
    }

    /// A playing read-only track: the clock follows it only where its line is drawn.
    #[test]
    fn a_drawn_progress_line_wakes_the_clock() {
        let dir = std::env::temp_dir().join(format!("echo-actions-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut a, _, _) = actions(&dir);
        a.music = Some(MusicClock {
            app_id: "player".into(),
            title: "t".into(),
            artist: "a".into(),
            playing: true,
            position_ms: 1_000,
            duration_ms: 200_000,
            synced_at: Instant::now(),
        });
        let mut data = super::super::render::sample_data();
        super::super::actions_view::sample(&mut data);
        data.actions.music.as_mut().unwrap().can_seek = false;
        data.layout.entries = vec![echo_core::settings::BarEntry {
            id: "music".into(),
            r#type: "widget".into(),
            variant: "full".into(),
            ..Default::default()
        }];
        for (vertical, width, height, drawn) in [(false, 900.0, 56.0, true), (true, 64.0, 700.0, false)] {
            let mut canvas = echo_ui::RecordingCanvas::new();
            let bounds = echo_ui::Rect::new(0.0, 0.0, width, height);
            let mut session = echo_ui::Session::<super::super::view::Msg>::new();
            session.paint(&mut canvas, &echo_ui::Theme::dark(), 1.0, &Default::default(), &[], bounds, |ui| {
                super::super::view::bar(ui, &data, vertical, 0.0, 0.0);
            });
            assert_eq!(data.actions.progress_drawn.get(), drawn, "vertical: {vertical}");
            let wake = a.next_wake(true, data.actions.progress_drawn.get());
            assert_eq!(wake.is_some_and(|d| d <= Duration::from_secs(1)), drawn, "vertical: {vertical}");
        }
    }

    #[test]
    fn the_first_recording_brings_the_consent_notice_once() {
        let dir = std::env::temp_dir().join(format!("echo-actions-consent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut a, mut data, _) = actions(&dir);
        assert!(a.tick(&mut data, false).0.is_empty());
        assert!(!a.follow_recording(true));
        assert_eq!(a.tick(&mut data, false).0.len(), 1);
        assert_eq!(a.take_toasts().len(), 1);
        assert!(echo_core::settings_store::load(&dir).0.recorder_consent_shown);
        // Settings read before the save do not bring it back.
        a.set_settings(&Settings::default());
        a.follow_recording(false);
        a.follow_recording(true);
        assert!(a.tick(&mut data, false).0.is_empty());

        // The old Echo has shown it: imported settings say so.
        let (mut told, mut data, _) = actions(&dir);
        told.set_settings(&Settings { recorder_consent_shown: true, ..Settings::default() });
        told.follow_recording(true);
        assert!(told.tick(&mut data, false).0.is_empty() && told.take_toasts().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hub_recorder_reads_saved_metadata_without_initializing_capture() {
        let dir = std::env::temp_dir().join(format!("echo-hub-recorder-{}", std::process::id()));
        let recording = dir.join("recordings/20260101-100000-0001");
        std::fs::create_dir_all(&recording).unwrap();
        let meta = echo_voice::recorder::Meta {
            id: "20260101-100000-0001".into(),
            title: "Fixture meeting".into(),
            duration_ms: 25000,
            ..Default::default()
        };
        std::fs::write(recording.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        let (mut a, mut data, _) = actions(&dir);
        a.hub_recorder(true, &mut data);
        let deadline = Instant::now() + Duration::from_secs(3);
        while data.recorder_view.recent.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            a.hub_recorder(true, &mut data);
        }
        assert_eq!(data.recorder_view.recent[0].title, "Fixture meeting");
        assert!(a.recorder.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recorder_source_lasts_while_the_popup_is_open() {
        let dir = std::env::temp_dir().join(format!("echo-actions-source-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut a, mut data, _) = actions(&dir);
        a.recorder_opened(&mut data);
        assert!(data.recorder_view.system_audio);
        a.click(ActionMsg::SetSystemAudio(false), &mut data);
        assert!(!data.recorder_view.system_audio);
        a.recorder_opened(&mut data);
        assert!(data.recorder_view.system_audio);
        assert_eq!(a.click(ActionMsg::OpenRecent(0), &mut data), Effect::Nothing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timers_start_stop_and_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("echo-actions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut a, mut data, _) = actions(&dir);
        assert_eq!(a.next_wake(true, true), None);
        a.click(ActionMsg::PhaseStart(Phase::Work), &mut data);
        assert_eq!(data.timer.chip.as_deref(), Some("25:00"));
        assert!(a.next_wake(true, true).unwrap() <= Duration::from_secs(1));
        assert!(a.next_wake(false, false).unwrap() > Duration::from_secs(60));
        a.click(ActionMsg::PomodoroPause, &mut data);
        assert_eq!(a.next_wake(true, true), None);
        assert_eq!(a.pill_timer(Duration::ZERO), None);
        a.click(ActionMsg::Countdown(5), &mut data);
        assert_eq!(data.timer.timers.len(), 1);
        let (mut b, mut data, _) = actions(&dir);
        assert_eq!(data.timer.timers.len(), 1);
        assert!(data.timer.pomodoro.unwrap().paused);
        b.click(ActionMsg::CancelTimer(0), &mut data);
        b.click(ActionMsg::PomodoroStop, &mut data);
        assert_eq!(data.timer.chip, None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_command_alias_needs_two_clicks() {
        let dir = std::env::temp_dir().join(format!("echo-actions-alias-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut a, mut data, _) = actions(&dir);
        data.aliases =
            vec![AliasButton { name: "Clean".into(), slash: "clean".into(), guarded: true, ..Default::default() }];
        assert_eq!(a.click(ActionMsg::RunAlias(0), &mut data), Effect::OpenAliases);
        assert_eq!(data.confirm, Some(0));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn recorder_messages_from_a_worker_become_one_notice_each() {
        let dir = std::env::temp_dir().join(format!("echo-actions-notify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut a, mut data, _) = actions(&dir);
        let notify = a.recorder_handle().notifier().expect("connected");
        let done = echo_core::i18n::tr_args(echo_core::recordings::TRANSCRIBED, &[("title", "Standup")]);
        let send = |texts: Vec<String>| {
            let notify = notify.clone();
            std::thread::spawn(move || texts.iter().for_each(|t| notify(t))).join().unwrap();
        };
        send(vec![done.clone(), tr("Call ended — recording stopped, transcribing").into()]);
        let (notices, _) = a.tick(&mut data, true);
        assert_eq!(notices.len(), 1, "the open chat shows the transcript");
        assert_eq!(a.take_toasts().len(), 1);
        send(vec![done.clone()]);
        let (notices, _) = a.tick(&mut data, false);
        assert_eq!(notices.iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), [done.as_str()]);
        let toasts = a.take_toasts();
        assert_eq!((toasts[0].title.as_str(), &toasts[0].body), (tr("Recorder"), &done));
        assert!(a.tick(&mut data, false).0.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn recorder_handle_recovers_interrupted_recording_on_creation() {
        use echo_voice::recorder::{Meta, Track, SAMPLE_RATE};
        use echo_voice::wav::WavWriter;

        let dir = std::env::temp_dir().join(format!("echo-actions-recover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let id = "20260101-120000-ab12";
        let rec_dir = dir.join("recordings").join(id);
        std::fs::create_dir_all(&rec_dir).unwrap();

        let mut writer = WavWriter::create(rec_dir.join("mic.wav"), SAMPLE_RATE, 1).unwrap();
        writer.write(&[1000_i16; 1600]).unwrap();
        std::mem::forget(writer);

        let meta = Meta {
            id: id.into(),
            status: Status::Recording,
            tracks: vec![Track { id: "mic".into(), file: "mic.wav".into(), available: true, ..Default::default() }],
            ..Default::default()
        };
        std::fs::write(rec_dir.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();

        let (mut a, _, _) = actions(&dir);
        let svc = a.recorder_handle();
        let (got, _) = svc.get(id).unwrap();
        assert_eq!(got.status, Status::Interrupted);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_track_change_does_not_take_the_card_away() {
        let dir = std::env::temp_dir().join(format!("echo-actions-grace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut a, mut data, mut images) = actions(&dir);
        let track = |title: &str| {
            let state = core::MediaState { title: title.into(), playing: false, ..Default::default() };
            Some(NowPlaying { state, cover: Default::default() })
        };
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(!a.media_changed(&mut data, &mut images, None, start));
        assert_eq!(a.next_wake(false, false), None, "nothing to wait for");
        // Paused music is still there.
        assert!(a.media_changed(&mut data, &mut images, track("one"), start));
        assert!(!a.media_changed(&mut data, &mut images, None, start));
        assert!(!a.settle_music(&mut data, &mut images, at(2_000)));
        assert_eq!(data.music.as_ref().unwrap().title, "one");
        assert!(a.next_wake(false, false).is_some());
        a.media_changed(&mut data, &mut images, track("two"), at(2_100));
        assert!(!a.settle_music(&mut data, &mut images, at(60_000)));
        assert_eq!(data.music.as_ref().unwrap().title, "two");
        a.media_changed(&mut data, &mut images, None, at(60_000));
        assert!(a.settle_music(&mut data, &mut images, at(63_000)));
        assert!(data.music.is_none() && a.next_wake(false, false).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
