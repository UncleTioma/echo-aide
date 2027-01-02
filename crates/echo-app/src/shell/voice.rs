//! Voice mode in the running app: the real microphone, recognition and voice for
//! `echo_voice::assistant`, and the pill that shows it. Questions go the pill's usual way.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::pill_window::ChatHandoff;
use echo_core::{
    i18n::tr,
    pill::PillInputs,
    settings::Settings,
    settings_store,
    voice::{migrate_microphone, should_speak, Phase, ReplyKind, View},
};
use echo_gfx::Gfx;
use echo_platform::{
    uiloop::{self, Event},
    warn,
};
use echo_ui::Theme;
use echo_voice::{
    assistant::{mic, CaptureSink, EngineFactory, Request, SpeechEvents, VoiceDriver, VoiceIo},
    playback,
    recorder::RecordingActivity,
    sanitizer::clean_text_for_speech,
    stt::{resolve_stt_engine, resolve_stt_language, SttEngine},
    tts::{sink::PlayerSink, voices::VoicePaths, PiperConfig, PiperSynth, Speaker, TtsError},
};

use super::{
    pill_window::{Anchor, PillWindow, VoiceReply},
    services,
};

/// Settings are read at the start of each step, so changes apply to the next turn.
struct AppIo {
    dir: PathBuf,
    activity: RecordingActivity,
}

impl AppIo {
    /// The settings, with the old microphone index turned into a device id once.
    fn settings(&self) -> Settings {
        let mut s = settings_store::load(&self.dir).0;
        if s.input_device_id >= 0 {
            let ids: Vec<String> = services::microphones().into_iter().map(|(id, _)| id).collect();
            if migrate_microphone(&mut s, &ids) {
                if let Err(e) = settings_store::update(&self.dir, |d| {
                    migrate_microphone(d, &ids);
                }) {
                    warn!("microphone setting: {e}");
                }
            }
        }
        s
    }
}

impl VoiceIo for AppIo {
    fn open_mic(&mut self, sink: CaptureSink) -> Result<Box<dyn Any>, String> {
        let s = self.settings();
        // As the old Echo: a sound, then the recording without it.
        let sink = if echo_platform::quiet::quiet() {
            sink
        } else {
            playback::play_cue();
            mic::after_cue(sink, mic::CUE_SKIP)
        };
        mic::open((!s.input_device.is_empty()).then_some(s.input_device), sink)
    }

    fn cue(&mut self) {
        playback::play_cue();
    }

    fn engine(&mut self) -> Result<EngineFactory, String> {
        let s = settings_store::load(&self.dir).0;
        let voice = services::voice_dir(&self.dir, &s);
        if !services::stt_ready(&voice, &s.stt_engine) {
            return Err(super::downloads::app()
                .speech_message(&s)
                .unwrap_or_else(|| tr("Voice mode unavailable (models not installed)").to_string()));
        }
        let language = resolve_stt_language(&s.language, &s.stt_language);
        Ok(Box::new(move || {
            let engine = resolve_stt_engine(&voice.join("models"), &language, &s.stt_engine);
            Ok(Box::new(engine) as Box<dyn SttEngine>)
        }))
    }

    fn speaker(&mut self, events: SpeechEvents) -> Result<Speaker, TtsError> {
        let s = settings_store::load(&self.dir).0;
        let path_env = std::env::var_os("PATH");
        let paths = VoicePaths {
            data_dir: self.dir.clone(),
            voice_dir: &s.voice_dir,
            piper_path: &s.piper_path,
            path_env: path_env.as_deref(),
        };
        let cfg = PiperConfig::new(paths.find_piper()?, paths.find_model(&s.tts_voice)?, s.tts_speed);
        Speaker::new(Arc::new(PiperSynth::new(cfg)?), PlayerSink::new()?, self.activity.clone(), events)
    }
}

/// What to say aloud for a reply, under the "Speak replies" setting.
pub fn speech_for(s: &Settings, reply: &VoiceReply) -> Option<String> {
    let (kind, text) = match reply {
        VoiceReply::Text(text) | VoiceReply::Failed(text) => (ReplyKind::Text, clean_text_for_speech(text)),
        VoiceReply::Performed => (ReplyKind::Action, tr("Command completed successfully").to_string()),
    };
    should_speak(&s.speak_replies, kind, &text, s.speak_short_max_chars).then_some(text)
}

/// "Open chat when Echo replies": a spoken question with a worded answer goes to the chat.
pub fn chat_handoff(s: &Settings, asked: Option<String>, reply: &VoiceReply) -> Option<ChatHandoff> {
    let VoiceReply::Text(answer) = reply else { return None };
    let prompt = asked.filter(|_| s.open_chat_on_reply)?;
    Some(ChatHandoff { prompt, answer: answer.clone() })
}

/// Puts the voice state into the bar pill's facts; `true` if they changed.
fn show_on_bar(view: Option<&View>, last: Option<&View>, pill: &mut PillInputs) -> bool {
    if view == last {
        return false;
    }
    let phase = view.map(|v| v.phase);
    pill.listening = view.filter(|v| v.phase == Phase::Listening).map(|v| v.level);
    pill.thinking = matches!(phase, Some(Phase::Transcribing | Phase::Thinking));
    pill.speaking = phase == Some(Phase::Speaking);
    // Only a failure of voice mode is cleared by voice mode.
    if last.is_some_and(|v| v.phase == Phase::Failed) {
        pill.error = None;
    }
    if let Some(v) = view.filter(|v| v.phase == Phase::Failed) {
        pill.error = Some(v.text.clone());
    }
    true
}

/// What the pill window needs to draw.
pub struct Sync<'a> {
    pub gfx: &'a Gfx,
    pub theme: &'a Theme,
    pub anchor: Option<Anchor>,
}

pub struct Voice {
    dir: PathBuf,
    driver: VoiceDriver<AppIo>,
    started: Instant,
    shown: Option<View>,
    /// The turn being answered and its words, for the chat.
    asked: Option<(u64, String)>,
    handoff: Option<ChatHandoff>,
}

impl Voice {
    /// Nothing is opened or started until the first press.
    pub fn new(dir: &Path, activity: RecordingActivity) -> Self {
        let io = AppIo { dir: dir.to_path_buf(), activity };
        let driver = VoiceDriver::new(io, Arc::new(|| uiloop::post(Event::WorkerReady)));
        Self { dir: dir.to_path_buf(), driver, started: Instant::now(), shown: None, asked: None, handoff: None }
    }

    pub fn toggle(&mut self) {
        self.driver.toggle(self.started.elapsed());
    }

    pub fn cancel(&mut self) {
        self.driver.cancel(self.started.elapsed());
    }

    /// An answered question that belongs in the chat now.
    pub fn take_chat_handoff(&mut self) -> Option<ChatHandoff> {
        self.handoff.take()
    }

    /// Time until the current step gives up; `None` while voice mode is off.
    /// Listening, thinking or speaking.
    pub fn active(&self) -> bool {
        !matches!(self.driver.phase(), Phase::Idle | Phase::Failed)
    }

    pub fn listening(&self) -> bool {
        self.driver.phase() == Phase::Listening
    }

    pub fn next_wait(&self) -> Option<Duration> {
        Some(self.driver.deadline()?.saturating_sub(self.started.elapsed()))
    }

    /// Call after every batch of events. `true` if the bar pill changed.
    pub fn sync(&mut self, cx: Sync<'_>, mut pill: Option<&mut PillWindow>, bar: &mut PillInputs) -> bool {
        let now = self.started.elapsed();
        if let Some((turn, reply)) = pill.as_mut().and_then(|p| p.take_voice_reply()) {
            let settings = settings_store::load(&self.dir).0;
            let asked = self.asked.take_if(|(t, _)| *t == turn).map(|a| a.1);
            self.handoff = chat_handoff(&settings, asked, &reply).or(self.handoff.take());
            let speak = speech_for(&settings, &reply);
            self.driver.reply(turn, speak, now);
        }
        self.driver.poll(now);
        for request in self.driver.take_requests() {
            match (request, pill.as_mut()) {
                (Request::Ask { turn, text }, Some(p)) => {
                    let hide_card = settings_store::load(&self.dir).0.open_chat_on_reply;
                    self.asked = Some((turn, text.clone()));
                    p.voice_ask(turn, text, hide_card);
                }
                (Request::Ask { turn, .. }, None) => self.driver.reply(turn, None, now),
                (Request::Dismiss, Some(p)) => p.dismiss_voice(),
                (Request::Dismiss, None) => {}
                (Request::Warn(message), _) => warn!("{message}"),
            }
        }
        let view = self.driver.view();
        let active = !matches!(self.driver.phase(), Phase::Idle | Phase::Failed);
        echo_platform::keys::capture_escape(active);
        if let Some(p) = pill {
            p.set_voice(cx.gfx, cx.theme, cx.anchor, view.clone());
        }
        let changed = show_on_bar(view.as_ref(), self.shown.as_ref(), bar);
        self.shown = view;
        changed
    }
}

#[cfg(test)]
mod tests;
