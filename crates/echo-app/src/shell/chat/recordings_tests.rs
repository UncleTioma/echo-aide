//! The recordings panel as part of the chat window.

use super::*;
use crate::shell::chat::storage::DiskStorage;
use crate::shell::recordings::{sample, RecordingsPage};
use crate::shell::settings_ui::SettingsPage;
use echo_core::chat::ChatStore;
use std::{cell::Cell as Count, cell::RefCell, path::PathBuf, rc::Rc};

pub(super) struct Rig {
    pub(super) chat: Chat,
    pub(super) dir: PathBuf,
    pub(super) gfx: Gfx,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub(super) fn rig(name: &str) -> Rig {
    let dir = std::env::temp_dir().join(format!("echo-chat-rec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let gfx = Gfx::new().expect("compositor");
    let settings = Settings { ai_provider: "gemini".into(), privacy_anonymize: false, ..Settings::default() };
    let mut chat = Chat::new(&gfx, &dir, settings.clone(), "").expect("chat window");
    let factory: super::provider::Factory = std::sync::Arc::new(|_, _| {
        Ok(std::sync::Arc::new(crate::shell::chat::fake_provider(vec!["The release first.".into()], Duration::ZERO)))
    });
    chat.conversation = Conversation::open(&dir, settings, factory).unwrap();
    Rig { chat, dir, gfx }
}

fn page(sample: sample::Sample) -> RecordingsPage {
    RecordingsPage::new(Box::new(sample), Settings::default(), None)
}

fn recordings() -> sample::Sample {
    sample::Sample { rows: sample::rows(false), ..Default::default() }
}

fn shown(chat: &Chat) -> Option<String> {
    chat.view.recordings_page.as_ref().and_then(|p| p.ask_target()).map(str::to_string)
}

#[test]
fn a_history_row_opens_its_recording() {
    let mut rig = rig("row");
    rig.chat.view.history_open = true;
    rig.chat.act(Msg::OpenRecordings("b".into()));
    assert!(!rig.chat.view.history_open);
    rig.chat.open_recordings(|| Some(page(recordings())));
    assert_eq!(shown(&rig.chat).as_deref(), Some("b"));
    // An open panel only moves to the other row.
    rig.chat.act(Msg::OpenRecordings("c".into()));
    rig.chat.open_recordings(|| panic!("already open"));
    assert_eq!(shown(&rig.chat).as_deref(), Some("c"));
}

#[test]
fn settings_and_recordings_take_turns_and_new_chat_closes_both() {
    let mut rig = rig("turns");
    let settings = || -> SettingsPage { crate::shell::dialogs::sample_settings_page() };
    rig.chat.open_settings(settings);
    rig.chat.open_recordings(|| Some(page(recordings())));
    assert!(rig.chat.view.settings.is_none() && rig.chat.view.recordings_page.is_some());
    rig.chat.open_settings(settings);
    assert!(rig.chat.view.settings.is_some() && rig.chat.view.recordings_page.is_none());
    rig.chat.open_recordings(|| Some(page(recordings())));
    rig.chat.act(Msg::NewChat);
    assert!(rig.chat.view.recordings_page.is_none());
    rig.chat.open_recordings(|| Some(page(recordings())));
    let current = rig.chat.current_session().to_string();
    rig.chat.act(Msg::Select(current.clone()));
    assert!(rig.chat.view.recordings_page.is_none());
    rig.chat.open_recordings(|| Some(page(recordings())));
    rig.chat.open_session(&current);
    assert!(rig.chat.view.recordings_page.is_none());
}

#[test]
fn hiding_the_chat_stops_playback_and_leaves_nothing_ticking() {
    let mut rig = rig("hide");
    let stops = Rc::new(Count::new(0));
    let sample = sample::Sample { stops: stops.clone(), ..recordings() };
    rig.chat.open_recordings(|| Some(page(sample)));
    let before = stops.get();
    // As shown, without putting anything on a screen.
    rig.chat.visible = true;
    rig.chat.hide();
    assert_eq!(stops.get(), before + 1);
    assert!(rig.chat.view.recordings_page.is_none() && rig.chat.next_wake().is_none());
}

#[test]
fn escape_leaves_the_options_before_the_panel() {
    let mut rig = rig("esc");
    let escape = || Input::default().with_key(KeyPress::plain(Key::Escape));
    let theme = crate::shell::services::theme_of(&Settings::default());
    rig.chat.open_recordings(|| Some(page(recordings())));
    rig.chat.view.history_open = true;
    rig.chat.input(&rig.gfx, &theme, escape());
    assert!(!rig.chat.view.history_open && rig.chat.view.recordings_page.is_some());
    rig.chat.input(&rig.gfx, &theme, escape());
    assert!(rig.chat.view.recordings_page.is_none());
}

#[test]
fn a_question_goes_to_the_chat_of_the_shown_recording() {
    let mut rig = rig("ask");
    let linked = {
        let mut store = ChatStore::open(DiskStorage::new(&rig.dir).unwrap()).unwrap();
        let session = store.create_recording_session("Planning call", "a").unwrap();
        store.update_recording(&session.id, "Planning call", "**00:00:04** Me: the plan").unwrap();
        session.id
    };
    rig.chat.conversation.new_chat().unwrap();
    assert_ne!(rig.chat.current_session(), linked);
    let calls = Rc::new(RefCell::new(Vec::new()));
    let sample = sample::Sample { calls: calls.clone(), linked: linked.clone(), ..recordings() };
    rig.chat.open_recordings(|| Some(page(sample)));
    rig.chat.view.editor = echo_ui::EditorState::from_text("What comes first?");
    rig.chat.submit();
    assert!(calls.borrow().contains(&"link_chat a".to_string()));
    assert_eq!(rig.chat.current_session(), linked);
    assert!(rig.chat.view.recordings_page.is_none());
    let start = Instant::now();
    while rig.chat.conversation.is_busy() {
        rig.chat.conversation.poll();
        assert!(start.elapsed() < Duration::from_secs(10), "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
    let said: Vec<_> = rig.chat.conversation.messages().map(|m| (m.role.clone(), m.content.clone())).collect();
    assert!(said.contains(&("user".into(), "What comes first?".into())), "{said:?}");
    assert!(said.iter().any(|(role, text)| role == "assistant" && text.contains("release first")), "{said:?}");
}
