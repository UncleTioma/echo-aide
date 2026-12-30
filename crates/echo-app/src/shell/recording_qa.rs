//! A question in a recording's chat: the transcript (condensed when too long) goes into the
//! prompt and the chat about it goes as history, as in the old Echo. For a cloud model with
//! anonymization on, all three are masked with the recording's map and reviewed once, before
//! anything, the condensing calls included, leaves the machine.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use echo_brain::{
    http::CancelToken,
    summary::{
        build_prompt_from_text, condense_for_lang, format_transcript_for_lang, recording_task_for_lang,
        LlmSummaryGenerator, TranscriptMeta, TranscriptSegment,
    },
};
use echo_core::{
    chat::ChatMessage,
    i18n::{self, tr},
    privacy::{cloud_provider, MaskedResult},
    provider_chain,
    recordings::{plain_transcript, qa_history},
    resolve,
    settings::Settings,
};
use echo_voice::recorder::{RecorderConfig, RecorderService};

use super::{
    chat::{
        brain::{self, Step, Steps, Trail},
        one_shot_client,
        provider::Factory,
    },
    privacy::{recording_of, Desk, Masker},
    recordings::transcript_of,
};

/// What a chat knows about its recording.
pub struct RecordingChat {
    pub id: String,
    /// The transcript on the chat's card, for when the recording's files are gone.
    pub card: String,
    /// Questions and answers so far.
    pub history: Vec<ChatMessage>,
}

impl RecordingChat {
    pub fn of(messages: &[ChatMessage]) -> Option<Self> {
        let id = recording_of(messages)?;
        let card = messages.iter().find(|m| m.widget_type == "recording").map(|m| m.content.clone())?;
        Some(Self { id, card, history: qa_history(messages) })
    }
}

/// Slash commands run as everywhere; so does a spoken "record" or "stop recording".
pub fn is_command(question: &str, voice: bool) -> bool {
    if question.trim_start().starts_with('/') {
        return true;
    }
    if !voice {
        return false;
    }
    let options = resolve::Options { voice: true, run: true, limit: 8, lang: String::new() };
    let best = resolve::resolve(question, None, &options).best;
    best.strong && matches!(best.id.as_str(), "record_start" | "record_stop")
}

pub struct Ask<'a> {
    pub factory: &'a Factory,
    pub settings: &'a Settings,
    pub provider: &'a str,
    pub data_dir: &'a Path,
    pub chat: &'a RecordingChat,
    pub question: &'a str,
    pub steps: &'a Steps,
    pub trail: &'a Arc<Mutex<Trail>>,
    pub cancel: &'a CancelToken,
}

/// The transcript from the recording's files, or from the card.
enum Source {
    Files(TranscriptMeta, Vec<TranscriptSegment>),
    Card(String),
}

/// Removes the notes of a recording that no longer has a folder.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn source(ask: &Ask<'_>, id: &str) -> Source {
    let service = RecorderService::new(RecorderConfig::new(ask.data_dir.join("recordings")));
    match service.get(id) {
        Ok((meta, segments)) if !segments.is_empty() => {
            let (meta, segments, _) = transcript_of(&meta, &segments);
            Source::Files(meta, segments)
        }
        _ => Source::Card(plain_transcript(&ask.chat.card)),
    }
}

/// Asks about the recording; the answer also streams to `ask.steps`.
pub fn answer(ask: &Ask<'_>) -> Result<String, String> {
    let s = ask.settings;
    let names = provider_chain::names(ask.provider, &s.fallback_provider, s.enable_offline_fallback);
    let cloud = names.iter().find(|n| cloud_provider(n)).map(|n| n.to_string());
    let result = if !s.privacy_anonymize {
        send(ask, s, ask.provider, false)
    } else if cloud_provider(ask.provider) {
        send(ask, s, ask.provider, true)
    } else {
        match cloud {
            None => send(ask, s, ask.provider, false),
            // The local primary alone and unmasked; the cloud gets its own masked, reviewed request.
            Some(cloud) => {
                let alone = Settings { enable_offline_fallback: false, ..s.clone() };
                match send(ask, &alone, ask.provider, false) {
                    Err(_) if !ask.cancel.is_cancelled() => send(ask, s, &cloud, true),
                    result => result,
                }
            }
        }
    };
    let denied = ask.trail.lock().is_ok_and(|t| t.denied);
    if denied {
        return Err(tr("Sending cancelled").into());
    }
    result
}

fn send(ask: &Ask<'_>, settings: &Settings, primary: &str, mask: bool) -> Result<String, String> {
    let lang = i18n::language();
    // The id was read from the chat: only a plain folder name is one.
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    let id = Some(ask.chat.id.as_str()).filter(|id| !id.is_empty() && id.chars().all(plain)).unwrap_or("unknown");
    let folder = ask.data_dir.join("recordings").join(id);
    let mut source = source(ask, id);
    let turns = brain::turns(&ask.chat.history, primary, settings.chat_history_limit, false);
    let (mut history, mut question) = (brain::turn_messages(&turns), ask.question.to_string());
    let mut chain_settings = settings.clone();
    chain_settings.ai_provider = primary.to_string();
    let mut map: Option<MaskedResult> = None;
    if mask {
        // One line per utterance, so no entity spans two of them.
        let text = match &source {
            Source::Files(meta, segments) => segments
                .iter()
                .map(|s| format_transcript_for_lang(meta, std::slice::from_ref(s), lang))
                .collect::<Vec<_>>()
                .join("\n"),
            Source::Card(text) => text.clone(),
        };
        let masker = Masker::for_recording(settings, &folder, Desk::global());
        let found = masker.recording(&text, &question, &history, ask.cancel).map_err(|e| {
            if let (super::privacy::Denied::Cancelled, Ok(mut trail)) = (&e, ask.trail.lock()) {
                trail.denied = true;
            }
            e.message()
        })?;
        match &mut source {
            Source::Files(meta, segments) => {
                segments.iter_mut().for_each(|s| s.text = found.apply(&s.text));
                meta.tracks.iter_mut().for_each(|t| t.label = found.apply(&t.label));
            }
            Source::Card(text) => *text = found.apply(text),
        }
        history.iter_mut().for_each(|m| m.content = found.apply(&m.content));
        question = found.apply(&question);
        if let Ok(mut trail) = ask.trail.lock() {
            trail.warning = found.warning.clone();
        }
        // Everything is masked already; a local fallback gets the same text.
        chain_settings.privacy_anonymize = false;
        map = Some(found);
    }
    let restore = map.filter(|_| settings.privacy_restore_names);
    let masker = Masker::new(&chain_settings);

    let (transcript, draft) = match &source {
        Source::Files(meta, segments) => (format_transcript_for_lang(meta, segments, lang), meta.is_draft),
        Source::Card(text) => (text.clone(), false),
    };
    let (notes_dir, _scratch) = if folder.is_dir() {
        (folder, None)
    } else {
        let dir = std::env::temp_dir().join(format!("echo-notes-{}-{id}", std::process::id()));
        (dir.clone(), Some(Scratch(dir)))
    };
    // Condensing calls stay out of the chat's stream.
    let silent = LlmSummaryGenerator::new(one_shot_client(ask.factory, &chain_settings, &masker)?, lang);
    let condensed = condense_for_lang(&notes_dir, &transcript, primary, lang, Some(&silent), ask.cancel)
        .map_err(|e| e.to_string())?;
    let task = recording_task_for_lang(&question, lang);
    let prompt = build_prompt_from_text(&condensed.text, draft, &task, lang);

    let (out, shown_map) = (ask.steps.clone(), restore.clone());
    let steps: Steps = Arc::new(move |step| match step {
        Step::Attempt(_) if shown_map.is_some() => out(Step::Attempt(shown_map.clone())),
        step => out(step),
    });
    let client =
        brain::chain(ask.factory, &chain_settings, primary, &steps, ask.trail, false, false, &masker)?;
    let response = client
        .generate_with_attachments(&history, &prompt, &[], &[], lang, ask.cancel)
        .map_err(|e| {
            let failure = ask.trail.lock().map(|t| t.failure.clone()).unwrap_or_default();
            if failure.is_empty() {
                e.to_string()
            } else {
                failure
            }
        })?;
    let mut text = response.text_response;
    if let Some(map) = &restore {
        text = map.restore(&text);
    }
    if condensed.condensed {
        text.push_str("\n\n");
        text.push_str(tr("Based on condensed notes of a long conversation"));
    }
    Ok(text)
}

#[cfg(test)]
pub(super) mod tests;
