//! Voice mode as a pure state machine: hotkey → listening → transcribing → thinking →
//! speaking. The driver feeds [`Input`]s with a monotonic time and carries out [`Command`]s.
//! Every turn has a number, so late answers of a cancelled turn are ignored.

use std::time::Duration;

use crate::i18n::tr;
use crate::settings::Settings;

/// The VAD stops at 15 s by itself; this only catches a dead microphone.
pub const LISTEN_TIMEOUT: Duration = Duration::from_secs(20);
pub const TRANSCRIBE_TIMEOUT: Duration = Duration::from_secs(60);
pub const THINK_TIMEOUT: Duration = Duration::from_secs(90);
pub const SPEAK_TIMEOUT: Duration = Duration::from_secs(180);
/// How long a failure stays on the pill.
pub const ERROR_FOR: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Listening,
    Transcribing,
    Thinking,
    Speaking,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// The voice hotkey.
    Toggle,
    /// Esc.
    Cancel,
    Level {
        turn: u64,
        level: f32,
    },
    /// The recording ended by itself (silence or length limit).
    Captured {
        turn: u64,
        has_speech: bool,
    },
    /// The microphone or the recognition model cannot be used.
    CaptureFailed {
        turn: u64,
        message: String,
    },
    Transcribed {
        turn: u64,
        result: Result<String, String>,
    },
    /// The brain is done; `speak` is what to say aloud, if anything.
    Replied {
        turn: u64,
        speak: Option<String>,
    },
    SpeechEnded {
        turn: u64,
    },
    /// Time passed: look at the deadline.
    Tick,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    StartCapture {
        turn: u64,
    },
    StopCapture,
    Transcribe {
        turn: u64,
    },
    CancelTranscribe,
    Ask {
        turn: u64,
        text: String,
    },
    Speak {
        turn: u64,
        text: String,
    },
    StopSpeech,
    /// Cancel a running question and hide the previous answer.
    Dismiss,
}

/// What the pill shows while voice mode is on.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub phase: Phase,
    /// Microphone level 0..=1 while listening.
    pub level: f32,
    /// The recognized request, or the failure message.
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Session {
    phase: Phase,
    turn: u64,
    since: Duration,
    level: f32,
    text: String,
}

impl Session {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn view(&self) -> Option<View> {
        (self.phase != Phase::Idle).then(|| View { phase: self.phase, level: self.level, text: self.text.clone() })
    }

    /// When the current phase gives up; `None` when idle, so nothing wakes up.
    pub fn deadline(&self) -> Option<Duration> {
        let limit = match self.phase {
            Phase::Idle => return None,
            Phase::Listening => LISTEN_TIMEOUT,
            Phase::Transcribing => TRANSCRIBE_TIMEOUT,
            Phase::Thinking => THINK_TIMEOUT,
            Phase::Speaking => SPEAK_TIMEOUT,
            Phase::Failed => ERROR_FOR,
        };
        Some(self.since + limit)
    }

    fn enter(&mut self, phase: Phase, now: Duration) {
        self.phase = phase;
        self.since = now;
        self.level = 0.0;
        if phase == Phase::Idle {
            self.text.clear();
        }
    }

    fn fail(&mut self, message: String, now: Duration) {
        self.enter(Phase::Failed, now);
        self.text = message;
    }

    fn listen(&mut self, now: Duration) -> [Command; 2] {
        self.turn += 1;
        self.text.clear();
        self.enter(Phase::Listening, now);
        [Command::Dismiss, Command::StartCapture { turn: self.turn }]
    }

    /// Stops whatever the current phase is waiting for.
    fn abort(&self) -> Vec<Command> {
        match self.phase {
            Phase::Idle | Phase::Failed => Vec::new(),
            Phase::Listening => vec![Command::StopCapture],
            Phase::Transcribing => vec![Command::CancelTranscribe],
            Phase::Thinking => vec![Command::Dismiss],
            Phase::Speaking => vec![Command::StopSpeech, Command::Dismiss],
        }
    }

    pub fn handle(&mut self, input: Input, now: Duration) -> Vec<Command> {
        let current = |turn: u64, phase: Phase| turn == self.turn && phase == self.phase;
        match input {
            Input::Toggle => match self.phase {
                Phase::Idle | Phase::Failed => self.listen(now).into(),
                // A new press interrupts the voice and listens again.
                Phase::Speaking => {
                    let mut out = vec![Command::StopSpeech];
                    out.extend(self.listen(now));
                    out
                }
                _ => self.handle(Input::Cancel, now),
            },
            Input::Cancel => {
                let out = self.abort();
                self.turn += 1;
                self.enter(Phase::Idle, now);
                out
            }
            Input::Level { turn, level } if current(turn, Phase::Listening) => {
                self.level = if level.is_nan() { 0.0 } else { level.clamp(0.0, 1.0) };
                Vec::new()
            }
            Input::Captured { turn, has_speech } if current(turn, Phase::Listening) => {
                if has_speech {
                    self.enter(Phase::Transcribing, now);
                    vec![Command::StopCapture, Command::Transcribe { turn }]
                } else {
                    self.enter(Phase::Idle, now);
                    vec![Command::StopCapture]
                }
            }
            Input::CaptureFailed { turn, message } if current(turn, Phase::Listening) => {
                self.fail(message, now);
                vec![Command::StopCapture]
            }
            Input::Transcribed { turn, result } if current(turn, Phase::Transcribing) => match result {
                Ok(text) if text.trim().is_empty() => {
                    self.enter(Phase::Idle, now);
                    Vec::new()
                }
                Ok(text) => {
                    let text = text.trim().to_string();
                    self.enter(Phase::Thinking, now);
                    self.text = text.clone();
                    vec![Command::Ask { turn, text }]
                }
                Err(message) => {
                    self.fail(message, now);
                    Vec::new()
                }
            },
            Input::Replied { turn, speak } if current(turn, Phase::Thinking) => {
                match speak.filter(|s| !s.trim().is_empty()) {
                    Some(text) => {
                        self.enter(Phase::Speaking, now);
                        vec![Command::Speak { turn, text }]
                    }
                    None => {
                        self.enter(Phase::Idle, now);
                        Vec::new()
                    }
                }
            }
            Input::SpeechEnded { turn } if current(turn, Phase::Speaking) => {
                self.enter(Phase::Idle, now);
                Vec::new()
            }
            Input::Tick => {
                if self.deadline().is_none_or(|at| now < at) {
                    return Vec::new();
                }
                let out = self.abort();
                match self.phase {
                    Phase::Listening => self.fail(tr("The microphone gave no sound").into(), now),
                    Phase::Transcribing => self.fail(tr("Speech recognition took too long").into(), now),
                    Phase::Thinking => self.fail(tr("The answer took too long").into(), now),
                    _ => {
                        self.enter(Phase::Idle, now);
                        // The answer stays on screen; only the sound is cut.
                        return vec![Command::StopSpeech];
                    }
                }
                out
            }
            // Late events of a cancelled or finished turn.
            _ => Vec::new(),
        }
    }
}

/// What kind of reply the brain gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyKind {
    Text,
    Widget,
    /// A command that ran (launch, terminal).
    Action,
    Cancelled,
}

/// Port of Echo 0.50 `ShouldSpeakReply`: the "Speak replies" setting. `text` is already cleaned.
pub fn should_speak(mode: &str, kind: ReplyKind, text: &str, max_chars: i32) -> bool {
    if text.trim().is_empty() || mode == "never" {
        return false;
    }
    if mode == "always" {
        return true;
    }
    let max = if max_chars <= 0 { 32 } else { max_chars as usize };
    matches!(kind, ReplyKind::Text | ReplyKind::Widget) && text.chars().count() <= max
}

/// Turns the old position in the device list into the stable endpoint id. `ids` is the current
/// list in the same order. An index past the list (device unplugged) is kept for later.
pub fn migrate_microphone(s: &mut Settings, ids: &[String]) -> bool {
    let Ok(index) = usize::try_from(s.input_device_id) else { return false };
    if !s.input_device.is_empty() {
        // The id already won: only drop the stale index.
        s.input_device_id = -1;
        return true;
    }
    let Some(id) = ids.get(index) else { return false };
    s.input_device = id.clone();
    s.input_device_id = -1;
    true
}

/// One capture endpoint available for microphone selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MicDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Resolved microphone target for a capture session or dictaphone view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedMic {
    /// Endpoint id to open; `None` lets Windows pick the current system default.
    pub endpoint_id: Option<String>,
    /// Friendly name of the endpoint that will actually record.
    pub active_name: String,
    /// `true` when the saved microphone is missing and we fell back to default.
    pub fell_back_to_default: bool,
    /// User-facing notice when falling back to default.
    pub fallback_note: Option<String>,
}

pub const MIC_FALLBACK_NOTE: &str = "Saved microphone is not connected — using Windows default";

/// Resolves a saved microphone choice against `devices`, falling back to the system default
/// with an explanatory notice when the saved device is no longer connected.
pub fn resolve_mic_choice(devices: &[MicDevice], saved_id: &str, legacy_index: i32) -> ResolvedMic {
    let default_dev = devices.iter().find(|d| d.is_default).or_else(|| devices.first());
    let default_name =
        default_dev.map(|d| d.name.clone()).unwrap_or_else(|| tr("Default microphone").to_string());
    let fallback_msg = || Some(tr(MIC_FALLBACK_NOTE).to_string());

    if !saved_id.is_empty() {
        if let Some(d) = devices.iter().find(|d| d.id == saved_id) {
            return ResolvedMic {
                endpoint_id: Some(d.id.clone()),
                active_name: d.name.clone(),
                fell_back_to_default: false,
                fallback_note: None,
            };
        }
        return ResolvedMic {
            endpoint_id: None,
            active_name: default_name,
            fell_back_to_default: true,
            fallback_note: fallback_msg(),
        };
    }

    if let Ok(index) = usize::try_from(legacy_index) {
        if let Some(d) = devices.get(index) {
            return ResolvedMic {
                endpoint_id: Some(d.id.clone()),
                active_name: d.name.clone(),
                fell_back_to_default: false,
                fallback_note: None,
            };
        }
        return ResolvedMic {
            endpoint_id: None,
            active_name: default_name,
            fell_back_to_default: true,
            fallback_note: fallback_msg(),
        };
    }

    ResolvedMic {
        endpoint_id: None,
        active_name: default_name,
        fell_back_to_default: false,
        fallback_note: None,
    }
}

/// Option list for microphone pickers: `"Same as Windows (auto)"` first, then active
/// endpoints, plus a `"Not connected"` placeholder if the saved endpoint disappeared.
pub fn mic_picker_choices(devices: &[MicDevice], saved_id: &str) -> Vec<(String, String)> {
    let mut out = Vec::with_capacity(devices.len() + 2);
    out.push((String::new(), tr("Same as Windows (auto)").to_string()));
    for d in devices {
        out.push((d.id.clone(), d.name.clone()));
    }
    if !saved_id.is_empty() && !devices.iter().any(|d| d.id == saved_id) {
        out.push((saved_id.to_string(), tr("Not connected").to_string()));
    }
    out
}

#[cfg(test)]
mod tests;
