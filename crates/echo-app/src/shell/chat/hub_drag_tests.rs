use super::*;
use echo_ui::{Button, Event, Input, Key, KeyPress, RecordingCanvas, Session, Theme};

fn frame(view: &mut ChatView, session: &mut Session<Msg>, input: Input) -> Vec<Event<Msg>> {
    let live = HashMap::new();
    let data = ChatData {
        messages: vec![],
        headers: &[],
        current: "fixture",
        revision: 0,
        streaming: false,
        can_continue: false,
        provider: "",
        model: String::new(),
        attachments: &[],
        now: 0,
        zone_secs: 0,
        widgets: &live,
    };
    session.run(&mut RecordingCanvas::new(), &Theme::dark(), 1.5, &input, Rect::new(0.0, 0.0, 972.0, 600.0), |ui| {
        view.view(ui, &data);
    })
}
fn tile(view: &State, name: &str) -> Rect {
    view.hits.values().find(|(id, _)| id == name).unwrap().1
}
#[test]
fn plain_click_drag_drop_escape_and_customize_controls_share_ui_interaction() {
    for editing in [false, true] {
        let mut view = ChatView::default();
        view.hub.editing = editing;
        let mut session = Session::new();
        frame(&mut view, &mut session, Input::default());
        let r = tile(&view.hub, "today");
        let start = Point::new(r.x + 130.0, r.y + 45.0);
        frame(&mut view, &mut session, Input::at(start).press(Button::Left));
        frame(&mut view, &mut session, Input::at(Point::new(start.x + 2.0, start.y)).hold(Button::Left));
        assert!(view.hub.drag.is_none());
        let clicked = frame(&mut view, &mut session, Input::at(start).release(Button::Left));
        assert!(clicked.iter().any(|e| matches!(e, Event::Click { action: Some(Msg::HubOpen("calendar")), .. })));
        let original = view.hub.cards.clone();
        let target = tile(&view.hub, "forecast");
        let target = Point::new(target.right() - 25.0, start.y);
        frame(&mut view, &mut session, Input::at(start).press(Button::Left).at_time(100));
        let moved = frame(&mut view, &mut session, Input::at(target).hold(Button::Left).at_time(116));
        assert!(moved.iter().any(|e| matches!(e, Event::DragStart { .. })));
        assert_eq!(view.hub.cards, original);
        assert_eq!(view.hub.preview()[1].id, "today");
        assert!(view.hub.pending_order.is_none());
        let lifted = view.hub.layers.last().unwrap();
        assert!(lifted.held && lifted.id == "today");
        assert!((lifted.rect.x + 6.0 - (target.x - 130.0)).abs() < 0.01);
        let ended = frame(&mut view, &mut session, Input::at(target).release(Button::Left).at_time(132));
        assert!(!ended.iter().any(|e| matches!(e, Event::Click { .. })));
        assert_eq!(view.hub.cards[1].id, "today");
        assert_eq!(view.hub.pending_order.take(), Some(view.hub.cards.clone()));
        assert!(view.hub.drag.is_none());

        let saved = view.hub.cards.clone();
        let r = tile(&view.hub, "today");
        let start = Point::new(r.x + 130.0, r.y + 45.0);
        frame(&mut view, &mut session, Input::at(start).press(Button::Left));
        frame(&mut view, &mut session, Input::at(Point::new(30.0, start.y)).hold(Button::Left));
        assert!(view.hub.drag.is_some());
        frame(&mut view, &mut session, Input::at(start).with_key(KeyPress::plain(Key::Escape)));
        assert!(view.hub.drag.is_none() && view.hub.pending_order.is_none());
        assert_eq!(view.hub.cards, saved);
        frame(&mut view, &mut session, Input::at(start).release(Button::Left));
        if editing {
            let hit = session
                .frame()
                .hits
                .iter()
                .find(|h| h.action == Some(Msg::HubEdit(Edit::Resize(0, Size::Wide))))
                .unwrap();
            let at = hit.rect.center();
            frame(&mut view, &mut session, Input::at(at).press(Button::Left));
            let at = Point::new(at.x + 7.0, at.y);
            frame(&mut view, &mut session, Input::at(at).hold(Button::Left));
            assert!(view.hub.drag.is_none(), "nested controls never pick up a card");
            let events = frame(&mut view, &mut session, Input::at(at).release(Button::Left));
            assert!(events
                .iter()
                .any(|e| matches!(e, Event::Click { action: Some(Msg::HubEdit(Edit::Resize(0, Size::Wide))), .. })));
            assert!(session.frame().hits.iter().any(|h| h.action == Some(Msg::HubEdit(Edit::Move(0, true)))));
        }
    }
}
#[test]
fn edge_scroll_wheel_and_idle_drag_share_the_same_grab_point() {
    let mut view = ChatView::default();
    let mut session = Session::new();
    frame(&mut view, &mut session, Input::default());
    let r = tile(&view.hub, "today");
    let start = Point::new(r.x + 130.0, r.y + 45.0);
    let edge = Point::new(500.0, view.hub.viewport.bottom() - 2.0);
    frame(&mut view, &mut session, Input::at(start).press(Button::Left).at_time(100));
    frame(&mut view, &mut session, Input::at(edge).hold(Button::Left).at_time(116));
    assert!(view.hub.edge_tick);
    frame(&mut view, &mut session, Input::at(edge).hold(Button::Left).at_time(148));
    assert!(view.hub.offset > 0.0);
    let lifted = tile(&view.hub, "today");
    let before = view.hub.offset;
    assert!(view.wheel(edge, 1.0, (972.0, 600.0)));
    frame(&mut view, &mut session, Input::at(edge).hold(Button::Left).at_time(164));
    assert!(view.hub.offset > before);
    assert_eq!(tile(&view.hub, "today"), lifted);
    view.hub.offset = view.hub.max_scroll;
    frame(&mut view, &mut session, Input::at(edge).hold(Button::Left).at_time(180));
    assert!(!view.hub.edge_tick, "no edge timer at the scroll limit");
    let top = Point::new(500.0, view.hub.viewport.y + 2.0);
    let max = view.hub.offset;
    frame(&mut view, &mut session, Input::at(top).hold(Button::Left).at_time(196));
    assert!(view.hub.offset < max, "the top edge scrolls towards earlier cards");
    let middle = Point::new(500.0, view.hub.viewport.center().y);
    frame(&mut view, &mut session, Input::at(middle).hold(Button::Left).at_time(196));
    assert!(!view.hub.edge_tick, "a stationary drag in the middle is idle");
    frame(&mut view, &mut session, Input::at(middle).with_key(KeyPress::plain(Key::Escape)).at_time(212));
    assert!(!view.hub.edge_tick && view.hub.drag.is_none());
}

#[test]
fn music_buttons_send_media_without_opening_or_dragging_and_follow_playback() {
    use echo_core::bar_actions::MediaCommand;
    let mut view = ChatView::default();
    let mut live = HashMap::new();
    super::sample(&mut view, &mut live, false);
    view.hub.cards = vec![Card { id: "music".into(), size: Size::Small }];
    let mut session = Session::new();
    for playing in [true, false] {
        view.hub.music.as_mut().unwrap().playing = playing;
        frame(&mut view, &mut session, Input::default());
        assert_eq!(view.hub.layers[0].spinning, playing);
        for (command, name) in [
            (MediaCommand::Previous, "Previous track"),
            (MediaCommand::PlayPause, if playing { "Pause" } else { "Play" }),
            (MediaCommand::Next, "Next track"),
        ] {
            let hit = session.frame().hits.iter().find(|h| h.action == Some(Msg::HubMedia(command))).unwrap().clone();
            assert_eq!(hit.name, tr(name));
            assert!(hit.enabled && hit.focusable && !hit.draggable);
            assert!(session.frame().focus_order.contains(&hit.id));
            assert!(session
                .frame()
                .a11y_nodes
                .iter()
                .any(|n| n.id == hit.id && n.name == tr(name) && n.role == echo_ui::Role::Button));
            let at = hit.rect.center();
            frame(&mut view, &mut session, Input::at(at).press(Button::Left));
            frame(&mut view, &mut session, Input::at(Point::new(at.x + 7.0, at.y)).hold(Button::Left));
            assert!(view.hub.drag.is_none());
            let events = frame(&mut view, &mut session, Input::at(at).release(Button::Left));
            assert!(events
                .iter()
                .any(|e| matches!(e, Event::Click { action: Some(Msg::HubMedia(got)), .. } if *got == command)));
            assert!(!events.iter().any(|e| matches!(e, Event::Click { action: Some(Msg::HubOpen(_)), .. })));
            session.focus(hit.id);
            for key in [Key::Enter, Key::Space] {
                let events = frame(&mut view, &mut session, Input::default().with_key(KeyPress::plain(key)));
                assert!(events.iter().any(|e| matches!(e, Event::Click { action: Some(Msg::HubMedia(got)), keyboard: true, .. } if *got == command)));
            }
        }
    }
    view.hub.music.as_mut().unwrap().can_prev = false;
    frame(&mut view, &mut session, Input::default());
    let hit = session.frame().hits.iter().find(|h| h.name == tr("Previous track")).unwrap().clone();
    assert!(!hit.enabled && !session.frame().focus_order.contains(&hit.id));
    let at = hit.rect.center();
    frame(&mut view, &mut session, Input::at(at).press(Button::Left));
    frame(&mut view, &mut session, Input::at(Point::new(at.x + 20.0, at.y)).hold(Button::Left));
    assert!(view.hub.drag.is_none());
    frame(&mut view, &mut session, Input::at(at).release(Button::Left));
    view.hub.music = None;
    view.hub.external.remove("music");
    frame(&mut view, &mut session, Input::default());
    assert!(!view.hub.layers[0].spinning);
    assert!(!session.frame().hits.iter().any(|h| matches!(h.action, Some(Msg::HubMedia(_)))));
    let hit = session.frame().hits.iter().find(|h| h.action == Some(Msg::HubOpen("music"))).unwrap();
    assert_eq!(hit.name, tr("Open player"));
    let at = hit.rect.center();
    frame(&mut view, &mut session, Input::at(at).press(Button::Left));
    let events = frame(&mut view, &mut session, Input::at(at).release(Button::Left));
    assert!(events.iter().any(|e| matches!(e, Event::Click { action: Some(Msg::HubOpen("music")), .. })));
}

#[test]
fn music_art_and_controls_have_balanced_insets_in_small_and_large_cards() {
    use echo_ui::DrawOp;
    for size in [Size::Small, Size::Large] {
        for width in [300.0, 880.0, 980.0] {
            let mut view = ChatView::default();
            let mut live = HashMap::new();
            super::sample(&mut view, &mut live, false);
            view.hub.cards = vec![Card { id: "music".into(), size }];
            let data = ChatData {
                messages: vec![],
                headers: &[],
                current: "fixture",
                revision: 0,
                streaming: false,
                can_continue: false,
                provider: "",
                model: String::new(),
                attachments: &[],
                now: 0,
                zone_secs: 0,
                widgets: &live,
            };
            let mut session = Session::new();
            let mut canvas = RecordingCanvas::new();
            session.run(&mut canvas, &Theme::dark(), 1.5, &Input::default(), Rect::new(0.0, 0.0, width, 600.0), |ui| {
                view.view(ui, &data);
            });
            let card = tile(&view.hub, "music");
            if let Some(disc) = view.hub.layers[0].record {
                assert_eq!(disc.y - card.y, card.bottom() - disc.bottom());
                let sleeve = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::FillRRect { rect, radius: 7.0, .. } if rect.w == 88.0 && rect.h == 112.0 => Some(*rect),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(sleeve.y - card.y, card.bottom() - sleeve.bottom());
            }
            let title = canvas
                .ops
                .iter()
                .find_map(|op| match op {
                    DrawOp::Text { text, rect, .. } if text == "Night Walk" => Some(*rect),
                    _ => None,
                })
                .unwrap();
            let buttons: Vec<_> =
                session.frame().hits.iter().filter(|h| matches!(h.action, Some(Msg::HubMedia(_)))).collect();
            assert_eq!(buttons.len(), 3);
            for button in &buttons {
                assert!(button.rect.right() <= card.right() - 14.0);
                assert_eq!(button.clip.unwrap().intersect(&button.rect), button.rect);
            }
            assert!(((title.y - (card.y + 34.0)) - (card.bottom() - 14.0 - buttons[0].rect.bottom())).abs() < 0.1);
        }
    }
}

#[test]
fn music_record_stops_when_scrolled_away_and_in_calm_mode() {
    let mut view = ChatView::default();
    let mut live = HashMap::new();
    super::sample(&mut view, &mut live, false);
    view.hub.cards.retain(|card| card.id != "music");
    view.hub.cards.insert(0, Card { id: "music".into(), size: Size::Small });
    let mut session = Session::new();
    frame(&mut view, &mut session, Input::default());
    assert!(view.hub.layers[0].spinning);
    view.hub.offset = f32::MAX;
    frame(&mut view, &mut session, Input::default());
    assert!(!view.hub.layers[0].spinning);
    view.hub.offset = 0.0;
    view.hub.spring = None;
    frame(&mut view, &mut session, Input::default());
    assert!(!view.hub.layers[0].spinning);
}
