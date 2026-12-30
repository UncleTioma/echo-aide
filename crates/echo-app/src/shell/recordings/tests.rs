use std::{cell::RefCell, rc::Rc};

use echo_core::{
    recordings::{ImportCounts, Made, Source, SummaryKind},
    settings::Settings,
};
use echo_ui::{Button, Input, Key, KeyPress, RecordingCanvas, Rect, Session};

use super::{backend::Answer, sample, Confirm, Do, Menu, RecordingsPage, Tab};

/// The panel's size in these tests: the chat at its usual size.
const AREA: Rect = Rect::new(0.0, 0.0, 952.0, 600.0);

fn paint(session: &mut Session<()>, page: &mut RecordingsPage, input: &Input) -> RecordingCanvas {
    let theme = crate::shell::chat::chat_theme(&crate::shell::services::theme_of(&page.settings));
    let mut canvas = RecordingCanvas::new();
    session.run(&mut canvas, &theme, 1.0, input, AREA, |ui| {
        page.panel(ui, AREA, AREA, ());
    });
    canvas
}

fn page(settings: Settings) -> (RecordingsPage, Rc<RefCell<Vec<String>>>) {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let backend = sample::Sample { rows: sample::rows(false), calls: calls.clone(), ..Default::default() };
    let page = RecordingsPage::new(Box::new(backend), settings, None);
    calls.borrow_mut().clear();
    (page, calls)
}

#[test]
fn an_export_is_written_as_its_extension_says() {
    let made = |name: &str| super::backend::export_bytes(name.as_ref(), "Call", "# Call\n\n**Me**: hi\n- buy\n".into());
    assert_eq!(String::from_utf8(made("a.TXT")).unwrap(), "Call\nMe: hi\n• buy\n");
    assert!(made("a.md").starts_with(b"# Call"));
    assert!(made("a.docx").starts_with(b"PK") && made("a").starts_with(b"PK"));
}

#[test]
fn delete_needs_two_presses() {
    let (mut page, calls) = page(Settings::default());
    page.apply(Do::Delete);
    assert_eq!(page.confirm, Some(Confirm::Delete));
    page.apply(Do::DeleteAudio);
    assert!(calls.borrow().is_empty(), "another button does not confirm");
    page.apply(Do::Delete);
    page.apply(Do::Delete);
    assert_eq!(*calls.borrow(), ["delete a"]);
    assert_eq!(page.selected().unwrap().id, "b");
}

#[test]
fn cloud_summary_asks_first_unless_anonymized() {
    let (mut plain, calls) = page(Settings::default());
    plain.apply(Do::Ask(SummaryKind::Summary));
    assert!(calls.borrow().is_empty());
    plain.apply(Do::Ask(SummaryKind::Summary));
    assert_eq!(*calls.borrow(), ["ask a summary"]);

    let (mut masked, calls) = page(Settings { privacy_anonymize: true, ..Settings::default() });
    masked.apply(Do::Ask(SummaryKind::Spec));
    assert_eq!(*calls.borrow(), ["ask a spec"]);
}

#[test]
fn answer_is_shown_and_not_asked_twice() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let done = Made { text: "done".into(), source: Source::Plain };
    let answers = vec![Answer { id: "a".into(), kind: SummaryKind::Summary, result: Ok(done) }];
    let backend = sample::Sample { rows: sample::rows(false), answers, calls: calls.clone(), ..Default::default() };
    let mut page = RecordingsPage::new(Box::new(backend), Settings::default(), None);
    calls.borrow_mut().clear();
    assert!(page.poll());
    assert_eq!(page.tab, Tab::Answer(SummaryKind::Summary));
    assert_eq!(page.body.source(), "done");
    page.apply(Do::Show(Tab::Transcript));
    page.apply(Do::Ask(SummaryKind::Summary));
    assert_eq!(page.tab, Tab::Answer(SummaryKind::Summary));
    assert!(calls.borrow().is_empty());
}

#[test]
fn settings_toggles_are_reported() {
    let (mut page, _) = page(Settings::default());
    assert!(!page.settings.recorder_call_prompt);
    page.apply(Do::CallPrompt);
    page.apply(Do::KeepDays(echo_core::recordings::next_keep_days(0)));
    assert!(page.changed && page.settings.recorder_call_prompt);
    assert_eq!(page.settings.recorder_keep_audio_days, 7);
}

#[test]
fn call_prompt_stays_on_after_reload_and_is_off_by_default() {
    let dir = std::env::temp_dir().join(format!("echo-call-prompt-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let saved = echo_core::settings_store::load(&dir).0;
    assert!(!saved.recorder_call_prompt && !saved.recorder_call_prompt_browsers);
    let backend = sample::Sample { rows: sample::rows(false), ..Default::default() };
    let mut page = RecordingsPage::new(Box::new(backend), saved, Some(dir.clone()));
    page.apply(Do::CallPrompt);
    page.apply(Do::Browsers);
    let saved = echo_core::settings_store::load(&dir).0;
    assert!(saved.recorder_call_prompt && saved.recorder_call_prompt_browsers);
    assert!(page.settings.recorder_call_prompt, "the switch does not flip back");
    let _ = std::fs::remove_dir_all(dir);
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-rec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_switch_is_kept_and_leaves_the_general_setting_alone() {
    let dir = temp("switch");
    let open = |saved: Settings| {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let backend = sample::Sample { rows: sample::rows(false), calls: calls.clone(), ..Default::default() };
        let d = Driver::new(RecordingsPage::new(Box::new(backend), saved, Some(dir.clone())));
        calls.borrow_mut().clear();
        (d, calls)
    };
    let saved = || echo_core::settings_store::load(&dir).0;
    let checked = |d: &Driver| d.session.frame().hits.iter().find(|h| h.name == "Anonymize").unwrap().checked;

    let (mut d, calls) = open(saved());
    assert_eq!((saved().recorder_anonymize, checked(&d)), (None, Some(false)));
    d.click("Anonymize");
    assert_eq!(checked(&d), Some(true));
    assert!(d.page.changed);
    assert_eq!((saved().recorder_anonymize, saved().privacy_anonymize), (Some(true), false));
    d.click("Create spec");
    assert_eq!(*calls.borrow(), ["ask a spec"], "no second press");

    let (mut d, _) = open(saved());
    assert_eq!(checked(&d), Some(true), "after a restart");
    d.click("Anonymize");
    assert_eq!((saved().recorder_anonymize, checked(&d)), (Some(false), Some(false)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn switched_off_it_asks_even_with_the_general_setting_on() {
    let general = Settings { privacy_anonymize: true, ..Settings::default() };
    let (page, calls) = page(general);
    let mut d = Driver::new(page);
    d.click("Anonymize");
    assert!(d.page.settings.privacy_anonymize);
    d.click("Summary");
    assert!(calls.borrow().is_empty());
    assert!(d.page.message.contains("Anonymize"), "{}", d.page.message);
    // Turning it on instead takes the question back.
    d.click("Anonymize");
    assert!(d.page.confirm.is_none() && d.page.message.is_empty());
    d.click("Summary");
    assert_eq!(*calls.borrow(), ["ask a summary"]);
}

#[test]
fn a_local_model_disables_the_switch_unless_a_fallback_is_in_the_cloud() {
    let of = |fallback: &str| {
        let s = Settings { ai_provider: "ollama".into(), fallback_provider: fallback.into(), ..Settings::default() };
        let (page, calls) = page(s);
        (Driver::new(page), calls)
    };
    let switch = |d: &Driver| {
        let hit = d.session.frame().hits.iter().find(|h| h.name == "Anonymize").unwrap();
        (hit.enabled, hit.tooltip.clone().unwrap())
    };
    let (mut d, calls) = of("local");
    let (enabled, hint) = switch(&d);
    assert!(!enabled && hint.contains("locally"), "{hint}");
    d.click("Anonymize");
    assert_eq!(d.page.settings.recorder_anonymize, None);
    d.click("Summary");
    assert_eq!(*calls.borrow(), ["ask a summary"], "nothing to agree to");

    let (mut d, calls) = of("gemini");
    assert!(switch(&d).0);
    d.click("Summary");
    assert!(calls.borrow().is_empty() && d.page.confirm.is_some(), "the fallback may get the text");
}

#[test]
fn a_plain_answer_is_made_again_with_the_switch_on_and_marked() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let summary = Some(Made { text: "plain".into(), source: Source::Plain });
    let backend = sample::Sample { rows: sample::rows(false), summary, calls: calls.clone(), ..Default::default() };
    let mut page = RecordingsPage::new(Box::new(backend), Settings::default(), None);
    calls.borrow_mut().clear();
    page.apply(Do::Ask(SummaryKind::Summary));
    assert!(calls.borrow().is_empty() && page.tab == Tab::Answer(SummaryKind::Summary));
    let mut d = Driver::new(page);
    assert!(!has(&d, "Anonymized"));
    d.click("Anonymize");
    d.page.apply(Do::Ask(SummaryKind::Summary));
    assert_eq!(*calls.borrow(), ["ask a summary"]);

    d.page.summary = Some(Made { text: "masked".into(), source: Source::Anonymized });
    d.page.pending = None;
    d.page.apply(Do::Ask(SummaryKind::Summary));
    d.settle();
    assert_eq!(calls.borrow().len(), 1, "a masked answer is shown, not made again");
    assert!(has(&d, "Anonymized"));
}

#[test]
fn nothing_overlaps_in_the_smallest_window() {
    // The panel in a chat window of 480x420.
    let area = Rect::new(0.0, 0.0, 456.0, 326.0);
    for asking in [false, true] {
        let (mut page, _) = page(Settings::default());
        if asking {
            page.apply(Do::Ask(SummaryKind::Summary));
        }
        let theme = crate::shell::chat::chat_theme(&crate::shell::services::theme_of(&page.settings));
        let mut session: Session<()> = Session::new();
        session.run(&mut RecordingCanvas::new(), &theme, 1.0, &Input::default(), area, |ui| {
            page.panel(ui, area, area, ());
        });
        let rect = |name: &str| session.frame().hits.iter().rev().find(|h| h.name == name).unwrap().rect;
        let rows = ["Transcript", "Anonymize", "Summary"].map(rect);
        assert!(rows[1].bottom() <= rows[2].y && rect("Create spec").right() <= rect("Export").x, "{rows:?}");
        let tab = session.frame().hits.iter().find(|h| h.role == echo_ui::Role::Tab).unwrap().rect;
        assert!(tab.bottom() + 20.0 <= rows[1].y, "{asking}: {tab:?} {rows:?}");
    }
}

mod masking {
    use std::sync::Arc;

    use echo_brain::http::CancelToken;
    use echo_core::{
        recordings::{Made, Source, SummaryKind},
        settings::Settings,
    };
    use echo_voice::recorder::{Meta, Segment, Status};

    use super::temp;
    use crate::shell::{chat::Factory, privacy::Desk, recording_qa::tests::spies, recordings::backend::make_with};

    const MAIL: &str = "john_doe@example.com";

    /// Patterns are enough here, and nobody is asked to look at the preview.
    fn settings(own: Option<bool>, general: bool, provider: &str, fallback: &str) -> Settings {
        Settings {
            recorder_anonymize: own,
            privacy_anonymize: general,
            privacy_provider: "regex".into(),
            privacy_preview: false,
            ai_provider: provider.into(),
            fallback_provider: fallback.into(),
            ..Settings::default()
        }
    }

    fn run(factory: &Factory, s: &Settings, dir: &std::path::Path, kind: SummaryKind) -> Made {
        let meta = Meta { status: Status::Done, ..Meta::default() };
        let segments = [Segment { track: "mic".into(), start_ms: 0, end_ms: 900, text: format!("write to {MAIL}") }];
        let desk = Arc::new(Desk::default());
        make_with(factory, s, dir, &meta, &segments, kind, &CancelToken::new(), desk, &mut String::new()).unwrap()
    }

    #[test]
    fn the_switch_alone_decides_what_a_cloud_model_gets() {
        for kind in [SummaryKind::Summary, SummaryKind::Spec] {
            let dir = temp(&format!("mask-{}", kind.id()));
            let (factory, sent) = spies(&[]);
            let last = || sent.lock().unwrap().last().unwrap().1.clone();

            let off = settings(Some(false), true, "gemini", "local");
            assert_eq!(run(&factory, &off, &dir, kind).source, Source::Plain);
            assert!(last().contains(MAIL));

            // The plain answer in the cache does not count any more.
            let on = settings(Some(true), false, "gemini", "local");
            let made = run(&factory, &on, &dir, kind);
            assert_eq!(made, Made { text: format!("Answer for {MAIL}"), source: Source::Anonymized });
            assert!(!last().contains(MAIL) && last().contains("[EMAIL_1]"), "{}", last());

            let asked = sent.lock().unwrap().len();
            assert_eq!(run(&factory, &on, &dir, kind), made);
            assert_eq!(run(&factory, &off, &dir, kind), made);
            assert_eq!(sent.lock().unwrap().len(), asked, "from the cache");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_cloud_fallback_of_a_local_model_gets_masked_text() {
        let on = settings(Some(true), false, "ollama", "gemini");
        let dir = temp("mask-fallback");
        let (factory, sent) = spies(&["ollama"]);
        assert_eq!(run(&factory, &on, &dir, SummaryKind::Summary).source, Source::Anonymized);
        let cloud: Vec<_> = sent.lock().unwrap().iter().filter(|(name, _)| name == "gemini").cloned().collect();
        assert!(!cloud.is_empty() && cloud.iter().all(|(_, text)| !text.contains(MAIL)), "{cloud:?}");
        let _ = std::fs::remove_dir_all(dir);

        // The local model answers itself: nothing left, so there is no mark and no reason to ask again.
        let dir = temp("mask-local");
        let (factory, sent) = spies(&[]);
        assert_eq!(run(&factory, &on, &dir, SummaryKind::Summary).source, Source::Local);
        run(&factory, &on, &dir, SummaryKind::Summary);
        assert_eq!(sent.lock().unwrap().iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["ollama"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}

mod summary {
    use std::{sync::Arc, time::Duration};

    use echo_brain::http::CancelToken;
    use echo_core::{
        recordings::{ImportCounts, SummaryKind},
        settings::Settings,
    };
    use echo_voice::recorder::{Meta, Segment, Status};

    use crate::shell::{chat::Factory, recordings::backend::make};

    #[test]
    fn summary_comes_from_the_provider_once_then_from_the_cache() {
        let dir = std::env::temp_dir().join(format!("echo-rec-summary-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let factory: Factory = Arc::new(|_, _| {
            Ok(Arc::new(crate::shell::chat::fake_provider(vec!["Short ".into(), "notes".into()], Duration::ZERO)))
        });
        let broken: Factory = Arc::new(|_, _| Err("no provider".into()));
        let settings = Settings::default();
        let meta = Meta { status: Status::Done, ..Meta::default() };
        let segments = [Segment { track: "mic".into(), start_ms: 0, end_ms: 900, text: "hello".into() }];
        let cancel = CancelToken::new();
        let run = |f: &Factory, s: &[Segment]| make(f, &settings, &dir, &meta, s, SummaryKind::Summary, &cancel);
        assert!(run(&broken, &segments).is_err());
        assert_eq!(run(&factory, &segments).as_deref(), Ok("Short notes"));
        assert_eq!(run(&broken, &segments).as_deref(), Ok("Short notes"));
        assert!(run(&factory, &[]).is_err(), "no transcript, nothing to ask");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn closing_backend_does_not_cancel_summary_in_progress() {
        use std::time::Instant;

        use echo_core::recordings::cache_key;
        use echo_voice::dictaphone::{DictaphoneConfig, DictaphoneService};
        use echo_voice::recorder::Track;

        use crate::shell::recordings::backend::{Backend, EngineBackend, SummaryHub};

        let dir = std::env::temp_dir().join(format!("echo-rec-close-bg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let id = "20261226-140000-ab12";
        let rec_dir = dir.join(id);
        std::fs::create_dir_all(&rec_dir).unwrap();

        let meta = Meta {
            id: id.into(),
            status: Status::Done,
            tracks: vec![Track {
                id: "mic".into(),
                label: "Me".into(),
                file: "mic.wav".into(),
                available: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        std::fs::write(rec_dir.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        let segs = vec![Segment { track: "mic".into(), start_ms: 0, end_ms: 1000, text: "hello world".into() }];
        std::fs::write(rec_dir.join("transcript.json"), serde_json::to_vec(&segs).unwrap()).unwrap();

        let service = Arc::new(DictaphoneService::new(DictaphoneConfig::new(&dir)));
        let hub = Arc::new(SummaryHub::default());
        let factory: Factory = Arc::new(|_, _| {
            Ok(Arc::new(crate::shell::chat::fake_provider(
                vec!["Background ".into(), "summary".into()],
                Duration::from_millis(40),
            )))
        });
        let settings = Settings::default();
        let mut backend =
            EngineBackend::with_summaries(service.clone(), dir.clone(), hub.clone()).with_factory(factory);
        let transcript = backend.transcript(id);
        let key = cache_key(SummaryKind::Summary, "en", &transcript);

        backend.ask(id, SummaryKind::Summary, &settings);
        assert_eq!(hub.pending_for(id), Some(SummaryKind::Summary));
        drop(backend);

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if hub.pending_for(id).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(hub.pending_for(id).is_none());
        assert_eq!(
            echo_core::recordings::read_cached(&rec_dir, SummaryKind::Summary, &key).map(|m| m.text).as_deref(),
            Some("Background summary")
        );

        let mut reopened = EngineBackend::with_summaries(service, dir.clone(), hub);
        let ans = reopened.answer().expect("answer ready after reopen");
        assert_eq!(ans.id, id);
        assert_eq!(ans.result.map(|m| m.text).as_deref(), Ok("Background summary"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn engine_backend_imports_old_recordings_and_counts_results() {
        use std::time::Instant;

        use echo_voice::dictaphone::{DictaphoneConfig, DictaphoneService};
        use echo_voice::recorder::Track;

        use crate::shell::recordings::backend::{Backend, EngineBackend};

        let root = std::env::temp_dir().join(format!("echo-rec-import-be-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = root.join("old");
        let new = root.join("new");
        let id = "20261226-141000-ab12";
        std::fs::create_dir_all(old.join(id)).unwrap();
        std::fs::create_dir_all(old.join("bad-dir")).unwrap();
        let meta = Meta {
            id: id.into(),
            title: "Legacy".into(),
            status: Status::Done,
            tracks: vec![Track {
                id: "mic".into(),
                label: "Me".into(),
                file: "mic.wav".into(),
                available: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let meta_bytes = serde_json::to_vec(&meta).unwrap();
        std::fs::write(old.join(id).join("meta.json"), &meta_bytes).unwrap();

        let service = Arc::new(DictaphoneService::new(DictaphoneConfig::new(&new)));
        let mut backend = EngineBackend::new(service, new.clone()).with_old_dir(Some(old.clone()));
        backend.import_old();

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut result = None;
        while Instant::now() < deadline {
            if let Some(r) = backend.import_result() {
                result = Some(r);
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(result, Some(Ok(ImportCounts::from_counts(1, 0, 1))));
        assert_eq!(std::fs::read(old.join(id).join("meta.json")).unwrap(), meta_bytes);
        let _ = std::fs::remove_dir_all(root);
    }
}

struct Driver {
    page: RecordingsPage,
    session: Session<()>,
    time: u64,
}

impl Driver {
    fn new(page: RecordingsPage) -> Self {
        let mut d = Self { page, session: Session::new(), time: 0 };
        d.frame(Input::default());
        d
    }

    fn frame(&mut self, mut input: Input) {
        self.time += 20;
        input.time_ms = self.time;
        paint(&mut self.session, &mut self.page, &input);
    }

    fn settle(&mut self) {
        self.frame(Input::default());
        self.frame(Input::default());
    }

    fn click(&mut self, name: &str) {
        let hit = self.session.frame().hits.iter().rev().find(|h| h.name == name);
        let at = hit.unwrap_or_else(|| panic!("no widget '{name}'")).rect.center();
        self.frame(Input::at(at));
        self.frame(Input::at(at).press(Button::Left));
        self.frame(Input::at(at).release(Button::Left));
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.frame(Input::default().with_text(text));
        self.settle();
    }

    fn press(&mut self, key: Key) {
        self.frame(Input::default().with_key(KeyPress::plain(key)));
        self.settle();
    }
}

#[test]
fn import_old_recordings_button_works_when_empty_and_reports_counts() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let backend = sample::Sample {
        rows: Vec::new(),
        import_results: vec![Ok(ImportCounts::from_counts(2, 1, 1))],
        calls: calls.clone(),
        ..Default::default()
    };
    let mut d = Driver::new(RecordingsPage::new(Box::new(backend), Settings::default(), None));
    calls.borrow_mut().clear();
    d.click("Import old Echo recordings");
    assert_eq!(*calls.borrow(), ["import_old"]);
    assert!(d.page.poll());
    assert_eq!(d.page.import_status, "2 imported, 2 skipped");
}

#[test]
fn inline_edit_renames_title_and_speaker_and_escape_cancels() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let backend = sample::Sample { rows: sample::rows(false), calls: calls.clone(), ..Default::default() };
    let mut d = Driver::new(RecordingsPage::new(Box::new(backend), Settings::default(), None));
    calls.borrow_mut().clear();

    d.click("Rename recording");
    d.type_text(" v2");
    d.press(Key::Escape);
    assert!(calls.borrow().is_empty());

    d.click("Rename recording");
    d.type_text(" v2");
    d.press(Key::Enter);
    assert_eq!(*calls.borrow(), ["rename a Planning call v2"]);
    assert_eq!(d.page.selected().unwrap().title, "Planning call v2");

    calls.borrow_mut().clear();
    let speaker_pos = d
        .session
        .frame()
        .hits
        .iter()
        .find(|h| h.name == "Rename speaker" && h.value.as_deref() == Some("Speaker"))
        .expect("speaker chip")
        .rect
        .center();
    d.frame(Input::at(speaker_pos));
    d.frame(Input::at(speaker_pos).press(Button::Left));
    d.frame(Input::at(speaker_pos).release(Button::Left));
    d.settle();
    d.press(Key::End);
    d.type_text(" 1");
    d.press(Key::Enter);
    assert_eq!(*calls.borrow(), ["rename_speaker a system Speaker 1"]);
    assert!(d.page.transcript.contains("Speaker 1:"));
}

#[test]
fn recordings_page_shows_live_draft_labels_and_replaces_when_done() {
    use echo_core::recordings::RecStatus;

    let mut row = sample::rows(false).remove(0);
    row.status = RecStatus::Recording;
    row.busy = true;
    row.notes = vec!["Saved microphone is not connected — using Windows default".into()];
    let backend = sample::Sample { rows: vec![row], ..Default::default() };
    let mut d = Driver {
        page: RecordingsPage::new(Box::new(backend), Settings::default(), None),
        session: Session::new(),
        time: 0,
    };
    let rendered = |d: &mut Driver| -> String {
        d.time += 20;
        let mut input = Input::default();
        input.time_ms = d.time;
        let canvas = paint(&mut d.session, &mut d.page, &input);
        canvas
            .ops
            .iter()
            .filter_map(|op| match op {
                echo_ui::DrawOp::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };

    let active_text = rendered(&mut d);
    assert!(active_text.contains("Live draft"));
    assert!(active_text.contains("Full transcript with timestamps will appear after stopping."));
    assert!(active_text.contains("Saved microphone is not connected — using Windows default"));

    if let Some(first) = d.page.list.items().first().cloned() {
        let mut trans = first;
        trans.status = RecStatus::Transcribing;
        trans.percent = 40;
        d.page.list.set(vec![trans]);
    }
    let trans_text = rendered(&mut d);
    assert!(trans_text.contains("Draft · will be replaced by full transcript"));

    if let Some(first) = d.page.list.items().first().cloned() {
        let mut done = first;
        done.status = RecStatus::Done;
        done.busy = false;
        done.notes.clear();
        d.page.list.set(vec![done]);
    }
    let final_text = rendered(&mut d);
    assert!(!final_text.contains("Live draft"));
    assert!(!final_text.contains("will be replaced by full transcript"));
}

fn driver(sample: sample::Sample) -> Driver {
    Driver::new(RecordingsPage::new(Box::new(sample), Settings::default(), None))
}

fn has(d: &Driver, name: &str) -> bool {
    d.session.frame().hits.iter().any(|h| h.name == name)
}

#[test]
fn every_action_is_reachable_by_click() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let dir = std::env::temp_dir().join(format!("echo-rec-click-{}", std::process::id()));
    let backend = sample::Sample { rows: sample::rows(false), calls: calls.clone(), ..Default::default() };
    let settings = Settings { privacy_anonymize: true, ..Settings::default() };
    let mut d = Driver::new(RecordingsPage::new(Box::new(backend), settings, None));
    d.page.dir = Some(dir.clone());
    calls.borrow_mut().clear();
    let take = || std::mem::take(&mut *calls.borrow_mut());

    d.click("Play");
    d.click("Position");
    d.click("Me");
    d.click("PC");
    let done = take();
    assert_eq!(done[0], "toggle_play");
    assert!(done[1].starts_with("seek "), "{done:?}");
    assert_eq!(done[2..], ["mute true false", "mute false true"]);

    d.click("Copy text");
    assert_eq!(d.page.message, "Copied");
    d.click("Summary");
    d.click("Export");
    assert_eq!(take(), ["ask a summary", "export Planning call"]);

    d.click("More actions");
    d.click("Transcribe again");
    assert_eq!(take(), ["retranscribe a"]);
    assert_eq!(d.page.menu, None);
    d.click("More actions");
    d.click("Open recordings folder");
    assert!(
        matches!(d.page.effects.as_slice(), [crate::shell::settings_ui::Effect::OpenFolder(p)] if p.ends_with("recordings"))
    );
    d.click("More actions");
    d.click("Delete audio");
    assert_eq!(d.page.menu, Some(Menu::More), "the menu stays for the second press");
    d.click("Press again to delete");
    assert_eq!(take(), ["delete_audio a"]);

    d.click("Client demo");
    assert_eq!(d.page.selected().unwrap().id, "b");
    d.click("More actions");
    d.click("Delete recording");
    d.click("Press again to delete");
    assert!(take().contains(&"delete b".to_string()));

    d.click("Recording options");
    d.click("Offer to record calls");
    d.click("Include browsers");
    d.click("Stop when the call ends");
    d.click("Delete old audio");
    d.click("30 days");
    d.click("Import old Echo recordings");
    assert!(d.page.settings.recorder_call_prompt && d.page.settings.recorder_call_prompt_browsers);
    assert!(!d.page.settings.recorder_call_auto_stop);
    assert_eq!(d.page.settings.recorder_keep_audio_days, 30);
    assert_eq!(take(), ["import_old"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_keyboard_moves_through_the_list_and_the_menu() {
    let mut d = driver(sample::Sample { rows: sample::rows(false), ..Default::default() });
    d.click("Planning call");
    d.press(Key::Down);
    d.press(Key::Down);
    assert_eq!(d.page.selected().unwrap().id, "c");
    d.press(Key::Home);
    assert_eq!(d.page.selected().unwrap().id, "a");
    d.click("More actions");
    d.press(Key::Down);
    d.press(Key::Down);
    d.press(Key::Down);
    d.press(Key::Enter);
    assert_eq!(d.page.confirm, Some(Confirm::DeleteAudio), "the third row arms deleting the audio");
}

#[test]
fn escape_cancels_the_innermost_thing_first() {
    let mut d = driver(sample::Sample { rows: sample::rows(false), ..Default::default() });
    d.click("Recording options");
    d.click("Delete old audio");
    assert!(d.page.escape(), "the list of choices");
    assert!(d.page.options_open);
    assert!(d.page.escape(), "the options");
    assert!(!d.page.options_open);
    d.settle();
    d.click("Rename recording");
    assert!(d.page.owns_keys());
    assert!(d.page.escape(), "an edit");
    assert!(d.page.editing.is_none());
    d.settle();
    d.click("More actions");
    d.click("Delete recording");
    assert!(d.page.escape(), "the menu with its armed row");
    assert_eq!((d.page.menu, d.page.confirm), (None, None));
    d.settle();
    d.page.settings.privacy_anonymize = false;
    d.click("Summary");
    assert!(d.page.confirm.is_some() && d.page.escape(), "an armed button");
    assert!(!d.page.escape(), "nothing left: the panel closes");
}

#[test]
fn states_without_a_transcript_offer_a_way_on() {
    use echo_core::recordings::RecStatus;

    for status in [RecStatus::Failed, RecStatus::Interrupted, RecStatus::Done] {
        let mut row = sample::rows(false).remove(0);
        row.status = status;
        let d = driver(sample::Sample { rows: vec![row], silent: true, ..Default::default() });
        assert!(has(&d, "Transcribe again"), "{status:?}");
        assert!(!has(&d, "Summary") && d.page.ask_target().is_none());
    }
    let mut gone = sample::rows(false).remove(2);
    gone.has_audio = false;
    let d = driver(sample::Sample { rows: vec![gone], ..Default::default() });
    assert!(!has(&d, "Play") && has(&d, "Summary"));
}

#[test]
fn a_long_transcript_is_wrapped_once_and_painted_in_part() {
    let mut row = sample::rows(false).remove(0);
    row.duration_ms = 3_600_000;
    let mut d = driver(sample::Sample { rows: vec![row], ..Default::default() });
    let segments: Vec<_> = (0..2000)
        .map(|i| echo_core::recordings::DraftSegment {
            track: if i % 2 == 0 { "mic" } else { "system" }.into(),
            start_ms: i * 5000,
            end_ms: i * 5000 + 1000,
            text: format!("Utterance number {i}"),
        })
        .collect();
    d.page.turns.set(&segments);
    d.settle();
    let layouts = d.page.turns.layouts;
    let shown = |d: &Driver| d.session.frame().hits.iter().filter(|h| h.name == "Rename speaker").count();
    assert!(shown(&d) > 0 && shown(&d) < 12, "{}", shown(&d));
    d.page.scroll.scroll_to(40_000.0);
    d.settle();
    assert!(shown(&d) > 0 && shown(&d) < 12);
    assert_eq!(d.page.turns.layouts, layouts, "scrolling does not wrap again");
}

#[test]
fn closing_stops_playback() {
    let stops = Rc::new(std::cell::Cell::new(0));
    let backend = sample::Sample { rows: sample::rows(false), stops: stops.clone(), ..Default::default() };
    let mut page = RecordingsPage::new(Box::new(backend), Settings::default(), None);
    let before = stops.get();
    page.close();
    assert_eq!(stops.get(), before + 1);
}
