mod condense;
mod prompts;
#[cfg(test)]
mod tests;

use std::fmt;
use std::io;
use std::sync::{Arc, Mutex};

use echo_core::i18n::Language;
use echo_core::privacy::{cloud_provider, Detector, Engine as PrivacyEngine, Entity, ModelError as PrivacyError};

use crate::http::CancelToken;
use crate::providers::ProviderError;
use crate::router::LlmClient;

pub use condense::{
    condense, condense_for_lang, prepare_recording_prompt, split_utterances, CondenseResult, RecordingPromptRequest,
};
pub use prompts::{
    build_prompt_from_text, build_recording_prompt, build_recording_prompt_for_lang, format_transcript,
    format_transcript_for_lang, recording_task, recording_task_for_lang, transcript_limit, TranscriptMeta,
    TranscriptSegment, TranscriptTrack, SPECIFICATION_PROMPT_EN, SPECIFICATION_PROMPT_UK, SUMMARY_PROMPT_EN,
    SUMMARY_PROMPT_UK,
};

#[derive(Debug)]
pub enum SummaryError {
    Cancelled,
    Message(String),
    Io(io::Error),
    Provider(ProviderError),
    Privacy(PrivacyError),
}

impl fmt::Display for SummaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Message(msg) => f.write_str(msg),
            Self::Io(err) => err.fmt(f),
            Self::Provider(err) => err.fmt(f),
            Self::Privacy(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for SummaryError {}

impl From<io::Error> for SummaryError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<ProviderError> for SummaryError {
    fn from(err: ProviderError) -> Self {
        if matches!(err, ProviderError::Cancelled) {
            Self::Cancelled
        } else {
            Self::Provider(err)
        }
    }
}

impl From<PrivacyError> for SummaryError {
    fn from(err: PrivacyError) -> Self {
        if matches!(err, PrivacyError::Cancelled) {
            Self::Cancelled
        } else {
            Self::Privacy(err)
        }
    }
}

pub trait SummaryGenerator: Send + Sync {
    fn generate(&self, prompt: &str, cancel: &CancelToken) -> Result<String, SummaryError>;
}

pub struct LlmSummaryGenerator {
    client: Arc<dyn LlmClient>,
    lang: Language,
}

impl LlmSummaryGenerator {
    pub fn new(client: Arc<dyn LlmClient>, lang: Language) -> Self {
        Self { client, lang }
    }
}

impl SummaryGenerator for LlmSummaryGenerator {
    fn generate(&self, prompt: &str, cancel: &CancelToken) -> Result<String, SummaryError> {
        let resp = self.client.generate(prompt, &[], self.lang, cancel)?;
        Ok(resp.text_response)
    }
}

pub type PrivacyDetector<'a> = dyn FnMut(&str) -> Result<Vec<Entity>, PrivacyError> + Send + 'a;

pub struct PrivacySummaryGenerator<'a, G: SummaryGenerator + ?Sized> {
    inner: &'a G,
    engine: Mutex<&'a mut PrivacyEngine>,
    anonymize_cloud: bool,
    extras: Vec<String>,
    detector: Mutex<Option<&'a mut PrivacyDetector<'a>>>,
}

impl<'a, G: SummaryGenerator + ?Sized> PrivacySummaryGenerator<'a, G> {
    pub fn new(
        inner: &'a G,
        engine: &'a mut PrivacyEngine,
        provider: &str,
        anonymize: bool,
        extras: Vec<String>,
        detector: Option<&'a mut PrivacyDetector<'a>>,
    ) -> Self {
        Self {
            inner,
            engine: Mutex::new(engine),
            anonymize_cloud: anonymize && cloud_provider(provider),
            extras,
            detector: Mutex::new(detector),
        }
    }
}

impl<G: SummaryGenerator + ?Sized> SummaryGenerator for PrivacySummaryGenerator<'_, G> {
    fn generate(&self, prompt: &str, cancel: &CancelToken) -> Result<String, SummaryError> {
        if cancel.is_cancelled() {
            return Err(SummaryError::Cancelled);
        }
        let outbound = if self.anonymize_cloud {
            let mut engine = self.engine.lock().unwrap_or_else(|e| e.into_inner());
            let mut det_guard = self.detector.lock().unwrap_or_else(|e| e.into_inner());
            let masked = if let Some(f) = det_guard.as_deref_mut() {
                let mut adapter = |chunk: &str| f(chunk);
                let det: &mut Detector<'_> = &mut adapter;
                engine.apply(prompt, &self.extras, Some(det))?
            } else {
                engine.apply(prompt, &self.extras, None)?
            };
            masked.text
        } else {
            prompt.to_string()
        };
        let reply = self.inner.generate(&outbound, cancel)?;
        if self.anonymize_cloud {
            let engine = self.engine.lock().unwrap_or_else(|e| e.into_inner());
            Ok(engine.restore(&reply))
        } else {
            Ok(reply)
        }
    }
}
