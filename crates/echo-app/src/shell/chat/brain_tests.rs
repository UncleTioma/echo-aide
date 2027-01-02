//! The chat's router path with fake providers: no network, no keys.

use super::{
    conversation::{Conversation, Todo},
    provider::Factory,
};
use echo_brain::{
    http::{CancelToken, HttpError},
    providers::{ChatEvent, ChatRequest, ModelInfo, Provider, ProviderError},
    stream::StreamEvent,
};
use echo_core::{settings::Settings, slash, widgets::Widget};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// What one provider plays back.
#[derive(Clone)]
enum Play {
    Text(&'static str),
    FailAfter(&'static str),
    Tool(&'static str, &'static str),
    /// Answers with the prompt it got.
    Echo,
}

struct Fake {
    name: String,
    play: Play,
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

impl Provider for Fake {
    fn id(&self) -> &str {
        &self.name
    }
    fn stream(&self, req: &ChatRequest, _cancel: CancelToken) -> Receiver<ChatEvent> {
        let prompt = req.messages.last().map(|m| format!("{:?}", m.parts)).unwrap_or_default();
        self.seen.lock().unwrap().push((self.name.clone(), format!("{:?}", req.messages)));
        let (tx, rx) = mpsc::channel();
        let done = StreamEvent::Done { usage: None };
        let events = match &self.play {
            Play::Text(t) => vec![StreamEvent::Delta((*t).into()), done],
            Play::FailAfter(t) => vec![
                StreamEvent::Delta((*t).into()),
                StreamEvent::Error(HttpError::Network("connection refused".into())),
            ],
            Play::Tool(name, args) => vec![
                StreamEvent::ToolCall { index: 0, id: None, name: Some((*name).into()), arguments: (*args).into() },
                done,
            ],
            Play::Echo => {
                let at = prompt.find("[EMAIL_1]").map_or("nothing", |_| "[EMAIL_1]");
                vec![StreamEvent::Delta(format!("wrote to {at}")), done]
            }
        };
        for event in events {
            let _ = tx.send(event);
        }
        rx
    }
    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(Vec::new())
    }
}

type Seen = Arc<Mutex<Vec<(String, String)>>>;

fn factory(plays: Vec<(&'static str, Play)>) -> (Factory, Seen) {
    let seen: Seen = Seen::default();
    let log = seen.clone();
    let factory: Factory = Arc::new(move |name, _| {
        let play = plays.iter().find(|p| p.0 == name).ok_or_else(|| format!("no key for {name}"))?.1.clone();
        Ok(Arc::new(Fake { name: name.into(), play, seen: log.clone() }))
    });
    (factory, seen)
}

fn settings() -> Settings {
    Settings { ai_provider: "gemini".into(), fallback_provider: "ollama".into(), ..Settings::default() }
}

fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-chat-route-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ask(name: &str, settings: Settings, factory: Factory, text: &str) -> (Conversation, PathBuf) {
    let dir = home(name);
    let mut c = Conversation::open(&dir, settings, factory).unwrap();
    c.send(text, Vec::new()).unwrap();
    let started = Instant::now();
    while c.is_busy() {
        assert!(started.elapsed() < Duration::from_secs(10), "no answer");
        std::thread::sleep(Duration::from_millis(5));
        c.poll();
    }
    (c, dir)
}

#[test]
fn a_failing_primary_is_replaced_by_the_fallback_and_says_so() {
    let (f, _) = factory(vec![("gemini", Play::FailAfter("half ")), ("ollama", Play::Text("whole answer"))]);
    let (c, dir) = ask("fallback", settings(), f, "why is the sky blue");
    let last = c.messages().last().unwrap();
    assert_eq!(last.content, "whole answer");
    assert_eq!(last.answered_by, "ollama");
    assert!(last.fallback_notice.contains("Gemini"), "{}", last.fallback_notice);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_primary_without_a_key_falls_back_and_without_fallback_reports_it() {
    let (f, _) = factory(vec![("ollama", Play::Text("local words"))]);
    let (c, dir) = ask("nokey", settings(), f.clone(), "why is the sky blue");
    assert_eq!(c.messages().last().unwrap().content, "local words");
    let _ = std::fs::remove_dir_all(dir);
    let off = Settings { enable_offline_fallback: false, ..settings() };
    let (c, dir) = ask("nofallback", off, f, "why is the sky blue");
    let last = c.messages().last().unwrap();
    assert_eq!(last.kind, "error");
    assert!(last.content.contains("no key for gemini"), "{}", last.content);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn private_data_is_masked_for_the_cloud_and_restored_in_the_answer() {
    let (f, seen) = factory(vec![("gemini", Play::Echo)]);
    let s = Settings { privacy_anonymize: true, ..settings() };
    let (c, dir) = ask("masked", s, f, "tell me about bob@example.com please");
    assert!(seen.lock().unwrap().iter().all(|(_, sent)| !sent.contains("bob@example.com")));
    let last = c.messages().last().unwrap();
    assert_eq!(last.content, "wrote to bob@example.com");
    assert!(!last.fallback_notice.is_empty(), "the missing detector is reported");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_slash_command_runs_without_any_provider() {
    let (f, seen) = factory(vec![]);
    let (mut c, dir) = ask("slash", settings(), f, "/wt");
    let todo = c.take_todo();
    assert!(matches!(todo.as_slice(), [Todo::Launch(slash::Action::OpenTerminal)]));
    assert_eq!(c.messages().last().unwrap().kind, "text");
    assert!(seen.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_model_tool_call_becomes_a_saved_widget() {
    let (f, _) = factory(vec![("gemini", Play::Tool("ping", r#"{"target":"example.com"}"#))]);
    let (mut c, dir) = ask("tool", settings(), f, "check that example.com answers");
    let todo = c.take_todo();
    assert!(matches!(
        todo.as_slice(),
        [Todo::Widget {
            widget: Widget::Terminal { status: echo_core::widgets::TermStatus::Ready, .. },
            effect: None,
            ..
        }]
    ));
    let last = c.messages().last().unwrap();
    assert_eq!(last.kind, "widget");
    assert!(serde_json::from_str::<Widget>(&last.content).is_ok());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_document_reaches_the_model_as_text_and_never_the_cloud_when_anonymizing() {
    let attach = |name: &str, settings: Settings, factory: Factory| {
        let dir = home(name);
        let path = dir.join("r.docx");
        std::fs::write(&path, echo_docs::export_docx("t", "secret figure 42", 0)).unwrap();
        let file = echo_core::chat::FileAttachment {
            name: "r.docx".into(),
            path: path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let mut c = Conversation::open(&dir, settings, factory).unwrap();
        c.send("sum it up", vec![file]).unwrap();
        let started = Instant::now();
        while c.is_busy() {
            assert!(started.elapsed() < Duration::from_secs(10), "no answer");
            std::thread::sleep(Duration::from_millis(5));
            c.poll();
        }
        let _ = std::fs::remove_dir_all(dir);
    };
    let (f, seen) = factory(vec![("gemini", Play::Text("ok"))]);
    attach("doc", settings(), f);
    assert!(seen.lock().unwrap().iter().any(|(_, sent)| sent.contains("secret figure 42")));

    let (f, seen) = factory(vec![("gemini", Play::Text("ok"))]);
    attach("doc-private", Settings { privacy_anonymize: true, enable_offline_fallback: false, ..settings() }, f);
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn model_tool_calls_with_numbers_and_dispatch_actions_become_widgets() {
    let (f, _) = factory(vec![("gemini", Play::Tool("weather", r#"{"city":"London"}"#))]);
    let (mut c, dir) = ask("tool-weather", settings(), f, "weather in London");
    assert!(matches!(c.take_todo().as_slice(), [Todo::Widget { widget: Widget::Weather { .. }, .. }]));
    let _ = std::fs::remove_dir_all(dir);

    let (f, _) = factory(vec![("gemini", Play::Tool("currency", r#"{"amount":100,"from":"USD","to":"UAH"}"#))]);
    let (mut c, dir) = ask("tool-currency", settings(), f, "convert 100 USD to UAH");
    assert!(matches!(c.take_todo().as_slice(), [Todo::Widget { widget: Widget::Currency { .. }, .. }]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ask_and_launch_commands_in_chat_do_not_return_stub_not_yet_errors() {
    let (f, _) = factory(vec![("gemini", Play::Text("42 is the answer"))]);
    let (c, dir) = ask("ask-cmd", settings(), f, "/ask what is the answer");
    assert_eq!(c.messages().last().unwrap().content, "42 is the answer");
    let _ = std::fs::remove_dir_all(dir);

    let (f, _) = factory(vec![]);
    let (c, dir) = ask("unknown-cmd", settings(), f, "/totally_unknown_cmd");
    let err = &c.messages().last().unwrap().content;
    assert!(!err.contains("from the chat yet"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_screen_request_keeps_its_title_in_the_chat_and_sends_the_prompt_with_the_picture() {
    let dir = home("screen");
    let (factory, seen) = factory(vec![("gemini", Play::Text("A window"))]);
    let mut chat = Conversation::open(&dir, settings(), factory).unwrap();
    let path = dir.join("screen-1.png");
    std::fs::write(&path, super::screen_tab::sample_image().encode_png().unwrap()).unwrap();
    let file = echo_core::chat::FileAttachment {
        name: "screen-1.png".into(),
        path: path.to_string_lossy().into_owned(),
        mime_type: "image/png".into(),
        size: 1,
    };
    chat.send_as("Screenshot analysis", Some("FULL-PROMPT-42"), vec![file]).unwrap();
    let start = Instant::now();
    while chat.is_busy() && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(5));
        chat.poll();
    }
    let shown: Vec<_> = chat.messages().map(|m| m.content.clone()).collect();
    assert_eq!(shown, ["Screenshot analysis", "A window"]);
    assert!(seen.lock().unwrap().iter().any(|(_, sent)| sent.contains("FULL-PROMPT-42")));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn model_launch_destinations_become_confirmation_cards_in_chat() {
    for (name, args) in [("browser", r#"{"url":"https://example.com"}"#), ("rdp", r#"{"host":"desktop.example.com"}"#)]
    {
        let (f, _) = factory(vec![("gemini", Play::Tool(name, args))]);
        let (mut c, dir) = ask(name, settings(), f, "please choose a destination for this task");
        assert!(matches!(
            c.take_todo().as_slice(),
            [Todo::Widget { widget: Widget::LaunchConfirmation { .. }, effect: None, .. }]
        ));
        let _ = std::fs::remove_dir_all(dir);
    }
}
