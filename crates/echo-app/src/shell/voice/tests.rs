//! A spoken request through the real router with a fake model; no devices, files or network.

use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use echo_brain::{
    http::CancelToken,
    providers::{ChatEvent, ChatRequest, ModelInfo, Provider, ProviderError},
    stream::StreamEvent,
};

use super::*;
use crate::shell::{
    chat::provider::Factory,
    pill_brain::{run_query, Outcome, Query},
};

struct Fake(&'static str);

impl Provider for Fake {
    fn id(&self) -> &str {
        "fake"
    }
    fn stream(&self, _req: &ChatRequest, _cancel: CancelToken) -> Receiver<ChatEvent> {
        let (tx, rx) = mpsc::channel();
        tx.send(StreamEvent::Delta(self.0.into())).unwrap();
        tx.send(StreamEvent::Done { usage: None }).unwrap();
        rx
    }
    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(Vec::new())
    }
}

fn ask(text: &str, answer: &'static str) -> Outcome {
    let factory: Factory = Arc::new(move |_, _| Ok(Arc::new(Fake(answer)) as Arc<dyn Provider>));
    let settings = Settings::default();
    let query = Query {
        text,
        voice: true,
        settings: &settings,
        factory: &factory,
        apps: &[],
        projects: &[],
        workflows: &[],
        history: &[],
    };
    run_query(query, Arc::new(|_| {}), &CancelToken::new()).0
}

#[test]
fn a_spoken_question_gets_an_answer_that_is_said_when_short() {
    let Outcome::Text(text) = ask("чому небо блакитне", "**Розсіювання** світла.")
    else {
        panic!("no text")
    };
    let s = Settings::default();
    assert_eq!(speech_for(&s, &VoiceReply::Text(text)).as_deref(), Some("Розсіювання світла."));
    assert_eq!(speech_for(&s, &VoiceReply::Text("word ".repeat(20))), None);
}

#[test]
fn an_action_is_announced_only_with_always() {
    let mut s = Settings::default();
    assert_eq!(speech_for(&s, &VoiceReply::Performed), None);
    s.speak_replies = "always".into();
    assert!(speech_for(&s, &VoiceReply::Performed).is_some());
    s.speak_replies = "never".into();
    assert_eq!(speech_for(&s, &VoiceReply::Text("ok".into())), None);
}

#[test]
fn the_bar_pill_follows_the_phases() {
    let mut bar = PillInputs::default();
    assert!(!show_on_bar(None, None, &mut bar));
    let view = |phase| View { phase, level: 0.5, text: "boom".into() };
    let listening = view(Phase::Listening);
    assert!(show_on_bar(Some(&listening), None, &mut bar));
    assert_eq!(bar.listening, Some(0.5));
    assert!(!show_on_bar(Some(&listening), Some(&listening), &mut bar));
    let louder = View { level: 0.8, ..listening.clone() };
    assert!(show_on_bar(Some(&louder), Some(&listening), &mut bar));
    assert_eq!(bar.listening, Some(0.8));
    let thinking = view(Phase::Transcribing);
    show_on_bar(Some(&thinking), Some(&louder), &mut bar);
    assert!(bar.thinking && bar.listening.is_none());
    let speaking = view(Phase::Speaking);
    show_on_bar(Some(&speaking), Some(&thinking), &mut bar);
    assert!(bar.speaking && !bar.thinking);
    let failed = view(Phase::Failed);
    show_on_bar(Some(&failed), Some(&speaking), &mut bar);
    assert_eq!(bar.error.as_deref(), Some("boom"));
    show_on_bar(None, Some(&failed), &mut bar);
    assert_eq!(bar, PillInputs::default());
    assert!(!show_on_bar(None, None, &mut bar));
}

#[test]
fn only_a_worded_answer_goes_to_the_chat_and_only_when_asked_for() {
    let on = echo_core::settings::Settings::default();
    let off = echo_core::settings::Settings { open_chat_on_reply: false, ..on.clone() };
    let text = super::VoiceReply::Text("a".into());
    let asked = Some("q".to_string());
    let handoff = super::chat_handoff(&on, asked.clone(), &text).unwrap();
    assert_eq!((handoff.prompt.as_str(), handoff.answer.as_str()), ("q", "a"));
    assert!(super::chat_handoff(&off, asked.clone(), &text).is_none());
    assert!(super::chat_handoff(&on, asked, &super::VoiceReply::Performed).is_none());
    assert!(super::chat_handoff(&on, None, &text).is_none());
}
