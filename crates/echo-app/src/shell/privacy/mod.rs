//! What leaves for a cloud model: found by patterns, rules and a local model, replaced, and
//! (for recordings) shown to the user first. Nothing here writes text to the log.

mod page;
mod review;
#[cfg(test)]
mod tests;

pub use page::{render, PreviewPage};
pub use review::{Answer, Desk};

use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

use echo_brain::{http::CancelToken, llama::LOCAL_MODEL_ID, privacy::HttpTransport};
use echo_core::{
    chat::ChatMessage,
    i18n::tr,
    privacy::{self, detect_local, store, Endpoint, Engine, LocalConfig, MaskedResult, ModelError},
    settings::Settings,
};
use echo_platform::warn;

use crate::shell::chat::provider;

/// Keeps a pattern from matching across two separately sent texts.
const SEPARATOR: &str = "\n\u{1}\n";

#[derive(Debug, PartialEq)]
pub enum Denied {
    /// The user said no: nothing is sent to anyone.
    Cancelled,
    Failed(String),
}

impl Denied {
    pub fn message(&self) -> String {
        match self {
            Denied::Cancelled => tr("Sending cancelled").into(),
            Denied::Failed(m) => m.clone(),
        }
    }
}

impl From<ModelError> for Denied {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::Cancelled => Denied::Cancelled,
            e => Denied::Failed(e.to_string()),
        }
    }
}

/// A request with private fragments replaced.
pub struct Masked {
    pub history: Vec<ChatMessage>,
    pub prompt: String,
    /// The map to restore the answer with, and the detector's warning.
    pub map: MaskedResult,
}

struct Review {
    desk: Arc<Desk>,
    /// The recording: an approval is remembered per recording.
    scope: String,
}

/// One map for one request, or for one recording when it has a folder.
pub struct Masker {
    settings: Settings,
    engine: Mutex<Result<Engine, String>>,
    folder: Option<std::path::PathBuf>,
    review: Option<Review>,
    answered: AtomicBool,
}

/// The recording a chat is about, if any.
pub fn recording_of(history: &[ChatMessage]) -> Option<String> {
    let message = history.iter().find(|m| m.widget_type == "recording")?;
    let id = message.widget_data.get("recording_id")?.as_str()?;
    Some(id.to_string())
}

impl Masker {
    /// For a request that has nowhere to keep its map and, as before, no preview.
    pub fn new(settings: &Settings) -> Arc<Self> {
        Arc::new(Self {
            settings: settings.clone(),
            engine: Mutex::new(Ok(Engine::default())),
            folder: None,
            review: None,
            answered: AtomicBool::new(false),
        })
    }

    /// For anything about a recording: the map lives in its folder and the user reviews the
    /// text first, when the setting asks for it.
    pub fn for_recording(settings: &Settings, folder: &Path, desk: Arc<Desk>) -> Arc<Self> {
        // The parser's message may quote the file, so it is neither logged nor shown.
        let engine = store::load(folder).map(Engine::from_state).map_err(|_| {
            warn!("privacy: cannot read the recording's map");
            tr("Cannot read the anonymization map").to_string()
        });
        let scope = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        Arc::new(Self {
            settings: settings.clone(),
            engine: Mutex::new(engine),
            folder: Some(folder.to_path_buf()),
            review: settings.privacy_preview.then_some(Review { desk, scope }),
            answered: AtomicBool::new(false),
        })
    }

    /// The masker of a chat: the recording's one when the chat is about a recording.
    pub fn for_chat(settings: &Settings, data_dir: &Path, recording: Option<&str>) -> Arc<Self> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        match recording.filter(|id| !id.is_empty() && id.chars().all(plain)) {
            Some(id) => Self::for_recording(settings, &data_dir.join("recordings").join(id), Desk::global()),
            None => Self::new(settings),
        }
    }

    /// A model answered a request masked here.
    pub fn note_answer(&self) {
        self.answered.store(true, Ordering::Relaxed);
    }

    pub fn answered(&self) -> bool {
        self.answered.load(Ordering::Relaxed)
    }

    fn with_engine<T>(&self, f: impl FnOnce(&mut Engine) -> Result<T, Denied>) -> Result<T, Denied> {
        let mut engine = self.engine.lock().unwrap_or_else(|e| e.into_inner());
        match engine.as_mut() {
            Ok(engine) => f(engine),
            Err(e) => Err(Denied::Failed(e.clone())),
        }
    }

    fn save(&self, engine: &Engine) -> Result<(), Denied> {
        // A chat can outlive its recording: do not bring the deleted folder back.
        let Some(folder) = self.folder.as_ref().filter(|f| f.is_dir()) else { return Ok(()) };
        store::save(folder, engine.local_state())
            .map_err(|e| Denied::Failed(format!("{}: {e}", tr("Cannot save the anonymization map"))))
    }

    /// Patterns, rules and the configured local model over `source`.
    fn discover(&self, source: &str, cached: bool, cancel: &CancelToken) -> Result<MaskedResult, Denied> {
        let (config, builtin) = model_config(&self.settings);
        let mut transport = HttpTransport::new(cancel.clone(), builtin);
        let mut detect = |chunk: &str| detect_local(&config, chunk, &mut transport);
        self.with_engine(|engine| {
            let found = if cached {
                engine.prepare_with_cancel(source, &[], Some(&mut detect), &|| cancel.is_cancelled())
            } else {
                engine.apply(source, &[], Some(&mut detect))
            }?;
            self.save(engine)?;
            Ok(found)
        })
    }

    /// Asks the user about `compose(map)`; added words change the map.
    fn confirm(&self, compose: &dyn Fn(&Engine) -> String, warning: &str, cancel: &CancelToken) -> Result<(), Denied> {
        let Some(review) = &self.review else { return Ok(()) };
        let text = self.with_engine(|e| Ok(compose(e)))?;
        let mut add = |word: &str| {
            self.with_engine(|engine| {
                engine.add_word(word);
                self.save(engine)?;
                Ok(compose(engine))
            })
            .map_err(|e| e.message())
        };
        if review.desk.review(&review.scope, text, warning, cancel, &mut add) {
            Ok(())
        } else {
            Err(Denied::Cancelled)
        }
    }

    /// Masks a chat request: one map and one model pass over everything that is sent.
    pub fn request(&self, history: &[ChatMessage], prompt: &str, cancel: &CancelToken) -> Result<Masked, Denied> {
        let texts: Vec<&str> = history.iter().map(|m| m.content.as_str()).chain([prompt]).collect();
        // Patterns text by text first: they never depend on how the texts are joined.
        self.with_engine(|engine| {
            for text in &texts {
                engine.apply(text, &[], None)?;
            }
            Ok(())
        })?;
        let mut map = self.discover(&texts.join(SEPARATOR), false, cancel)?;
        let warning = std::mem::take(&mut map.warning);
        self.confirm(
            &|engine| {
                let m = &engine.local_state().map;
                let mut out = String::new();
                for message in history {
                    out.push_str(&format!("{}: {}\n", message.role, privacy::replace(&message.content, m)));
                }
                out.push_str(&format!("\n{}\n{}", tr("Question:"), privacy::replace(prompt, m)));
                out
            },
            &warning,
            cancel,
        )?;
        self.with_engine(|engine| {
            let m = engine.local_state().map.clone();
            let mut sent = history.to_vec();
            for message in &mut sent {
                message.content = privacy::replace(&message.content, &m);
            }
            map.text = privacy::replace(prompt, &m);
            map.map = m;
            map.warning = warning.clone();
            Ok(Masked { history: sent, prompt: map.text.clone(), map: map.clone() })
        })
    }

    /// Masks a whole transcript, with the question and the chat about it, under one map and
    /// asks the user once. The result's map is for all of them.
    pub fn recording(
        &self,
        transcript: &str,
        question: &str,
        history: &[ChatMessage],
        cancel: &CancelToken,
    ) -> Result<MaskedResult, Denied> {
        // The transcript alone first: it comes from the cache when nothing changed.
        let mut found = self.discover(transcript, true, cancel)?;
        let mut warning = found.warning.clone();
        let mut rest: Vec<&str> = history.iter().map(|m| m.content.as_str()).collect();
        if !history.is_empty() || !question.is_empty() {
            rest.push(question);
            self.with_engine(|engine| {
                for text in &rest {
                    engine.apply(text, &[], None)?;
                }
                Ok(())
            })?;
            let more = self.discover(&rest.join(SEPARATOR), false, cancel)?;
            if warning.is_empty() {
                warning = more.warning;
            }
        }
        self.confirm(
            &|engine| {
                let m = &engine.local_state().map;
                let mut out = privacy::replace(transcript, m);
                out.push_str(&format!("\n\n{}\n{}", tr("Question:"), privacy::replace(question, m)));
                for message in history {
                    out.push_str(&format!("\n{}: {}", message.role, privacy::replace(&message.content, m)));
                }
                out
            },
            &warning,
            cancel,
        )?;
        self.with_engine(|engine| {
            found.map = engine.local_state().map.clone();
            found.text = privacy::replace(transcript, &found.map);
            found.warning = warning.clone();
            Ok(found.clone())
        })
    }

    /// Patterns, rules and what is already known; for a chat title.
    pub fn known(&self, text: &str) -> Result<MaskedResult, Denied> {
        self.with_engine(|engine| Ok(engine.apply(text, &[], None)?))
    }
}

/// The engine chosen in the settings, with the endpoints of the chat providers.
fn model_config(s: &Settings) -> (LocalConfig, Option<Arc<echo_brain::llama::LlamaServer>>) {
    // Tests and `ECHO_TEST` runs never talk to the user's own servers on the default ports.
    let endpoint = |url: &str, default: &str, model: &str| Endpoint {
        url: if provider::offline() && url == default { String::new() } else { url.into() },
        model: model.into(),
        unavailable_reason: None,
    };
    let defaults = Settings::default();
    let mut config = LocalConfig {
        provider: s.privacy_provider.clone(),
        ollama: endpoint(&s.ollama_endpoint, &defaults.ollama_endpoint, &s.ollama_model),
        lmstudio: endpoint(&s.lmstudio_endpoint, &defaults.lmstudio_endpoint, &s.lmstudio_model),
        local: Endpoint::default(),
    };
    let mut builtin = None;
    if matches!(s.privacy_provider.as_str(), "" | "auto" | "local") {
        match provider::local_server(s) {
            Ok(server) => {
                // The real address comes with the lease; this one only passes validation.
                config.local =
                    Endpoint { url: "http://127.0.0.1".into(), model: LOCAL_MODEL_ID.into(), ..Default::default() };
                builtin = Some(server);
            }
            Err(reason) => config.local.unavailable_reason = Some(reason.replace('\n', "; ")),
        }
    }
    (config, builtin)
}
