//! The window's own habits: its size and the walk through sent prompts.

use super::recordings_tests::{rig, Rig};
use super::*;

fn key(rig: &mut Rig, key: Key) {
    let theme = crate::shell::services::theme_of(&Settings::default());
    rig.chat.input(&rig.gfx, &theme, Input::default().with_key(KeyPress::plain(key)));
}

fn draw(rig: &mut Rig) {
    let theme = crate::shell::services::theme_of(&Settings::default());
    rig.chat.render(&rig.gfx, &theme, Input::default());
}

fn write(rig: &mut Rig, text: &str) {
    rig.chat.view.editor = echo_ui::EditorState::from_text(text);
    draw(rig);
    let id = rig.chat.editor_id.expect("the field is drawn");
    rig.chat.session.focus(id);
}

#[test]
fn up_and_down_walk_the_prompts_and_leave_lines_and_suggestions_alone() {
    let mut rig = rig("prompts");
    // Laid out as shown, without putting anything on a screen.
    rig.chat.visible = true;
    PROMPTS.with_borrow_mut(|p| {
        p.record("first");
        p.record("two\nlines");
    });
    write(&mut rig, "draft\nmore");
    key(&mut rig, Key::Up);
    assert_eq!(rig.chat.draft(), "draft\nmore", "the caret had a line to go to");
    key(&mut rig, Key::Up);
    assert_eq!(rig.chat.draft(), "two\nlines");
    key(&mut rig, Key::Up);
    assert_eq!(rig.chat.draft(), "two\nlines");
    key(&mut rig, Key::Up);
    assert_eq!(rig.chat.draft(), "first");
    assert!(!rig.chat.view.suggesting());
    key(&mut rig, Key::Down);
    key(&mut rig, Key::Down);
    assert_eq!(rig.chat.draft(), "draft\nmore");

    // The open list has the arrows.
    write(&mut rig, "2+2");
    rig.chat.view.dismissed.clear();
    let row = |n: &str| Row {
        title: n.into(),
        detail: String::new(),
        group: "Echo",
        intent: Intent::Ask(n.into()),
        path: None,
        icon: None,
    };
    rig.chat.view.suggestions = Suggestions { rows: vec![row("a"), row("b")], ..Default::default() };
    rig.chat.queried = "2+2".into();
    key(&mut rig, Key::Down);
    assert_eq!((rig.chat.draft().as_str(), rig.chat.view.selected), ("2+2", 1));
}

#[test]
fn a_dragged_size_comes_back_and_others_are_not_kept() {
    let mut rig = rig("size");
    let resize = |rig: &Rig, w: i32, h: i32| unsafe {
        // SAFETY: sizes this test's own hidden window.
        SetWindowPos(rig.chat.hwnd, None, 0, 0, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE).unwrap()
    };
    let saved = |rig: &Rig| {
        let s = settings_store::load(&rig.dir).0;
        (s.window_width, s.window_height)
    };
    rig.chat.scale = 1.5;
    DRAG_ZONE.with(|z| z.set((RECT::default(), 1.5)));
    // The size has to fit a 1024x768 screen.
    resize(&rig, 960, 720);
    assert_eq!(saved(&rig), (980, 700), "only the end of a drag saves");
    let send = |rig: &Rig, m: u32| unsafe {
        // SAFETY: a message without pointers we read, to our own window.
        SendMessageW(rig.chat.hwnd, m, Some(WPARAM(0)), Some(LPARAM(0)));
    };
    let resized = || EVENTS.with(|q| q.borrow().iter().any(|e| matches!(e, WindowEvent::Resized)));
    send(&rig, WM_EXITSIZEMOVE);
    assert!(!resized(), "a move or a snap");
    EDGE_DRAGGED.set(true);
    send(&rig, WM_EXITSIZEMOVE);
    assert!(resized());
    rig.chat.save_size();
    assert_eq!(saved(&rig), (640, 480));
}

/// An open menu whose worker the test plays.
fn checking(name: &str) -> (Rig, std::sync::mpsc::Sender<Listed>) {
    let mut rig = rig(name);
    rig.chat.visible = true;
    rig.chat.view.models_open = true;
    rig.chat.view.models.of = "gemini".into();
    rig.chat.view.models.checking = true;
    let (tx, rx) = std::sync::mpsc::channel();
    rig.chat.listing = Some(("gemini".into(), rx));
    (rig, tx)
}

fn list(chat: &Chat) -> Option<ModelList> {
    chat.view.models.list.clone()
}

#[test]
fn a_dead_model_check_is_an_error_and_not_an_endless_wait() {
    let (mut rig, tx) = checking("dead-check");
    rig.chat.models_listed();
    assert!(list(&rig.chat).is_none() && rig.chat.view.models.checking);
    drop(tx);
    rig.chat.models_listed();
    assert!(matches!(list(&rig.chat), Some(Err(_))));
    assert!(!rig.chat.view.models.checking && rig.chat.listing.is_none());

    // The same for real: the worker panics.
    let settings = Settings { ai_provider: "gemini".into(), ..Settings::default() };
    let window = std::thread::current().id();
    let factory: super::super::provider::Factory = std::sync::Arc::new(move |_, _| {
        assert_eq!(std::thread::current().id(), window, "the worker of this test dies");
        Ok(std::sync::Arc::new(crate::shell::chat::fake_provider(Vec::new(), Duration::ZERO)))
    });
    rig.chat.conversation = Conversation::open(&rig.dir, settings, factory).unwrap();
    rig.chat.view.models = Default::default();
    rig.chat.open_models(true);
    let end = Instant::now() + Duration::from_secs(5);
    while rig.chat.listing.is_some() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        rig.chat.models_listed();
    }
    assert!(matches!(list(&rig.chat), Some(Err(_))));
}

#[test]
fn models_show_as_they_answer_and_reopening_the_menu_keeps_the_check() {
    let (mut rig, tx) = checking("partial");
    tx.send(Listed::SoFar(vec!["b".into()])).unwrap();
    tx.send(Listed::SoFar(vec!["a".into(), "b".into()])).unwrap();
    rig.chat.models_listed();
    assert_eq!(list(&rig.chat), Some(Ok(vec!["a".into(), "b".into()])));
    assert!(rig.chat.view.models.checking);
    rig.chat.act(Msg::ToggleModels);
    rig.chat.act(Msg::ToggleModels);
    assert!(rig.chat.view.models_open && rig.chat.view.models.checking);
    // The same worker still answers.
    tx.send(Listed::All(Ok(vec!["a".into()]))).unwrap();
    rig.chat.models_listed();
    assert_eq!(list(&rig.chat), Some(Ok(vec!["a".into()])));
    assert!(!rig.chat.view.models.checking);
}

#[test]
fn the_spinner_wakes_the_loop_only_while_it_is_seen() {
    let (mut rig, tx) = checking("spinner");
    let fast = |chat: &Chat| chat.next_wake().is_some_and(|d| d <= SPIN_FRAME);
    // Windows may have animations off here: then it stands still.
    assert_eq!(fast(&rig.chat), animations_enabled());
    tx.send(Listed::SoFar(vec!["a".into()])).unwrap();
    rig.chat.models_listed();
    assert_eq!(fast(&rig.chat), animations_enabled(), "the rest are still checked");
    rig.chat.view.models.providers = true;
    assert!(!fast(&rig.chat));
    rig.chat.view.models.providers = false;
    rig.chat.view.models_open = false;
    assert!(!fast(&rig.chat));
    rig.chat.view.models_open = true;
    rig.chat.visible = false;
    assert!(!fast(&rig.chat));
    rig.chat.visible = true;
    tx.send(Listed::All(Ok(vec!["a".into()]))).unwrap();
    rig.chat.models_listed();
    assert!(!fast(&rig.chat));
    let spin = super::super::models::spin_at;
    assert_eq!((spin(0), spin(250)), (0.0, 90.0));
}

#[test]
fn looking_away_keeps_the_panels_the_attachments_and_the_draft() {
    let mut rig = rig("away");
    rig.chat.visible = true;
    write(&mut rig, "half a question");
    rig.chat.attachments.push(FileAttachment { name: "a.txt".into(), ..Default::default() });
    rig.chat.view.side = Some(PanelTab::Screen);
    rig.chat.open_settings(crate::shell::dialogs::sample_settings_page);
    rig.chat.view.side = Some(PanelTab::Screen);
    rig.chat.hide_unfocused();
    assert!(!rig.chat.visible && rig.chat.next_wake().is_none());
    assert!(rig.chat.view.settings.is_some() && rig.chat.view.side == Some(PanelTab::Screen));
    assert!(!rig.chat.is_done(), "a new window could not bring these back");
    assert_eq!((rig.chat.draft().as_str(), rig.chat.attachments.len()), ("half a question", 1));
    // A question from Spotlight is not answered behind the settings.
    rig.chat.ask("hi");
    assert!(rig.chat.view.settings.is_none() && rig.chat.view.side.is_none());
}

#[test]
fn unfinished_things_hold_the_chat_open() {
    let mut rig = rig("held");
    assert!(!rig.chat.is_held());
    rig.chat.view.dragging_files = true;
    assert!(rig.chat.is_held());
    rig.chat.view.dragging_files = false;
    rig.chat.view.confirm_delete = Some("x".into());
    assert!(rig.chat.is_held());
    rig.chat.view.confirm_delete = None;
    let (_tx, rx) = std::sync::mpsc::channel();
    rig.chat.screen_job = Some(rx);
    assert!(rig.chat.is_held());
    rig.chat.screen_job = None;
    assert!(!rig.chat.is_held());
}

#[test]
fn a_chat_opened_without_the_focus_does_not_hide() {
    let mut rig = rig("refused");
    // The tests' hidden desktop never makes this window the foreground one.
    rig.chat.visible = true;
    rig.chat.follow_focus(true);
    assert!(rig.chat.visible && rig.chat.blur.wait(rig.chat.started.elapsed()).is_none());
}
