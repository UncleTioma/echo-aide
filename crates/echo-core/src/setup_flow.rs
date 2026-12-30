//! First-run wizard steps. The window only draws this.

use crate::clip::intro;
use crate::settings::Settings;
use crate::settings_form::{needs_key, RETIRED_VOICES};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Language,
    Provider,
    /// Files and launch: folder, speech model, autostart.
    Options,
    Done,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::Language, Step::Provider, Step::Options, Step::Done];
    pub fn id(self) -> &'static str {
        ["language", "provider", "options", "done"][self as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    pub step: Step,
    pub language: String,
    pub provider: String,
    /// `None`: no speech recognition for now, nothing is downloaded.
    pub engine: Option<String>,
    /// Folder of the models; empty: the one inside the data folder.
    pub voice_dir: String,
    /// Not a setting: Windows keeps it.
    pub autostart: bool,
}

const ENGLISH: &str = "en_US-kristin-medium";
/// The English default up to 0.51.0.
const OLD_ENGLISH: &str = "en_US-lessac-high";

/// The voice Echo speaks with until another one is chosen.
fn default_voice(language: &str) -> &'static str {
    if language == "uk" {
        "uk_UA-mykyta-high"
    } else {
        ENGLISH
    }
}

/// Lessac and Ryan are not offered any more: a setting that names one that is not here moves to
/// Kristin. Who has the files keeps the voice, also when Echo starts anew beside them.
pub fn settle_voice(s: &mut Settings, here: impl Fn(&str) -> bool) -> bool {
    let old = |id: &str| RETIRED_VOICES.iter().any(|v| v.id == id);
    let voice = if old(&s.tts_voice) && !here(&s.tts_voice) {
        ENGLISH
    } else if !s.setup_completed && s.tts_voice == ENGLISH && !here(ENGLISH) && here(OLD_ENGLISH) {
        OLD_ENGLISH
    } else {
        return false;
    };
    s.tts_voice = voice.into();
    true
}

impl Flow {
    pub fn new(s: &Settings, has_nvidia: bool) -> Flow {
        // A fresh install gets the engine that suits the machine; a repeated run keeps the choice.
        let engine = if !s.setup_completed && has_nvidia { "whisper-turbo".into() } else { s.stt_engine.clone() };
        Flow {
            step: Step::Language,
            language: s.language.clone(),
            provider: s.ai_provider.clone(),
            engine: Some(engine),
            voice_dir: s.voice_dir.clone(),
            autostart: true,
        }
    }

    /// Moves forward. `provider_ready`: key entered/stored, ChatGPT signed in, or Claude CLI ready.
    pub fn next(&mut self, provider_ready: bool) -> Result<(), &'static str> {
        self.step = match self.step {
            Step::Language => Step::Provider,
            Step::Provider if !provider_ready => {
                if needs_key(&self.provider) {
                    return Err("Enter the API key");
                } else if self.provider == "chatgpt" {
                    return Err("Sign in to ChatGPT and enable plan usage");
                } else if self.provider == "claude_code" {
                    return Err("Sign in to Claude Code CLI first");
                }
                Step::Options
            }
            Step::Provider => Step::Options,
            Step::Options | Step::Done => Step::Done,
        };
        Ok(())
    }

    pub fn back(&mut self) {
        self.step = match self.step {
            Step::Provider => Step::Language,
            Step::Options => Step::Provider,
            other => other,
        };
    }

    /// Writes the choices; `setup_completed` only at the end.
    pub fn apply(&self, s: &mut Settings) {
        s.language = self.language.clone();
        s.voice_dir = self.voice_dir.trim().to_string();
        // The voice follows the language unless the user has picked another one.
        let kept = s.tts_voice == OLD_ENGLISH && self.language != "uk";
        if !kept && [ENGLISH, OLD_ENGLISH, default_voice("uk")].contains(&s.tts_voice.as_str()) {
            s.tts_voice = default_voice(&self.language).into();
        }
        s.ai_provider = self.provider.clone();
        if let Some(engine) = &self.engine {
            s.stt_engine = engine.clone();
        }
        if self.step == Step::Done {
            // Finishing the first run brings the bar in, as in Echo 0.50.
            if !s.setup_completed && s.shell_mode == "assistant" {
                s.shell_mode = "assistant_bar".into();
            }
            s.setup_completed = true;
            intro::chosen(s);
            // The copy of Echo that goes on from here downloads it in the background.
            s.stt_download = self.engine.clone().unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_the_steps_and_asks_for_a_key() {
        let mut s = Settings::default();
        let mut f = Flow::new(&s, false);
        f.next(false).unwrap();
        assert_eq!(f.next(false), Err("Enter the API key"));
        assert_eq!(f.step, Step::Provider);
        f.next(true).unwrap();
        assert_eq!(f.step, Step::Options);
        f.apply(&mut s);
        assert!(!s.setup_completed && s.stt_download.is_empty(), "nothing is wanted before the end");
        f.next(true).unwrap();
        assert_eq!(f.step, Step::Done, "the download is not waited for");
        f.apply(&mut s);
        assert!(s.setup_completed);
        assert_eq!(s.stt_download, "parakeet");
        assert_eq!(s.shell_mode, "assistant_bar");
        // Running the wizard again keeps the chosen mode.
        s.shell_mode = "assistant".into();
        f.apply(&mut s);
        assert_eq!(s.shell_mode, "assistant");
    }

    #[test]
    fn skipping_speech_skips_the_download() {
        let mut f = Flow::new(&Settings::default(), true);
        assert_eq!(f.engine.as_deref(), Some("whisper-turbo"));
        f.provider = "ollama".into();
        f.engine = None;
        for _ in 0..3 {
            f.next(false).unwrap();
        }
        assert_eq!(f.step, Step::Done);
        f.back();
        assert_eq!(f.step, Step::Done);
        let mut s = Settings { stt_download: "parakeet".into(), ..Settings::default() };
        f.apply(&mut s);
        assert_eq!(s.stt_download, "");
    }

    #[test]
    fn the_voice_follows_the_language_and_the_folder_is_kept() {
        let mut s = Settings { voice_dir: r"D:\models".into(), ..Settings::default() };
        let mut f = Flow::new(&s, false);
        assert!(f.autostart);
        f.language = "uk".into();
        f.apply(&mut s);
        assert_eq!((s.tts_voice.as_str(), s.voice_dir.as_str()), ("uk_UA-mykyta-high", r"D:\models"));
        s.tts_voice = "uk_UA-lada-x_low".into();
        (f.language, f.voice_dir) = ("en".into(), " ".into());
        f.apply(&mut s);
        assert_eq!((s.tts_voice.as_str(), s.voice_dir.as_str()), ("uk_UA-lada-x_low", ""));
    }

    #[test]
    fn an_old_english_voice_stays_only_where_it_is_downloaded() {
        let settled = |voice: &str, setup_completed: bool, here: &[&str]| {
            let mut s = Settings { tts_voice: voice.into(), setup_completed, ..Settings::default() };
            let changed = settle_voice(&mut s, |id| here.contains(&id));
            assert_eq!(changed, s.tts_voice != voice);
            assert!(!settle_voice(&mut s, |id| here.contains(&id)), "once");
            s.tts_voice
        };
        let ryan = "en_US-ryan-high";
        for done in [false, true] {
            for old in [OLD_ENGLISH, ryan] {
                assert_eq!(settled(old, done, &[old]), old);
                assert_eq!(settled(old, done, &[]), ENGLISH);
                assert_eq!(settled(old, done, &["uk_UA-mykyta-high", ENGLISH]), ENGLISH);
            }
            assert_eq!(settled(ENGLISH, done, &[]), ENGLISH);
            assert_eq!(settled("uk_UA-lada-x_low", done, &[OLD_ENGLISH]), "uk_UA-lada-x_low");
            assert_eq!(settled("my_own", done, &[]), "my_own");
        }
        // Installed again beside the voices that were kept.
        assert_eq!(settled(ENGLISH, false, &[OLD_ENGLISH]), OLD_ENGLISH);
        assert_eq!(settled(ENGLISH, true, &[OLD_ENGLISH]), ENGLISH, "chosen by the user");
    }

    #[test]
    fn the_wizard_keeps_a_downloaded_old_voice_for_english() {
        let mut s = Settings { tts_voice: OLD_ENGLISH.into(), ..Settings::default() };
        let mut f = Flow::new(&s, false);
        f.apply(&mut s);
        assert_eq!(s.tts_voice, OLD_ENGLISH);
        f.language = "uk".into();
        f.apply(&mut s);
        assert_eq!(s.tts_voice, "uk_UA-mykyta-high");
        f.language = "en".into();
        f.apply(&mut s);
        assert_eq!(s.tts_voice, ENGLISH);
    }

    #[test]
    fn chatgpt_and_claude_code_require_ready_state() {
        let mut s = Settings { ai_provider: "chatgpt".into(), ..Settings::default() };
        let mut f = Flow::new(&s, false);
        assert_eq!(f.provider, "chatgpt");
        f.next(false).unwrap();
        assert_eq!(f.next(false), Err("Sign in to ChatGPT and enable plan usage"));
        f.next(true).unwrap();
        assert_eq!(f.step, Step::Options);

        s.ai_provider = "claude_code".into();
        let mut f2 = Flow::new(&s, false);
        f2.next(false).unwrap();
        assert_eq!(f2.next(false), Err("Sign in to Claude Code CLI first"));
        f2.next(true).unwrap();
        assert_eq!(f2.step, Step::Options);
    }

    #[test]
    fn finishing_with_setup_completed_keeps_existing_choices() {
        let mut s = Settings {
            setup_completed: true,
            ai_provider: "claude".into(),
            stt_engine: "parakeet".into(),
            tts_voice: "uk_UA-lada-x_low".into(),
            shell_mode: "assistant".into(),
            ..Settings::default()
        };
        let mut f = Flow::new(&s, true);
        assert_eq!(f.engine.as_deref(), Some("parakeet"));
        assert_eq!(f.provider, "claude");
        f.next(false).unwrap();
        f.next(true).unwrap();
        f.next(true).unwrap();
        assert_eq!(f.step, Step::Done);
        f.apply(&mut s);
        assert!(s.setup_completed);
        assert_eq!(s.stt_engine, "parakeet");
        assert_eq!(s.ai_provider, "claude");
        assert_eq!(s.tts_voice, "uk_UA-lada-x_low");
        assert_eq!(s.shell_mode, "assistant");
    }
}
