//! Fake providers and a mock local model only; every name here is made up.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use echo_brain::http::CancelToken;
use echo_core::{chat::ChatMessage, recordings::SummaryKind, settings::Settings};
use echo_ui::{Button, Input, Key, KeyPress, RecordingCanvas, Rect, Session};
use echo_voice::recorder::{Meta, Segment, Status};

use super::{recording_of, Answer, Denied, Desk, Masker, PreviewPage};
use crate::shell::{
    chat::{fake_provider, Factory},
    host::Page,
    recordings::make_with,
};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-privacy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A mock Ollama answering `content`, noting how often it was asked.
fn model(content: &str) -> (String, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let body = serde_json::json!({"message": {"content": content}}).to_string();
    let calls = Arc::new(Mutex::new(0));
    let count = calls.clone();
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
            *count.lock().unwrap() += 1;
            let _ =
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, calls)
}

fn anonymizing(url: &str) -> Settings {
    Settings {
        privacy_anonymize: true,
        privacy_provider: "ollama".into(),
        ollama_endpoint: url.into(),
        ai_provider: "gemini".into(),
        ..Settings::default()
    }
}

const FOUND: &str = r#"{"entities":[{"text":"Зоряна","type":"PERSON"}]}"#;

fn user(text: &str) -> ChatMessage {
    ChatMessage { role: "user".into(), content: text.into(), kind: "text".into(), ..Default::default() }
}

/// Waits for a request whose text holds `marker`.
fn waiting(desk: &Desk, marker: &str) -> super::review::View {
    let started = Instant::now();
    loop {
        if let Some(view) = desk.current().filter(|v| v.text.contains(marker)) {
            return view;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "no preview asked for {marker}: {:?}", desk.current());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_local_model_adds_to_the_patterns_across_history_and_prompt() {
    let (url, calls) = model(FOUND);
    let masker = Masker::new(&anonymizing(&url));
    let history = [user("Зоряна пише на z@example.com")];
    let masked = masker.request(&history, "Що відповісти: Зоряна чекає", &CancelToken::new()).ok().unwrap();
    assert!(masked.map.warning.is_empty(), "{}", masked.map.warning);
    let sent = format!("{}|{}", masked.history[0].content, masked.prompt);
    assert!(!sent.contains("Зоряна") && !sent.contains("z@example.com"), "{sent}");
    assert_eq!(masked.map.restore(&masked.prompt), "Що відповісти: Зоряна чекає");
    assert_eq!(*calls.lock().unwrap(), 1, "one model pass for the whole request");
}

#[test]
fn a_missing_or_nonsense_model_still_masks_by_patterns_and_says_so() {
    let (nonsense, _) = model("not JSON");
    let missing = Settings { privacy_anonymize: true, ..Settings::default() };
    let patterns_only = Settings { privacy_provider: "regex".into(), ..missing.clone() };
    for settings in [missing, patterns_only, anonymizing(&nonsense)] {
        let masker = Masker::new(&settings);
        let masked = masker.request(&[], "пиши на z@example.com", &CancelToken::new()).ok().unwrap();
        assert_eq!(masked.prompt, "пиши на [EMAIL_1]");
        assert!(!masked.map.warning.is_empty());
    }
    let cancel = CancelToken::new();
    cancel.cancel();
    let denied = Masker::new(&Settings::default()).request(&[], "z@example.com", &cancel).err();
    assert_eq!(denied, Some(Denied::Cancelled));
}

#[test]
fn a_recording_is_reviewed_words_are_added_and_kept_and_cancel_stops() {
    let (url, _) = model(FOUND);
    let dir = temp("review");
    let desk = Arc::new(Desk::default());
    let settings = anonymizing(&url);
    let ask = |prompt: &'static str| {
        let masker = Masker::for_recording(&settings, &dir, desk.clone());
        std::thread::spawn(move || masker.request(&[], prompt, &CancelToken::new()).map(|m| m.prompt))
    };

    let job = ask("Зоряна: проєкт квітка, z@example.com");
    let view = waiting(&desk, "квітка");
    assert!(!view.text.contains("Зоряна") && !view.text.contains("z@example.com"), "{}", view.text);
    desk.answer(view.id, Answer::AddWord("квітка".into()));
    let changed = waiting(&desk, "[ІНШЕ_1]");
    assert!(changed.version > view.version && !changed.text.contains("квітка"));
    desk.answer(changed.id, Answer::Send);
    let sent = job.join().unwrap().unwrap();
    assert!(!sent.contains("квітка") && sent.contains("[ІНШЕ_1]"), "{sent}");
    assert!(desk.current().is_none());

    // The same text is not asked about twice; the added word is kept with the recording.
    assert_eq!(ask("Зоряна: проєкт квітка, z@example.com").join().unwrap().unwrap(), sent);

    let job = ask("ще раз квітка");
    let view = waiting(&desk, "ще раз");
    assert!(!view.text.contains("квітка"));
    desk.answer(view.id, Answer::Cancel);
    assert_eq!(job.join().unwrap(), Err(Denied::Cancelled));

    // A cancelled request withdraws its preview.
    let cancel = CancelToken::new();
    let stop = cancel.clone();
    let masker = Masker::for_recording(&settings, &dir, desk.clone());
    let job = std::thread::spawn(move || masker.request(&[], "третє", &cancel).err());
    waiting(&desk, "третє");
    stop.cancel();
    assert_eq!(job.join().unwrap(), Some(Denied::Cancelled));
    assert!(desk.current().is_none());

    // With the preview off nothing waits.
    let off = Settings { privacy_preview: false, ..settings.clone() };
    let masker = Masker::for_recording(&off, &dir, desk.clone());
    assert!(masker.request(&[], "четверте квітка", &CancelToken::new()).is_ok());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_summary_shows_the_masked_transcript_once_and_restores_the_answer() {
    let (url, _) = model(FOUND);
    let settings = anonymizing(&url);
    let meta = Meta { status: Status::Done, ..Meta::default() };
    let segments =
        [Segment { track: "mic".into(), start_ms: 0, end_ms: 900, text: "Зоряна, z@example.com".into() }];
    let desk = Arc::new(Desk::default());
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    let factory: Factory = Arc::new(move |_, _| {
        *count.lock().unwrap() += 1;
        Ok(Arc::new(fake_provider(vec!["Лист для [EMAIL_1]".into()], Duration::ZERO)))
    });
    let run = |dir: PathBuf| {
        let (factory, settings, desk) = (factory.clone(), settings.clone(), desk.clone());
        let (meta, segments) = (meta.clone(), segments.clone());
        std::thread::spawn(move || {
            let mut warning = String::new();
            let cancel = CancelToken::new();
            make_with(&factory, &settings, &dir, &meta, &segments, SummaryKind::Summary, &cancel, desk, &mut warning)
                .map(|m| m.text)
        })
    };

    let dir = temp("summary-no");
    let job = run(dir.clone());
    let view = waiting(&desk, "[EMAIL_1]");
    assert!(!view.text.contains("Зоряна") && !view.text.contains("z@example.com"), "{}", view.text);
    desk.answer(view.id, Answer::Cancel);
    assert!(job.join().unwrap().is_err());
    assert_eq!(*asked.lock().unwrap(), 0, "nothing was built for a refused request");
    let _ = std::fs::remove_dir_all(dir);

    let dir = temp("summary-yes");
    let job = run(dir.clone());
    let view = waiting(&desk, "[EMAIL_1]");
    desk.answer(view.id, Answer::Send);
    assert_eq!(job.join().unwrap().as_deref(), Ok("Лист для z@example.com"));
    assert!(dir.join("privacy").join("map.json").is_file());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_chat_about_a_recording_is_known_by_its_first_message() {
    let mut message = user("");
    message.widget_type = "recording".into();
    message.widget_data.insert("recording_id".into(), "20261227-100000-ab12".into());
    assert_eq!(recording_of(&[message, user("hi")]).as_deref(), Some("20261227-100000-ab12"));
    assert_eq!(recording_of(&[user("hi")]), None);
    // An id that is not a folder name keeps no files and asks nothing.
    let masker = Masker::for_chat(&Settings::default(), &temp("id"), Some("..\\x"));
    assert!(masker.request(&[], "plain", &CancelToken::new()).is_ok());
}

#[test]
fn a_refused_question_about_a_recording_reaches_no_provider_in_chat_or_pill() {
    use crate::shell::{
        chat::{conversation::Conversation, storage::DiskStorage},
        pill_brain::{run_query, Outcome, Query},
    };
    use echo_core::chat::ChatStore;

    let dir = temp("chat");
    let mut store = ChatStore::open(DiskStorage::new(&dir).unwrap()).unwrap();
    let session = store.create_recording_session("Call", "20261227-100000-ab12").unwrap();
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    // Both the cloud provider and its fallback would answer.
    let factory: Factory = Arc::new(move |_, _| {
        *count.lock().unwrap() += 1;
        Ok(Arc::new(crate::shell::chat::fake_provider(vec!["leaked".into()], Duration::ZERO)))
    });
    let settings = Settings {
        privacy_anonymize: true,
        ai_provider: "gemini".into(),
        fallback_provider: "ollama".into(),
        ..Settings::default()
    };

    let mut chat = Conversation::open(&dir, settings.clone(), factory.clone()).unwrap();
    chat.select(&session.id).unwrap();
    chat.send("what about z@example.com chatmarker", Vec::new()).unwrap();
    let view = waiting(&Desk::global(), "chatmarker");
    assert!(view.text.contains("[EMAIL_1]") && !view.text.contains("z@example.com"), "{}", view.text);
    Desk::global().answer(view.id, Answer::Cancel);
    let started = Instant::now();
    while chat.is_busy() {
        assert!(started.elapsed() < Duration::from_secs(10), "no end");
        std::thread::sleep(Duration::from_millis(5));
        chat.poll();
    }
    let last = chat.messages().last().unwrap();
    assert!(!last.content.contains("leaked"), "{}", last.content);
    assert!(format!("{last:?}").contains("Sending cancelled"), "{last:?}");

    let history = chat.messages().cloned().collect::<Vec<_>>();
    let job = std::thread::spawn(move || {
        let query = Query {
            text: "tell me pillmarker",
            voice: true,
            settings: &settings,
            factory: &factory,
            apps: &[],
            projects: &[],
            workflows: &[],
            history: &history,
        };
        run_query(query, Arc::new(|_| {}), &CancelToken::new()).0
    });
    let view = waiting(&Desk::global(), "pillmarker");
    Desk::global().answer(view.id, Answer::Cancel);
    assert_eq!(job.join().unwrap(), Outcome::Failed("Sending cancelled".into()));
    let _ = std::fs::remove_dir_all(dir);
}

struct Driver {
    page: PreviewPage,
    session: Session<()>,
    time: u64,
}

impl Driver {
    fn frame(&mut self, mut input: Input) {
        self.time += 20;
        input.time_ms = self.time;
        let (w, h) = self.page.size();
        let theme = self.page.theme();
        let page = &mut self.page;
        let mut canvas = RecordingCanvas::new();
        self.session.run(&mut canvas, &theme, 1.0, &input, Rect::new(0.0, 0.0, w, h), |ui| page.view(ui));
    }

    fn click(&mut self, name: &str) {
        let hit = self.session.frame().hits.iter().rev().find(|h| h.name == name);
        let at = hit.unwrap_or_else(|| panic!("no widget '{name}'")).rect.center();
        self.frame(Input::at(at));
        self.frame(Input::at(at).press(Button::Left));
        self.frame(Input::at(at).release(Button::Left));
        self.frame(Input::default());
    }
}

#[test]
fn the_preview_window_adds_a_word_sends_or_cancels() {
    let desk = Arc::new(Desk::default());
    let open = |text: &'static str| {
        let asking = desk.clone();
        let job = std::thread::spawn(move || {
            let mut add = |word: &str| Ok(format!("{text} without {word}"));
            asking.review(text, text.into(), "", &CancelToken::new(), &mut add)
        });
        let view = waiting(&desk, text);
        let mut d = Driver {
            page: PreviewPage::new(desk.clone(), view, Settings::default()),
            session: Session::new(),
            time: 0,
        };
        d.frame(Input::default());
        (d, job)
    };

    let (mut d, job) = open("first");
    d.click("Word to redact");
    d.frame(Input::default().with_text("plum"));
    d.click("Add redaction");
    waiting(&desk, "without plum");
    assert!(d.page.poll());
    d.frame(Input::default());
    d.click("Send");
    assert!(d.page.wants_close());
    assert!(job.join().unwrap());

    let (mut d, job) = open("second");
    d.click("Cancel");
    assert!(!job.join().unwrap());

    let (mut d2, job) = open("third");
    d2.frame(Input::default().with_key(KeyPress::plain(Key::Escape)));
    assert!(!job.join().unwrap(), "Escape cancels");

    let (mut d3, job) = open("fourth");
    d3.page.close();
    assert!(!job.join().unwrap(), "closing the window cancels");
    let _ = &mut d;
}

#[test]
fn the_preview_is_literal_wrapped_and_marks_placeholders() {
    // One unit per character.
    let mut width = |s: &str| s.chars().count() as f32;
    let lines = super::page::wrap("a*b [EMAIL_1], [x] tail\n\nабвгдежзий", 8.0, &mut width);
    let text: Vec<String> =
        lines.iter().map(|l| l.iter().map(|r| r.1.as_str()).collect::<Vec<_>>().join(" ")).collect();
    assert_eq!(text, ["a*b", "[EMAI", "L_1],", "[x] tail", "", "абвгд", "ежзий"].map(String::from).to_vec().as_slice());
    let lines = super::page::wrap("to [ОСОБА_2]. [x]", 80.0, &mut width);
    assert_eq!(lines[0].iter().map(|r| r.2).collect::<Vec<_>>(), [false, true, false]);
}
