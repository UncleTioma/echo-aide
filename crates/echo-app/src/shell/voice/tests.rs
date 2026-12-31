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
    assert!(super::chat_handoff(&on, asked.clone(), &super::VoiceReply::Performed).is_none());
    assert!(super::chat_handoff(&on, asked, &super::VoiceReply::Failed("err".into())).is_none());
    assert!(super::chat_handoff(&on, None, &text).is_none());
}

#[test]
fn voice_sync_sends_worded_reply_to_chat_without_pill_card_and_keeps_errors_and_widgets() {
    if std::env::var_os("ECHO_TEST").is_none() {
        return;
    }
    use crate::shell::pill_brain::Reply;
    use echo_core::{
        screen_side::{Dock, Rect as PxRect},
        widgets::Widget,
    };
    use echo_voice::recorder::RecordingActivity;

    struct TempDir(std::path::PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = TempDir(std::env::temp_dir().join(format!("echo-voice-sync-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    settings_store::save(&dir.0, &Settings { open_chat_on_reply: true, ..Settings::default() }).unwrap();

    let gfx = Gfx::new().expect("gfx");
    let theme = Theme::dark();
    let area = PxRect::new(0, 0, 1920, 1080);
    let card = PxRect::new(0, 1016, 1920, 1080);
    let pill_rect = PxRect::new(200, 1026, 436, 1070);
    let anchor = Anchor { pill: pill_rect, card, area, dock: Dock::Bottom, scale: 1.0 };
    let mut voice = Voice::new(&dir.0, RecordingActivity::default());
    let mut pill = PillWindow::new(&dir.0).unwrap();
    let mut bar = PillInputs::default();

    // Worded reply goes to chat on the persisted session with no pill card.
    voice.asked = Some((1, "why".into()));
    pill.voice_ask(1, "why".into(), true);
    let id = pill.test_live_id().unwrap();
    pill.handle_test_reply(Reply::Done { id, text: "because".into(), session: Some("sess-1".into()) });
    voice.sync(Sync { gfx: &gfx, theme: &theme, anchor: Some(anchor) }, Some(&mut pill), &mut bar);
    assert!(!pill.covers_pill());
    assert_eq!(voice.take_chat_handoff(), Some(ChatHandoff { prompt: "why".into(), answer: "because".into() }));
    assert_eq!(pill.take_voice_chat_session().as_deref(), Some("sess-1"));

    // Failed reply does not open chat and keeps the card above the pill.
    voice.asked = Some((2, "why".into()));
    pill.voice_ask(2, "why".into(), true);
    let id = pill.test_live_id().unwrap();
    pill.handle_test_reply(Reply::Failed { id, message: "boom".into() });
    voice.sync(Sync { gfx: &gfx, theme: &theme, anchor: Some(anchor) }, Some(&mut pill), &mut bar);
    assert!(voice.take_chat_handoff().is_none());
    assert!(pill.take_voice_chat_session().is_none());
    assert!(pill.covers_pill() && pill.has_test_panel());
    pill.close();

    // Widget reply does not open chat and keeps the widget card above the pill.
    voice.asked = Some((3, "2+2".into()));
    pill.voice_ask(3, "2+2".into(), true);
    let id = pill.test_live_id().unwrap();
    pill.handle_test_reply(Reply::WidgetReady {
        id,
        widget: Box::new(Widget::Calculator { expression: "2+2".into(), result: Some("4".into()) }),
        effect: None,
        settings_changed: false,
    });
    voice.sync(Sync { gfx: &gfx, theme: &theme, anchor: Some(anchor) }, Some(&mut pill), &mut bar);
    assert!(voice.take_chat_handoff().is_none());
    assert!(pill.covers_pill() && pill.has_test_panel());
}
