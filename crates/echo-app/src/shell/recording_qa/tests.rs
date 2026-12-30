//! A fake provider notes every request and a mock local model finds the made-up names.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use echo_brain::{
    http::{CancelToken, HttpError},
    providers::{ChatEvent, ChatRequest, ModelInfo, Provider, ProviderError},
    stream::StreamEvent,
};
use echo_core::{chat::ChatMessage, recordings::transcript_markdown, settings::Settings};
use echo_voice::recorder::{Meta, Segment, Status, Track};

use super::{answer, is_command, Ask, RecordingChat};
use crate::shell::{
    chat::{brain::Trail, Factory},
    privacy::{Answer, Desk},
};

const ID: &str = "20261227-120000-ab01";
const MAIL: &str = "john_doe@example.com";
const PHONE: &str = "+380 67 123 45 67";
const SECRETS: [&str; 4] = [MAIL, PHONE, "Зоряна", "Богдан"];

pub(in crate::shell) type Sent = Arc<Mutex<Vec<(String, String)>>>;

struct Spy {
    name: String,
    fail: bool,
    sent: Sent,
}

impl Provider for Spy {
    fn id(&self) -> &str {
        "fake"
    }
    fn stream(&self, req: &ChatRequest, _cancel: CancelToken) -> Receiver<ChatEvent> {
        self.sent.lock().unwrap().push((self.name.clone(), format!("{req:?}")));
        let (tx, rx) = mpsc::channel();
        if self.fail {
            let _ = tx.send(StreamEvent::Error(HttpError::Protocol("down".into())));
        } else {
            let _ = tx.send(StreamEvent::Delta("Answer for [EMAIL_1]".into()));
            let _ = tx.send(StreamEvent::Done { usage: None });
        }
        rx
    }
    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(Vec::new())
    }
}

/// Providers named in `down` fail after noting the request.
pub(in crate::shell) fn spies(down: &'static [&'static str]) -> (Factory, Sent) {
    let sent: Sent = Arc::default();
    let log = sent.clone();
    let factory: Factory =
        Arc::new(move |name, _| Ok(Arc::new(Spy { name: name.into(), fail: down.contains(&name), sent: log.clone() })));
    (factory, sent)
}

/// A mock Ollama that always finds the two made-up people.
fn model() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let content = r#"{"entities":[{"text":"Зоряна","type":"PERSON"},{"text":"Богдан","type":"PERSON"}]}"#;
    let body = serde_json::json!({"message": {"content": content}}).to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap_or(0);
                }
            }
            let _ = reader.read_exact(&mut vec![0; length]);
            let _ =
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    url
}

fn lines() -> String {
    format!("write to {MAIL} or call {PHONE}, says Зоряна")
}

/// A data folder with one recording of `repeat` utterances.
fn recorded(name: &str, repeat: usize) -> PathBuf {
    let data = std::env::temp_dir().join(format!("echo-qa-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let dir = data.join("recordings").join(ID);
    std::fs::create_dir_all(&dir).unwrap();
    let meta = Meta {
        id: ID.into(),
        status: Status::Done,
        tracks: vec![
            Track { id: "mic".into(), label: "Богдан".into(), ..Track::default() },
            Track { id: "sys".into(), label: "Others".into(), ..Track::default() },
        ],
        ..Meta::default()
    };
    let segments: Vec<Segment> = (0..repeat)
        // Turns alternate, so no utterance grows past what condensing can split.
        .map(|i| Segment {
            track: ["mic", "sys"][i % 2].into(),
            start_ms: i as i64 * 1000,
            end_ms: i as i64 * 1000 + 900,
            text: lines(),
        })
        .collect();
    std::fs::write(dir.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
    std::fs::write(dir.join("transcript.json"), serde_json::to_vec(&segments).unwrap()).unwrap();
    data
}

fn chat(history: &[ChatMessage]) -> RecordingChat {
    let card = transcript_markdown(&format!("[00:00:00] Богдан: {}", lines()));
    let mut message =
        ChatMessage { role: "assistant".into(), content: card, kind: "recording".into(), ..Default::default() };
    message.widget_type = "recording".into();
    message.widget_data.insert("recording_id".into(), ID.into());
    let mut messages = vec![message];
    messages.extend_from_slice(history);
    RecordingChat::of(&messages).unwrap()
}

fn settings(provider: &str, anonymize: bool) -> Settings {
    Settings {
        ai_provider: provider.into(),
        fallback_provider: "local".into(),
        enable_offline_fallback: false,
        privacy_anonymize: anonymize,
        privacy_provider: "ollama".into(),
        ollama_endpoint: model(),
        ..Settings::default()
    }
}

fn ask(
    factory: &Factory,
    settings: &Settings,
    data: &std::path::Path,
    chat: &RecordingChat,
    question: &str,
) -> Result<String, String> {
    answer(&Ask {
        factory,
        settings,
        provider: &settings.ai_provider,
        data_dir: data,
        chat,
        question,
        steps: &(Arc::new(|_| {}) as _),
        trail: &Arc::new(Mutex::new(Trail::default())),
        cancel: &CancelToken::new(),
    })
}

/// Answers the preview that holds `marker`, returning what it showed.
fn review(marker: &str, reply: Answer) -> String {
    let desk = Desk::global();
    let started = Instant::now();
    loop {
        if let Some(view) = desk.current().filter(|v| v.text.contains(marker)) {
            desk.answer(view.id, reply);
            return view.text;
        }
        // A guard against hanging, not a speed claim: a long recording takes seconds to mask in a
        // debug build, more on a loaded machine.
        assert!(started.elapsed() < Duration::from_secs(120), "no preview for {marker}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn assert_clean(text: &str) {
    for secret in SECRETS {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[test]
fn the_transcript_and_the_question_reach_the_model() {
    let data = recorded("plain", 1);
    let (factory, sent) = spies(&[]);
    ask(&factory, &settings("gemini", false), &data, &chat(&[]), "who was there?").unwrap();
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].1.contains(MAIL) && sent[0].1.contains("Богдан") && sent[0].1.contains("who was there?"),
        "{}",
        sent[0].1
    );
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_cloud_model_gets_everything_masked_after_one_review() {
    let data = recorded("masked", 1);
    let (factory, sent) = spies(&[]);
    let s = settings("gemini", true);
    let history = [ChatMessage {
        role: "user".into(),
        content: format!("is {MAIL} Зоряна?"),
        kind: "text".into(),
        ..Default::default()
    }];
    let job = {
        let (data, chat) = (data.clone(), chat(&history));
        std::thread::spawn(move || ask(&factory, &s, &data, &chat, &format!("maskmarker {PHONE} Богдан")))
    };
    let shown = review("maskmarker", Answer::Send);
    assert_clean(&shown);
    assert_eq!(job.join().unwrap(), Ok(format!("Answer for {MAIL}")));
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_clean(&sent[0].1);
    assert!(sent[0].1.contains("[EMAIL_1]") && sent[0].1.contains("maskmarker"), "{}", sent[0].1);
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_deleted_recording_is_read_from_its_card_and_stays_deleted() {
    let data = std::env::temp_dir().join(format!("echo-qa-gone-{}", std::process::id()));
    let (factory, sent) = spies(&[]);
    let s = Settings { privacy_preview: false, ..settings("gemini", true) };
    ask(&factory, &s, &data, &chat(&[]), "what was said?").unwrap();
    let sent = sent.lock().unwrap();
    assert_clean(&sent[0].1);
    assert!(sent[0].1.contains("[EMAIL_1]") && !sent[0].1.contains("john\\"), "{}", sent[0].1);
    assert!(!data.join("recordings").join(ID).exists());
}

#[test]
fn a_long_transcript_is_condensed_and_the_question_stays() {
    let data = recorded("long", 400);
    let (factory, sent) = spies(&[]);
    let long =
        ChatMessage { role: "user".into(), content: "old ".repeat(20_000), kind: "text".into(), ..Default::default() };
    let text = ask(&factory, &settings("ollama", false), &data, &chat(&[long]), "longmarker?").unwrap();
    let sent = sent.lock().unwrap();
    assert!(sent.len() > 1, "condensing calls first");
    assert!(sent.last().unwrap().1.contains("longmarker?"));
    assert!(text.contains("condensed notes"), "{text}");
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_refusal_sends_nothing_not_even_the_condensing_calls() {
    let data = recorded("refused", 2000);
    let (factory, sent) = spies(&[]);
    let s = Settings { enable_offline_fallback: true, fallback_provider: "claude".into(), ..settings("gemini", true) };
    let job = {
        let data = data.clone();
        std::thread::spawn(move || ask(&factory, &s, &data, &chat(&[]), "refusemarker?"))
    };
    review("refusemarker", Answer::Cancel);
    assert_eq!(job.join().unwrap(), Err("Sending cancelled".into()));
    assert!(sent.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn a_cloud_fallback_of_a_local_model_is_masked_and_reviewed() {
    let data = recorded("fallback", 1);
    let (factory, sent) = spies(&["ollama"]);
    let s = Settings { enable_offline_fallback: true, fallback_provider: "gemini".into(), ..settings("ollama", true) };
    let job = {
        let data = data.clone();
        std::thread::spawn(move || ask(&factory, &s, &data, &chat(&[]), "fallbackmarker?"))
    };
    assert_clean(&review("fallbackmarker", Answer::Send));
    assert_eq!(job.join().unwrap(), Ok(format!("Answer for {MAIL}")));
    let sent = sent.lock().unwrap();
    let cloud: Vec<_> = sent.iter().filter(|(name, _)| name == "gemini").collect();
    assert_eq!(cloud.len(), 1);
    assert_clean(&cloud[0].1);
    assert!(
        sent.iter().any(|(name, text)| name == "ollama" && text.contains(MAIL)),
        "the local model reads the original"
    );
    let _ = std::fs::remove_dir_all(data);
}

#[test]
fn commands_are_not_questions() {
    assert!(is_command("/record", false));
    assert!(!is_command("what did they say about the record?", false));
    assert!(!is_command("what did they say about the record?", true));
}
