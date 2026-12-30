mod common;
use common::*;
use echo_ui::*;

/// Three 100x30 buttons stacked at y=0, 30, 60 (no spacing), full width of a 100-wide column.
fn three(ui: &mut Ui<'_, Msg>) {
    ui.column(Size::Fixed(100.0), 0.0, |ui| {
        ui.button("A", Msg::A);
        ui.button("B", Msg::B);
        ui.button("C", Msg::C);
    });
}

fn find(s: &Session<Msg>, name: &str) -> WidgetId {
    s.frame().hits.iter().find(|h| h.name == name).unwrap().id
}

#[test]
fn ids_are_stable_across_frames_and_runs() {
    let mut s1 = Session::new();
    let mut s2 = Session::new();
    run(&mut s1, &Input::default(), three);
    run(&mut s1, &Input::default(), three);
    run(&mut s2, &Input::default(), three);
    let ids = |s: &Session<Msg>| s.frame().hits.iter().map(|h| h.id).collect::<Vec<_>>();
    assert_eq!(ids(&s1), ids(&s2));
    let first = ids(&s1);
    run(&mut s1, &Input::default(), three);
    assert_eq!(ids(&s1), first);
}

#[test]
fn id_path_scopes_same_labels_and_duplicates_are_disambiguated() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), |ui| {
        ui.with_id("left", |ui| {
            ui.button("OK", Msg::A);
        });
        ui.with_id("right", |ui| {
            ui.button("OK", Msg::B);
        });
        ui.button("OK", Msg::C);
        ui.button("OK", Msg::C);
    });
    let mut ids: Vec<_> = s.frame().hits.iter().map(|h| h.id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 4);
}

#[test]
fn layout_in_a_column_matches_expected_rects() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    let r: Vec<Rect> = s.frame().hits.iter().map(|h| h.rect).collect();
    assert_eq!(r[0], Rect::new(0.0, 0.0, 100.0, 32.0));
    assert_eq!(r[1], Rect::new(0.0, 32.0, 100.0, 32.0));
    assert_eq!(r[2], Rect::new(0.0, 64.0, 100.0, 32.0));
}

#[test]
fn topmost_hit_wins_with_overlaps() {
    let mut s = Session::new();
    let view = |ui: &mut Ui<'_, Msg>| {
        let id = ui.make_id("under");
        ui.widget(id, Rect::new(0.0, 0.0, 100.0, 100.0), Spec::clickable(Role::Button, "under", Msg::A));
        let id = ui.make_id("over");
        ui.widget(id, Rect::new(50.0, 50.0, 100.0, 100.0), Spec::clickable(Role::Button, "over", Msg::B));
    };
    run(&mut s, &Input::default(), view);
    let f = s.frame();
    assert_eq!(f.hit_test(Point::new(10.0, 10.0)).unwrap().name, "under");
    assert_eq!(f.hit_test(Point::new(60.0, 60.0)).unwrap().name, "over");
    assert_eq!(f.hit_test(Point::new(140.0, 140.0)).unwrap().name, "over");
    assert!(f.hit_test(Point::new(160.0, 160.0)).is_none());
}

#[test]
fn clip_limits_hit_area() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), |ui| {
        ui.clip(Rect::new(0.0, 0.0, 50.0, 50.0), 0.0, |ui| {
            let id = ui.make_id("wide");
            ui.widget(id, Rect::new(0.0, 0.0, 200.0, 50.0), Spec::clickable(Role::Button, "wide", Msg::A));
        });
    });
    let f = s.frame();
    assert!(f.hit_test(Point::new(25.0, 25.0)).is_some());
    assert!(f.hit_test(Point::new(120.0, 25.0)).is_none(), "outside the clip although inside the rect");
}

#[test]
fn opaque_block_hides_hits_below() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), |ui| {
        ui.button("under", Msg::A);
        ui.block(Rect::new(0.0, 0.0, 300.0, 200.0), "scrim");
    });
    let h = s.frame().hit_test(Point::new(10.0, 10.0)).unwrap();
    assert_eq!(h.name, "scrim");
}

#[test]
fn hover_press_click_sequence() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three); // first frame: record only
                                           // Move onto B.
    let ev = run(&mut s, &at(10.0, 40.0), three);
    let b = find(&s, "B");
    assert!(ev.iter().any(|e| matches!(e, Event::HoverChanged { to: Some(id), .. } if *id == b)));
    assert!(s.interaction.is_hovered(b) && !s.interaction.is_pressed(b));
    assert_eq!(s.interaction.cursor(), Cursor::Hand);
    // Press.
    let ev = run(&mut s, &at(10.0, 40.0).press(Button::Left), three);
    assert!(ev.iter().all(|e| !matches!(e, Event::Click { .. })));
    assert!(s.interaction.is_pressed(b));
    assert_eq!(s.interaction.focus(), Some(b));
    assert!(!s.interaction.focus_visible(), "mouse focus shows no ring");
    // Release over the same button → click with its action.
    let ev = run(&mut s, &at(10.0, 40.0).release(Button::Left), three);
    let clicks: Vec<_> = ev.iter().filter(|e| matches!(e, Event::Click { .. })).collect();
    assert_eq!(clicks.len(), 1);
    assert!(matches!(clicks[0], Event::Click { action: Some(Msg::B), keyboard: false, .. }));
    assert!(!s.interaction.is_pressed(b));
}

#[test]
fn view_sees_clicked_in_the_same_frame() {
    let mut s = Session::new();
    let mut seen = Vec::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &at(10.0, 10.0).press(Button::Left), three);
    run(&mut s, &at(10.0, 10.0).release(Button::Left), |ui| {
        ui.column(Size::Fixed(100.0), 0.0, |ui| {
            seen.push(ui.button("A", Msg::A).clicked);
            seen.push(ui.button("B", Msg::B).clicked);
        });
    });
    assert_eq!(seen, [true, false]);
}

#[test]
fn release_elsewhere_cancels_click() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &at(10.0, 10.0).press(Button::Left), three);
    run(&mut s, &at(10.0, 45.0).hold(Button::Left), three);
    let b = find(&s, "A");
    assert!(!s.interaction.is_pressed(b), "pointer left the pressed button");
    let ev = run(&mut s, &at(10.0, 45.0).release(Button::Left), three);
    assert!(ev.iter().all(|e| !matches!(e, Event::Click { .. })));
}

#[test]
fn right_and_middle_clicks_report_their_button() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &at(10.0, 10.0).press(Button::Middle), three);
    let ev = run(&mut s, &at(10.0, 10.0).release(Button::Middle), three);
    assert!(ev.iter().any(|e| matches!(e, Event::Click { button: Button::Middle, .. })));
}

fn draggable(ui: &mut Ui<'_, Msg>) {
    let id = ui.make_id("thumb");
    let mut spec = Spec::clickable(Role::Slider, "thumb", Msg::Drag);
    spec.draggable = true;
    ui.widget(id, Rect::new(0.0, 0.0, 100.0, 20.0), spec);
}

#[test]
fn drag_starts_only_after_threshold_and_suppresses_click() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), draggable);
    run(&mut s, &at(10.0, 10.0).press(Button::Left), draggable);
    // 3 px: below threshold.
    let ev = run(&mut s, &at(13.0, 10.0).hold(Button::Left), draggable);
    assert!(ev.iter().all(|e| !matches!(e, Event::DragStart { .. })));
    // 6 px: drag starts and reports the first move.
    let ev = run(&mut s, &at(16.0, 10.0).hold(Button::Left), draggable);
    assert!(ev.iter().any(|e| matches!(e, Event::DragStart { .. })));
    assert!(ev.iter().any(|e| matches!(e, Event::DragMove { delta, .. } if delta.x == 6.0)));
    // Further move.
    let ev = run(&mut s, &at(40.0, 10.0).hold(Button::Left), draggable);
    assert!(ev.iter().any(|e| matches!(e, Event::DragMove { delta, .. } if delta.x == 30.0)));
    // Release → DragEnd, no Click.
    let ev = run(&mut s, &at(40.0, 10.0).release(Button::Left), draggable);
    assert!(ev.iter().any(|e| matches!(e, Event::DragEnd { .. })));
    assert!(ev.iter().all(|e| !matches!(e, Event::Click { .. })));
}

#[test]
fn non_draggable_never_drags_and_small_wobble_still_clicks_draggable() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &at(10.0, 10.0).press(Button::Left), three);
    let ev = run(&mut s, &at(30.0, 12.0).hold(Button::Left), three);
    assert!(ev.iter().all(|e| !matches!(e, Event::DragStart { .. })));

    let mut s = Session::new();
    run(&mut s, &Input::default(), draggable);
    run(&mut s, &at(10.0, 10.0).press(Button::Left), draggable);
    run(&mut s, &at(12.0, 11.0).hold(Button::Left), draggable);
    let ev = run(&mut s, &at(12.0, 11.0).release(Button::Left), draggable);
    assert!(ev.iter().any(|e| matches!(e, Event::Click { .. })));
}

#[test]
fn escape_cancels_a_drag_then_bubbles_when_idle() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), draggable);
    run(&mut s, &at(10.0, 10.0).press(Button::Left), draggable);
    run(&mut s, &at(30.0, 10.0).hold(Button::Left), draggable);
    let ev = run(&mut s, &at(30.0, 10.0).hold(Button::Left).with_key(KeyPress::plain(Key::Escape)), draggable);
    assert!(ev.iter().any(|e| matches!(e, Event::DragCancel { .. })));
    assert!(ev.iter().all(|e| !matches!(e, Event::Escape)));
    let ev = run(&mut s, &at(30.0, 10.0).with_key(KeyPress::plain(Key::Escape)), draggable);
    assert!(ev.iter().any(|e| matches!(e, Event::Escape)));
}

#[test]
fn tab_and_shift_tab_cycle_with_wrap_and_show_ring() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    let (a, b, c) = (find(&s, "A"), find(&s, "B"), find(&s, "C"));
    let tab =
        |sh: bool| Input::default().with_key(if sh { KeyPress::shift(Key::Tab) } else { KeyPress::plain(Key::Tab) });
    run(&mut s, &tab(false), three);
    assert_eq!(s.interaction.focus(), Some(a));
    assert!(s.interaction.focus_visible());
    run(&mut s, &tab(false), three);
    assert_eq!(s.interaction.focus(), Some(b));
    run(&mut s, &tab(false), three);
    run(&mut s, &tab(false), three);
    assert_eq!(s.interaction.focus(), Some(a), "wraps");
    run(&mut s, &tab(true), three);
    assert_eq!(s.interaction.focus(), Some(c), "shift+tab wraps backwards");
}

#[test]
fn enter_and_space_activate_focused_widget() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &Input::default().with_key(KeyPress::plain(Key::Tab)), three);
    run(&mut s, &Input::default().with_key(KeyPress::plain(Key::Tab)), three);
    for k in [Key::Enter, Key::Space] {
        let ev = run(&mut s, &Input::default().with_key(KeyPress::plain(k)), three);
        assert!(ev.iter().any(|e| matches!(e, Event::Click { action: Some(Msg::B), keyboard: true, .. })));
    }
}

#[test]
fn disabled_widgets_are_skipped_by_focus_and_ignore_clicks() {
    let view = |ui: &mut Ui<'_, Msg>| {
        ui.column(Size::Fixed(100.0), 0.0, |ui| {
            ui.button("A", Msg::A);
            ui.disabled(true, |ui| {
                ui.button("B", Msg::B);
            });
            ui.button("C", Msg::C);
        });
    };
    let mut s = Session::new();
    run(&mut s, &Input::default(), view);
    assert_eq!(s.frame().focus_order.len(), 2);
    let tab = || Input::default().with_key(KeyPress::plain(Key::Tab));
    run(&mut s, &tab(), view);
    run(&mut s, &tab(), view);
    assert_eq!(s.interaction.focus(), Some(find(&s, "C")));
    run(&mut s, &at(10.0, 40.0).press(Button::Left), view);
    let ev = run(&mut s, &at(10.0, 40.0).release(Button::Left), view);
    assert!(ev.iter().all(|e| !matches!(e, Event::Click { .. })));
    assert!(!s.frame().hit(find(&s, "B")).unwrap().enabled);
}

fn tabs(ui: &mut Ui<'_, Msg>) {
    ui.column(Size::Fixed(100.0), 0.0, |ui| {
        ui.button("Before", Msg::A);
        ui.focus_group("tabs", |ui| {
            ui.button("T1", Msg::A);
            ui.button("T2", Msg::B);
            ui.button("T3", Msg::C);
        });
        ui.button("After", Msg::A);
    });
}

#[test]
fn arrows_move_inside_a_group_and_tab_leaves_it() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), tabs);
    let key = |k: Key| Input::default().with_key(KeyPress::plain(k));
    run(&mut s, &key(Key::Tab), tabs); // Before
    run(&mut s, &key(Key::Tab), tabs); // first of the group
    assert_eq!(s.interaction.focus(), Some(find(&s, "T1")));
    run(&mut s, &key(Key::Down), tabs);
    run(&mut s, &key(Key::Right), tabs);
    assert_eq!(s.interaction.focus(), Some(find(&s, "T3")));
    run(&mut s, &key(Key::Down), tabs);
    assert_eq!(s.interaction.focus(), Some(find(&s, "T3")), "no wrap with arrows");
    run(&mut s, &key(Key::Home), tabs);
    assert_eq!(s.interaction.focus(), Some(find(&s, "T1")));
    run(&mut s, &key(Key::End), tabs);
    assert_eq!(s.interaction.focus(), Some(find(&s, "T3")));
    run(&mut s, &key(Key::Tab), tabs);
    assert_eq!(s.interaction.focus(), Some(find(&s, "After")), "one tab stop per group");
    run(&mut s, &Input::default().with_key(KeyPress::shift(Key::Tab)), tabs);
    assert_eq!(s.interaction.focus(), Some(find(&s, "T3")), "re-enters at the last focused member");
}

#[test]
fn arrows_do_nothing_outside_a_group() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &Input::default().with_key(KeyPress::plain(Key::Tab)), three);
    let ev = run(&mut s, &Input::default().with_key(KeyPress::plain(Key::Down)), three);
    // The key reaches the focused widget, navigation ignores it.
    assert!(matches!(ev[..], [Event::Key { .. }]));
    assert_eq!(s.interaction.focus(), Some(find(&s, "A")));
}

#[test]
fn focus_clears_when_widget_disappears() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &Input::default().with_key(KeyPress::plain(Key::Tab)), three);
    run(&mut s, &Input::default(), |ui| {
        ui.column(Size::Fixed(100.0), 0.0, |ui| {
            ui.button("B", Msg::B);
        });
    });
    let ev = run(&mut s, &Input::default(), three);
    assert!(ev.iter().any(|e| matches!(e, Event::FocusChanged { to: None, .. })));
    assert_eq!(s.interaction.focus(), None);
}

#[test]
fn click_on_empty_space_clears_focus() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    run(&mut s, &Input::default().with_key(KeyPress::plain(Key::Tab)), three);
    run(&mut s, &at(250.0, 150.0).press(Button::Left), three);
    assert_eq!(s.interaction.focus(), None);
}

#[test]
fn wheel_goes_to_topmost_scrollable_and_stops_at_opaque() {
    let view = |ui: &mut Ui<'_, Msg>| {
        let id = ui.make_id("list");
        let mut spec = Spec::new(Role::List, "list");
        spec.scroll = true;
        ui.widget(id, Rect::new(0.0, 0.0, 200.0, 200.0), spec);
        ui.button_at(Rect::new(0.0, 0.0, 100.0, 30.0), "btn", Msg::A);
        ui.block(Rect::new(150.0, 0.0, 50.0, 50.0), "popup");
    };
    let mut s = Session::new();
    run(&mut s, &Input::default(), view);
    let ev = run(&mut s, &at(10.0, 10.0).with_wheel(0.0, -3.0), view);
    assert!(ev.iter().any(|e| matches!(e, Event::Scroll { id, delta } if *id == find(&s, "list") && delta.y == -3.0)));
    let ev = run(&mut s, &at(160.0, 10.0).with_wheel(0.0, -3.0), view);
    assert!(ev.iter().all(|e| !matches!(e, Event::Scroll { .. })), "popup swallows the wheel");
}

#[test]
fn interaction_reports_changes_as_input_topic() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    s.interaction.take_changed();
    run(&mut s, &at(250.0, 150.0), three); // nothing under the pointer: no change
    assert_eq!(s.interaction.take_changed(), Topics::NONE);
    run(&mut s, &at(10.0, 10.0), three);
    assert_eq!(s.interaction.take_changed(), Topics::INPUT);
    run(&mut s, &at(11.0, 10.0), three); // still over the same widget
    assert_eq!(s.interaction.take_changed(), Topics::NONE);
}

#[test]
fn a11y_nodes_carry_role_name_state_and_parent() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), |ui| {
        ui.a11y_group(Role::Group, "Toolbar", Rect::new(0.0, 0.0, 300.0, 40.0), |ui| {
            ui.row(Size::Fixed(32.0), 4.0, |ui| {
                ui.icon_button('\u{E767}', "Mute", Msg::A);
                ui.label("Volume");
            });
        });
        ui.toggle("Autostart", true, Msg::Toggle);
        ui.list_row("Chat 1", true, Msg::Row(1));
    });
    let n = &s.frame().a11y_nodes;
    let by = |name: &str| n.iter().find(|x| x.name == name).unwrap();
    let toolbar = by("Toolbar");
    assert_eq!(toolbar.role, Role::Group);
    assert_eq!(by("Mute").role, Role::Button);
    assert_eq!(by("Mute").parent, Some(toolbar.id));
    assert!(by("Mute").focusable);
    assert_eq!(by("Volume").role, Role::Text);
    assert!(!by("Volume").focusable);
    assert_eq!(by("Autostart").role, Role::Switch);
    assert_eq!(by("Autostart").checked, Some(true));
    assert_eq!(by("Chat 1").role, Role::ListItem);
    assert!(by("Chat 1").selected);
    assert_eq!(by("Chat 1").parent, None);
}

#[test]
fn motions_are_declared_and_static_frames_say_so() {
    let mut s = Session::new();
    run(&mut s, &Input::default(), three);
    assert!(s.frame().is_static());
    run(&mut s, &Input::default(), |ui| {
        let id = ui.make_id("p");
        ui.motion(id, Rect::new(0.0, 0.0, 100.0, 4.0), MotionKind::Progress { value: None });
    });
    assert!(!s.frame().is_static());
    assert_eq!(s.frame().motions.len(), 1);
}

#[test]
fn dpi_snap_rounds_to_device_pixels() {
    let mut c = RecordingCanvas::new();
    let th = Theme::dark();
    let i = Interaction::new();
    let inp = Input::default();
    let env = Env { theme: &th, scale: 1.5, input: &inp, interaction: &i, events: &[] };
    let mut got = 0.0;
    Ui::<Msg>::run(&mut c, env, BOUNDS, |ui| got = ui.snap(10.2));
    assert!((got - 10.0 + 1.0 / 3.0 - 1.0 / 3.0).abs() < 1.0); // 15.3 px → 15 px → 10.0
    assert!((got - 10.0).abs() < 1e-6);
}
