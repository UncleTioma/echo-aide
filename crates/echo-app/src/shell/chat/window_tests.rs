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

#[test]
fn hub_drag_saves_only_on_release_and_escape_keeps_the_window_open() {
    let mut rig = rig("hub-drag");
    rig.chat.visible = true;
    draw(&mut rig);
    let original = rig.chat.view.hub.cards.clone();
    let tile = |rig: &Rig, name: &str| rig.chat.view.hub.hits.values().find(|(id, _)| id == name).unwrap().1;
    let send = |rig: &mut Rig, at: Point, down: bool, up: bool| {
        let at = Point::new(at.x * rig.chat.scale, at.y * rig.chat.scale);
        let input = if down {
            Input::at(at).press(Button::Left)
        } else if up {
            Input::at(at).release(Button::Left)
        } else {
            Input::at(at).hold(Button::Left)
        };
        let theme = crate::shell::services::theme_of(&Settings::default());
        rig.chat.input(&rig.gfx, &theme, input);
    };
    let r = tile(&rig, "today");
    let start = Point::new(r.x + 130.0, r.y + 45.0);
    let end = Point::new(tile(&rig, "forecast").right() - 20.0, start.y);
    send(&mut rig, start, true, false);
    send(&mut rig, end, false, false);
    assert_eq!(rig.chat.conversation.settings.hub_cards_8a, original);
    assert_eq!(rig.chat.view.hub.cards, original);
    assert!(rig.chat.view.hub.drag.is_some());
    key(&mut rig, Key::Escape);
    assert!(rig.chat.visible && rig.chat.view.hub.drag.is_none());
    assert_eq!(rig.chat.view.hub.cards, original);
    send(&mut rig, end, false, true);
    send(&mut rig, start, true, false);
    send(&mut rig, end, false, false);
    send(&mut rig, end, false, true);
    assert_eq!(rig.chat.conversation.settings.hub_cards_8a[1].id, "today");
    assert!(rig.chat.view.hub.drag.is_none() && !rig.chat.view.hub.edge_tick);
    let json = std::fs::read_to_string(rig.dir.join("settings.json")).unwrap();
    let saved = echo_core::settings::parse(&json).0;
    assert_eq!(saved.hub_cards_8a, rig.chat.view.hub.cards);
    assert!(rig.chat.hub_layers.is_some(), "real presentation uses the card sheets");
    assert_ne!(rig.chat.next_wake(), Some(FRAME), "DWM springs require no UI frame timer");
}

#[test]
fn hub_music_messages_leave_the_hub_open_and_hidden_windows_release_layers() {
    use echo_core::bar_actions::MediaCommand;
    let mut rig = rig("hub-music");
    rig.chat.visible = true;
    rig.chat.view.hub.cards = vec![echo_core::hub::Card { id: "music".into(), size: echo_core::hub::Size::Small }];
    let mut data = crate::shell::view::BarData::default();
    crate::shell::actions_view::sample(&mut data);
    rig.chat.hub_snapshot(&data);
    draw(&mut rig);
    assert!(rig.chat.hub_layers.is_some());
    for command in [MediaCommand::Previous, MediaCommand::PlayPause, MediaCommand::Next] {
        rig.chat.act(Msg::HubMedia(command));
        assert_eq!(rig.chat.take_hub_media(), Some(command));
        assert_eq!(rig.chat.take_hub_media(), None);
        assert_eq!(rig.chat.take_hub_open(), None);
        assert!(rig.chat.hub_visible());
    }
    data.actions.music.as_mut().unwrap().playing = false;
    rig.chat.dirty = false;
    rig.chat.hub_snapshot(&data);
    assert!(rig.chat.dirty, "playback notifications repaint the icon even when metadata is unchanged");
    draw(&mut rig);
    assert!(!rig.chat.view.hub.layers[0].spinning);
    data.actions.music.as_mut().unwrap().playing = true;
    rig.chat.hub_snapshot(&data);
    draw(&mut rig);
    rig.chat.open_widget("timer");
    draw(&mut rig);
    assert!(!rig.chat.hub_visible() && rig.chat.hub_layers.is_none());
    rig.chat.act(Msg::NewChat);
    draw(&mut rig);
    assert!(rig.chat.hub_layers.is_some());
    rig.chat.hide();
    assert!(rig.chat.hub_layers.is_none());
    assert_eq!(rig.chat.next_wake(), None);
}

#[test]
fn hub_player_first_click_saves_choice_and_missing_app_reopens_chooser() {
    let mut rig = rig("hub-player");
    rig.chat.visible = true;
    rig.chat.view.hub.cards = vec![echo_core::hub::Card { id: "music".into(), size: echo_core::hub::Size::Small }];
    draw(&mut rig);

    assert_eq!(rig.chat.view.hub.player, echo_core::hub::PlayerChoice::Unset);
    rig.chat.act(Msg::HubOpen("music"));
    assert!(rig.chat.view.hub.player_picker.open);
    assert_eq!(rig.chat.take_hub_open(), None);

    rig.chat.act(Msg::HubPlayerOther);
    assert!(rig.chat.view.hub.player_picker.other);
    key(&mut rig, Key::Escape);
    assert!(rig.chat.view.hub.player_picker.open && !rig.chat.view.hub.player_picker.other && rig.chat.visible);
    key(&mut rig, Key::Escape);
    assert!(!rig.chat.view.hub.player_picker.open && rig.chat.visible);

    rig.chat.act(Msg::HubOpen("music"));
    assert!(rig.chat.view.hub.player_picker.open);
    rig.chat.act(Msg::HubPlayerNothing);
    assert!(!rig.chat.view.hub.player_picker.open);
    assert_eq!(rig.chat.view.hub.player, echo_core::hub::PlayerChoice::Nothing);
    rig.chat.act(Msg::HubOpen("music"));
    assert!(!rig.chat.view.hub.player_picker.open);
    assert_eq!(rig.chat.take_hub_open(), None);

    // While something plays, clicking the card delegates to the shared launch/focus decision
    // even when Unset or Nothing (without opening the chooser).
    let mut playing_data = crate::shell::view::BarData::default();
    crate::shell::actions_view::sample(&mut playing_data);
    rig.chat.hub_snapshot(&playing_data);
    rig.chat.act(Msg::HubOpen("music"));
    assert!(!rig.chat.view.hub.player_picker.open);
    assert_eq!(rig.chat.take_hub_open(), Some("music-launch"));
    rig.chat.hub_snapshot(&crate::shell::view::BarData::default());

    rig.chat.act(Msg::HubChoosePlayer);
    assert!(rig.chat.view.hub.player_picker.open);
    let missing = echo_core::music_player::Player {
        name: "GonePlayer".into(),
        target: r"Z:\echo-missing\GonePlayer.lnk".into(),
        ..Default::default()
    };
    rig.chat.view.hub.player_picker.found = Some(vec![missing.clone()]);
    rig.chat.act(Msg::HubPlayerPick(0));
    assert!(!rig.chat.view.hub.player_picker.open);
    assert_eq!(rig.chat.view.hub.player, echo_core::hub::PlayerChoice::App(missing.clone()));

    rig.chat.act(Msg::HubOpen("music"));
    assert_eq!(rig.chat.take_hub_open(), Some("music-launch"));
    rig.chat.launch_hub_player();
    for _ in 0..200 {
        rig.chat.sync_hub_player();
        if rig.chat.view.hub.player_picker.open {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    draw(&mut rig);
    assert!(rig.chat.view.hub.player_picker.open);
    assert_eq!(rig.chat.view.hub.player, echo_core::hub::PlayerChoice::Unset);
    assert!(rig.chat.view.hub.player_picker.note.contains("GonePlayer"));
}

#[test]
fn chat_set_settings_with_another_language_refreshes_hub_widgets() {
    use echo_brain::feeds::shared::{Policy, SharedFeeds};
    use echo_brain::http::CancelToken;
    use echo_core::{
        hub::SkyData,
        i18n::{tr_for, Language},
        widgets::{Load, NewsArticle, NewsData, Rates, Weather, Widget},
    };
    use std::sync::Arc;

    let mut rig = rig("lang-hub-refresh");
    rig.chat.widgets.live.insert(
        "hub:weather".into(),
        Widget::Weather {
            city: Some("Kyiv".into()),
            state: Load::Ready(Weather {
                sky: SkyData { code: Some(0), ..SkyData::default() },
                hourly: Vec::new(),
                city: "Kyiv".into(),
                temp: 5.0,
                min: 1.0,
                max: 7.0,
                condition: "Clear sky".into(),
                wind: 3.0,
                humidity: 70,
            }),
        },
    );
    rig.chat.widgets.live.insert(
        "hub:rates".into(),
        Widget::Currency {
            crypto: false,
            query: (1.0, "USD".into(), "UAH".into()),
            state: Load::Ready(Rates {
                headline: String::new(),
                note: "Unavailable".into(),
                date: String::new(),
                amount: 1.0,
                from: "USD".into(),
                to: "UAH".into(),
                rows: vec![("USD".into(), "Unavailable".into())],
                items: Vec::new(),
            }),
        },
    );
    rig.chat.widgets.live.insert(
        "hub:news".into(),
        Widget::News {
            topic: "it".into(),
            state: Load::Ready(NewsData {
                topic: "it".into(),
                stale: false,
                articles: vec![NewsArticle {
                    title: "English headline".into(),
                    link: "https://example.invalid/en".into(),
                    source: "Fixture".into(),
                    pub_date: String::new(),
                    description: String::new(),
                }],
            }),
        },
    );
    let feeds = SharedFeeds::new(&rig.dir, Arc::new(|| 100));
    feeds
        .get("news-uk-it", Policy { ttl: 600, keep: 3600 }, &[], false, &CancelToken::new(), |_| {
            Ok(serde_json::json!([{
                "title": "Ukrainian headline",
                "link": "https://example.invalid/uk",
                "source": "Fixture",
                "pub_date": "",
                "description": "",
                "id": "uk-1",
                "image_url": "",
                "category": "it"
            }]))
        })
        .unwrap();
    rig.chat.view.hub.due = Some(Instant::now() + Duration::from_secs(60));

    rig.chat.set_settings(&Settings { language: "uk".into(), ..Settings::default() });

    assert!(rig.chat.view.hub.due.is_none());
    match rig.chat.widgets.live.get("hub:weather") {
        Some(Widget::Weather { state: Load::Ready(w), .. }) => {
            assert_eq!(w.city, "Kyiv");
            assert_eq!(w.condition, echo_brain::feeds::weather::condition(0, "uk"));
        }
        other => panic!("expected kept weather widget, got {other:?}"),
    }
    match rig.chat.widgets.live.get("hub:rates") {
        Some(Widget::Currency { state: Load::Ready(r), .. }) => {
            assert_eq!(r.note, tr_for(Language::Uk, "Unavailable"));
        }
        other => panic!("expected refreshed rates widget, got {other:?}"),
    }
    match rig.chat.widgets.live.get("hub:news") {
        Some(Widget::News { state: Load::Ready(n), .. }) => {
            assert_eq!(n.articles[0].title, "Ukrainian headline");
        }
        other => panic!("expected refreshed news widget, got {other:?}"),
    }
}
