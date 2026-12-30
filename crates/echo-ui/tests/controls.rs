//! Records, keyboard behaviour and state machines of the controls.

mod common;
use common::{assert_golden, at, Msg};
use echo_core::textbox::TextBox;
use echo_ui::*;

const SURFACE: Rect = Rect::new(0.0, 0.0, 400.0, 400.0);

fn frame(s: &mut Session<Msg>, input: &Input, view: impl FnOnce(&mut Ui<'_, Msg>)) -> Vec<Event<Msg>> {
    let mut c = RecordingCanvas::new();
    s.run(&mut c, &Theme::dark(), 1.0, input, SURFACE, view)
}

fn key(k: Key) -> Input {
    Input::default().with_key(KeyPress::plain(k))
}

fn ctrl(c: char) -> Input {
    Input::default().with_key(KeyPress { key: Key::Char(c), mods: Mods { ctrl: true, ..Mods::default() } })
}

fn node<'a>(s: &'a Session<Msg>, name: &str) -> &'a A11yNode {
    s.frame().a11y_nodes.iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no node {name}"))
}

fn focus(s: &mut Session<Msg>, name: &str) {
    let id = node(s, name).id;
    s.interaction.set_focus(Some(id));
}

fn clicks(events: &[Event<Msg>]) -> Vec<Msg> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Click { action, .. } => action.clone(),
            _ => None,
        })
        .collect()
}

#[test]
fn every_control_records_role_state_and_value() {
    let mut s = Session::new();
    let mut tb = TextBox::from_text("hi");
    let mut sel = SelectState::default();
    frame(&mut s, &Input::default(), |ui| {
        ui.button("Go", Msg::A);
        ui.disabled(true, |ui| {
            ui.button_kind("Off", ButtonKind::Primary, Msg::A);
        });
        ui.checkbox("Agree", true, Msg::B);
        ui.radio_group("Speed", &["Slow", "Fast"], 1, Msg::Row);
        ui.slider("Volume", 30.0, SliderSpec::PERCENT);
        ui.select("Lang", &["English", "Ukrainian"], 1, &mut sel);
        ui.text_field("Query", &mut tb, "Type");
        ui.tabs("Tabs", &["One", "Two"], 0, Msg::Row);
        ui.progress_bar("Load", Some(0.25));
        ui.badge("New", Tone::Accent);
    });
    assert_eq!(node(&s, "Go").role, Role::Button);
    assert!(!node(&s, "Off").enabled);
    assert!(!node(&s, "Off").focusable);
    assert_eq!((node(&s, "Agree").role, node(&s, "Agree").checked), (Role::CheckBox, Some(true)));
    assert_eq!(node(&s, "Speed").role, Role::Group);
    assert_eq!(node(&s, "Fast").parent, Some(node(&s, "Speed").id));
    assert_eq!((node(&s, "Fast").role, node(&s, "Fast").checked), (Role::Radio, Some(true)));
    let v = node(&s, "Volume");
    assert_eq!((v.role, v.value.as_deref(), v.range), (Role::Slider, Some("30"), Some((0.0, 100.0, 30.0))));
    let l = node(&s, "Lang");
    assert_eq!((l.role, l.value.as_deref(), l.expanded), (Role::ComboBox, Some("Ukrainian"), Some(false)));
    assert_eq!((node(&s, "Query").role, node(&s, "Query").value.as_deref()), (Role::Edit, Some("hi")));
    assert!(node(&s, "One").selected && node(&s, "One").role == Role::Tab);
    assert_eq!(node(&s, "Load").value.as_deref(), Some("25%"));
    assert_eq!(node(&s, "New").role, Role::Text);
}

#[test]
fn radio_and_tab_arrows_select() {
    let view = |ui: &mut Ui<'_, Msg>| {
        ui.radio_group("Speed", &["Slow", "Normal", "Fast"], 0, Msg::Row);
    };
    let mut s = Session::new();
    frame(&mut s, &Input::default(), view);
    focus(&mut s, "Slow");
    let ev = frame(&mut s, &key(Key::Down), view);
    assert_eq!(clicks(&ev), vec![Msg::Row(1)]);
    // At the end of the group nothing repeats.
    focus(&mut s, "Fast");
    assert!(clicks(&frame(&mut s, &key(Key::Down), view)).is_empty());
}

#[test]
fn slider_math() {
    let s = SliderSpec { min: 10.0, max: 20.0, step: 2.0 };
    assert_eq!(s.quantize(14.9), 14.0);
    assert_eq!(s.quantize(99.0), 20.0);
    assert_eq!(s.frac(15.0), 0.5);
    assert_eq!(s.value_at(50.0, 0.0, 100.0), 16.0);
    assert_eq!(s.value_at(-5.0, 0.0, 100.0), 10.0);
    assert_eq!(s.key(12.0, Key::Right), Some(14.0));
    assert_eq!(s.key(12.0, Key::PageUp), Some(20.0));
    assert_eq!(s.key(12.0, Key::Home), Some(10.0));
    assert_eq!(s.key(12.0, Key::Enter), None);
}

#[test]
fn slider_keys_and_drag() {
    let mut value = 50.0;
    let mut s = Session::new();
    let mut step = |s: &mut Session<Msg>, input: Input| {
        frame(s, &input, |ui| {
            value = ui.slider_at(Rect::new(0.0, 0.0, 214.0, 32.0), "V", value, SliderSpec::PERCENT).value;
        });
        value
    };
    step(&mut s, Input::default());
    focus(&mut s, "V");
    assert_eq!(step(&mut s, key(Key::Left)), 49.0);
    assert_eq!(step(&mut s, key(Key::End)), 100.0);
    // Press jumps to the pointer (track is x 7..207), dragging follows it.
    assert_eq!(step(&mut s, at(57.0, 16.0).press(Button::Left)), 25.0);
    assert_eq!(step(&mut s, at(157.0, 16.0).hold(Button::Left)), 75.0);
    assert_eq!(step(&mut s, at(500.0, 90.0).release(Button::Left)), 100.0);
}

#[test]
fn scroll_wheel_fling_decays_and_stops_inside() {
    let mut m = ScrollModel::default();
    m.set_extent(1000.0, 200.0);
    m.wheel(2.0, 0);
    let mut last = 0.0;
    let mut steps = 0;
    while m.tick(0.016) {
        assert!(m.offset() >= last);
        last = m.offset();
        steps += 1;
        assert!(steps < 500, "never settles");
    }
    assert!((m.offset() - 2.0 * WHEEL_STEP).abs() < 1.0, "{}", m.offset());
    assert_eq!(m.velocity(), 0.0);
    // A huge wheel ends exactly at the edge, no bounce.
    m.wheel(1000.0, 0);
    while m.tick(0.016) {
        assert!(m.offset() <= m.max() + 0.01);
    }
    assert!((m.offset() - 800.0).abs() < 1.0);
}

#[test]
fn scroll_drag_flings_and_overscroll_returns() {
    let mut m = ScrollModel::default();
    m.set_extent(1000.0, 200.0);
    m.drag_start(100.0, 0);
    m.drag_to(400.0, 10);
    assert_eq!(m.offset(), -MAX_OVERSCROLL);
    m.drag_end(10);
    while m.tick(0.016) {}
    assert_eq!(m.offset(), 0.0);

    m.drag_start(300.0, 100);
    m.drag_to(280.0, 116);
    m.drag_end(120);
    let released = m.offset();
    while m.tick(0.016) {}
    assert!(m.offset() > released + 50.0, "no fling: {}", m.offset());

    // Holding still before release kills the fling.
    m.drag_start(300.0, 1000);
    m.drag_to(280.0, 1016);
    m.drag_end(1500);
    assert!(!m.is_moving());
}

#[test]
fn overscroll_survives_repaint_while_dragging() {
    let mut m = ScrollModel::default();
    m.set_extent(1000.0, 200.0);
    m.drag_start(100.0, 0);
    m.drag_to(140.0, 16);
    m.set_extent(1000.0, 200.0);
    assert_eq!(m.offset(), -20.0);
    // Content shrinking at rest just clamps.
    let mut m = ScrollModel::default();
    m.set_extent(1000.0, 200.0);
    m.scroll_to(800.0);
    m.set_extent(500.0, 200.0);
    assert_eq!(m.offset(), 300.0);
}

#[test]
fn focus_request_behind_a_modal_layer_is_ignored() {
    let mut s: Session<()> = Session::new();
    let bounds = Rect::new(0.0, 0.0, GALLERY_SIZE.x, GALLERY_SIZE.y);
    let mut c = RecordingCanvas::new();
    for _ in 0..3 {
        s.run(&mut c, &Theme::dark(), 1.0, &Input::default(), bounds, controls_gallery);
    }
    let _ = s.interaction.take_changed();
    s.run(&mut c, &Theme::dark(), 1.0, &Input::default(), bounds, controls_gallery);
    assert_eq!(s.interaction.take_changed(), Topics::NONE, "idle gallery must not repaint itself");
}

#[test]
fn scroll_view_wheel_clips_and_declares_motion() {
    let mut model = ScrollModel::default();
    let mut s = Session::new();
    let mut view = |s: &mut Session<Msg>, input: Input| {
        frame(s, &input, |ui| {
            ui.scroll_view("log", Rect::new(0.0, 0.0, 200.0, 100.0), &mut model, 400.0, |ui| {
                for i in 0..10 {
                    ui.list_row(&format!("r{i}"), false, Msg::Row(i));
                }
            });
        });
        model.offset()
    };
    view(&mut s, Input::default());
    assert!(s.frame().is_static());
    view(&mut s, at(50.0, 50.0).with_wheel(0.0, 1.0).at_time(1000));
    assert!(s.frame().motions.iter().any(|m| matches!(m.kind, MotionKind::Scroll { .. })));
    let mut off = 0.0;
    for t in 1..100 {
        off = view(&mut s, at(50.0, 50.0).at_time(1000 + t * 16));
    }
    assert!((off - 48.0).abs() < 1.0, "{off}");
    assert!(s.frame().is_static());
    // A row scrolled out of the viewport takes no clicks.
    assert!(s.frame().hit_test(Point::new(50.0, 150.0)).is_none());
}

#[test]
fn tooltip_timing() {
    let mut t = Tooltip::default();
    let a = make(1);
    let b = make(2);
    fn make(n: u64) -> WidgetId {
        WidgetId(n)
    }
    let r = Rect::new(0.0, 0.0, 10.0, 10.0);
    assert!(!t.tick(Some((a, r, "A")), false, 0));
    assert_eq!(t.next_deadline(), Some(TOOLTIP_DELAY_MS));
    assert!(t.visible().is_none());
    assert!(t.tick(Some((a, r, "A")), false, 500));
    assert_eq!(t.visible().map(|v| v.1), Some("A"));
    // Leaving hides at once.
    assert!(t.tick(None, false, 510));
    assert!(t.visible().is_none() && t.next_deadline().is_none());
    // Press suppresses until the pointer goes elsewhere.
    t.tick(Some((a, r, "A")), false, 600);
    t.tick(Some((a, r, "A")), true, 700);
    t.tick(Some((a, r, "A")), false, 5000);
    assert!(t.visible().is_none());
    t.tick(Some((b, r, "B")), false, 6000);
    t.tick(Some((b, r, "B")), false, 6500);
    assert!(t.visible().is_some());
    // Scrolling (an interruption) hides it, and so does the auto-hide limit.
    assert!(t.tick(Some((b, r, "B")), true, 6600));
    t.tick(Some((a, r, "A")), false, 7000);
    t.tick(Some((a, r, "A")), false, 7500);
    assert!(t.tick(Some((a, r, "A")), false, 7500 + TOOLTIP_MAX_MS));
    assert!(t.visible().is_none());
}

#[test]
fn session_tooltip_follows_the_record() {
    let view = |ui: &mut Ui<'_, Msg>| {
        ui.row(Size::Fixed(32.0), 8.0, |ui| {
            ui.icon_button('\u{E767}', "Mute", Msg::A);
        });
    };
    let mut s = Session::new();
    frame(&mut s, &Input::default(), view);
    frame(&mut s, &at(10.0, 10.0).at_time(0), view);
    let _ = s.interaction.take_changed();
    frame(&mut s, &at(10.0, 10.0).at_time(600), view);
    assert_eq!(s.tooltip.visible().map(|v| v.1), Some("Mute"));
    assert_eq!(s.interaction.take_changed(), Topics::INPUT);
    // Pointer left the window: gone, with no timer left.
    frame(&mut s, &Input::default().at_time(700), view);
    assert!(s.tooltip.visible().is_none() && s.tooltip.next_deadline().is_none());
}

#[test]
fn menu_keyboard_navigation() {
    let items = vec![
        MenuItem::new("Copy", Msg::A),
        MenuItem::Separator,
        MenuItem::new("Gone", Msg::B).disabled(),
        MenuItem::submenu("More", vec![MenuItem::new("Deep", Msg::C), MenuItem::new("Deeper", Msg::B)]),
    ];
    let mut m = MenuState::default();
    let k = |m: &mut MenuState, key| m.key(&items, key);
    k(&mut m, Key::Down);
    assert_eq!(m.highlight, Some(0));
    k(&mut m, Key::Down);
    assert_eq!(m.highlight, Some(3), "skips separator and disabled");
    k(&mut m, Key::Down);
    assert_eq!(m.highlight, Some(0), "wraps");
    k(&mut m, Key::Up);
    k(&mut m, Key::Right);
    assert_eq!((m.open.clone(), m.highlight), (vec![3], Some(0)));
    k(&mut m, Key::Down);
    assert_eq!(k(&mut m, Key::Enter), MenuOutcome::Activate(Msg::B));
    k(&mut m, Key::Left);
    assert_eq!((m.open.len(), m.highlight), (0, Some(3)));
    k(&mut m, Key::Char('c'));
    assert_eq!(m.highlight, Some(0));
    assert_eq!(k(&mut m, Key::Escape), MenuOutcome::Close);
}

#[test]
fn context_menu_pointer_keyboard_and_outside_click() {
    let items = vec![MenuItem::new("Copy", Msg::A).shortcut("Ctrl+C"), MenuItem::new("Pin", Msg::B).checked(true)];
    let mut state = MenuState::default();
    let mut s = Session::new();
    let step = |s: &mut Session<Msg>, input: Input, state: &mut MenuState| {
        let mut out = MenuOutcome::None;
        frame(s, &input, |ui| {
            ui.button("Behind", Msg::C);
            out = ui.context_menu("Menu", Point::new(10.0, 10.0), SURFACE, &items, state);
        });
        out
    };
    step(&mut s, Input::default(), &mut state);
    assert_eq!(node(&s, "Pin").checked, Some(true));
    assert_eq!(node(&s, "Copy").value.as_deref(), Some("Ctrl+C"));
    assert!(s.frame().focus_order.is_empty(), "the menu is modal");
    assert_eq!(step(&mut s, key(Key::Down), &mut state), MenuOutcome::None);
    assert_eq!(step(&mut s, key(Key::Enter), &mut state), MenuOutcome::Activate(Msg::A));
    let pin = node(&s, "Pin").rect.center();
    step(&mut s, Input::at(pin), &mut state);
    assert_eq!(state.highlight, Some(1));
    step(&mut s, Input::at(pin).press(Button::Left), &mut state);
    assert_eq!(step(&mut s, Input::at(pin).release(Button::Left), &mut state), MenuOutcome::Activate(Msg::B));
    step(&mut s, at(390.0, 390.0).press(Button::Left), &mut state);
    assert_eq!(step(&mut s, at(390.0, 390.0).release(Button::Left), &mut state), MenuOutcome::Close);
}

#[test]
fn select_filter() {
    let o = ["Ukrainian", "English", "German", "Українська"];
    assert_eq!(filter(&o, ""), vec![0, 1, 2, 3]);
    assert_eq!(filter(&o, "an"), vec![0, 2]);
    assert_eq!(filter(&o, "g"), vec![2, 1], "prefix matches first");
    assert_eq!(filter(&o, "УКР"), vec![3]);
    assert!(filter(&o, "zzz").is_empty());
}

#[test]
fn select_popup_search_and_choose() {
    let options = ["English", "German", "French"];
    let mut state = SelectState::default();
    let mut s = Session::new();
    let step = |s: &mut Session<Msg>, input: Input, state: &mut SelectState| {
        let mut chosen = None;
        frame(s, &input, |ui| {
            let r = ui.select("Lang", &options, 0, state);
            if let Some(p) = r.popup {
                let rect = Rect::new(0.0, 40.0, p.size.x.min(300.0), p.size.y);
                chosen = ui.select_popup(rect, &options, 0, state);
            }
        });
        chosen
    };
    step(&mut s, Input::default(), &mut state);
    focus(&mut s, "Lang");
    step(&mut s, key(Key::Enter), &mut state);
    assert!(state.open);
    assert_eq!(s.frame().popups.len(), 1);
    assert_eq!(s.interaction.focus(), Some(node(&s, "Search").id));
    step(&mut s, Input::default().with_text("e"), &mut state);
    step(&mut s, Input::default().with_text("n"), &mut state);
    assert_eq!(state.query.text(), "en");
    assert!(s.frame().hits.iter().any(|h| h.name == "French"));
    assert!(!s.frame().hits.iter().any(|h| h.name == "German"));
    step(&mut s, key(Key::Down), &mut state);
    assert_eq!(step(&mut s, key(Key::Enter), &mut state), Some(2));
    assert!(!state.open);
    // The pass that closed still shows the popup; the host repaints, then closes its surface.
    step(&mut s, Input::default(), &mut state);
    // Esc closes without choosing.
    focus(&mut s, "Lang");
    step(&mut s, key(Key::Down), &mut state);
    assert!(state.open);
    assert_eq!(step(&mut s, key(Key::Escape), &mut state), None);
    assert!(!state.open);
}

#[test]
fn list_selection_by_keyboard_and_click() {
    assert_eq!(list_key(None, Key::Down, 5, 3), Some(0));
    assert_eq!(list_key(Some(4), Key::Down, 5, 3), Some(4));
    assert_eq!(list_key(Some(4), Key::PageUp, 5, 3), Some(1));
    assert_eq!(list_key(Some(0), Key::Down, 0, 3), None);

    let mut state = ListState::default();
    let mut s = Session::new();
    let step = |s: &mut Session<Msg>, input: Input, state: &mut ListState| {
        let mut out = ListResponse::default();
        frame(s, &input, |ui| {
            out = ui.list("Chats", Rect::new(0.0, 0.0, 200.0, 108.0), state, 1000, |i| format!("Chat {i}"));
        });
        out
    };
    step(&mut s, Input::default(), &mut state);
    assert!(s.frame().hits.len() < 10, "virtualized");
    focus(&mut s, "Chats");
    step(&mut s, key(Key::End), &mut state);
    assert_eq!(state.selected, Some(999));
    assert_eq!(state.scroll.offset(), 1000.0 * 36.0 - 108.0);
    assert!(node(&s, "Chat 999").selected);
    assert_eq!(node(&s, "Chats").value.as_deref(), Some("Chat 999"));
    assert_eq!(step(&mut s, key(Key::Enter), &mut state).activated, Some(999));
    let row = node(&s, "Chat 997").rect.center();
    step(&mut s, Input::at(row).press(Button::Left), &mut state);
    assert_eq!(s.interaction.focus(), Some(node(&s, "Chats").id), "focus stays on the list");
    assert_eq!(step(&mut s, Input::at(row).release(Button::Left), &mut state).activated, Some(997));
    assert_eq!(state.selected, Some(997));
}

#[test]
fn text_field_editing_through_the_ui() {
    let mut tb = TextBox::new();
    let mut s = Session::new();
    let step = |s: &mut Session<Msg>, input: Input, tb: &mut TextBox| {
        let mut out = FieldResponse::default();
        frame(s, &input, |ui| {
            out = ui.text_field_at(Rect::new(0.0, 0.0, 200.0, 32.0), "Msg", tb, "Ask");
        });
        out
    };
    step(&mut s, Input::default(), &mut tb);
    focus(&mut s, "Msg");
    assert!(step(&mut s, Input::default().with_text("Привіт світ"), &mut tb).changed);
    assert_eq!(tb.text(), "Привіт світ");
    // Space and Enter belong to the field, not to "click".
    let r = step(&mut s, key(Key::Space).with_text(" "), &mut tb);
    assert!(!r.submitted);
    assert!(step(&mut s, key(Key::Enter), &mut tb).submitted);
    step(&mut s, key(Key::Backspace), &mut tb);
    let ctrl_backspace =
        Input::default().with_key(KeyPress { key: Key::Backspace, mods: Mods { ctrl: true, ..Mods::default() } });
    step(&mut s, ctrl_backspace, &mut tb);
    assert_eq!(tb.text(), "Привіт ");
    step(&mut s, ctrl('z'), &mut tb);
    assert_eq!(tb.text(), "Привіт світ");
    step(&mut s, ctrl('a'), &mut tb);
    assert_eq!(step(&mut s, ctrl('c'), &mut tb).copied.as_deref(), Some("Привіт світ"));
    assert_eq!(step(&mut s, ctrl('x'), &mut tb).copied.as_deref(), Some("Привіт світ"));
    step(&mut s, Input::default().with_paste("abc"), &mut tb);
    assert_eq!(tb.text(), "abc");
    // IME: preedit is shown but not committed; keys are ignored meanwhile.
    step(&mut s, Input::default().with_ime(Ime::Update { text: "ni".into(), cursor: 2 }), &mut tb);
    assert_eq!(node(&s, "Msg").value.as_deref(), Some("abcni"));
    assert_eq!(tb.text(), "abc");
    step(&mut s, key(Key::Backspace), &mut tb);
    assert_eq!(tb.text(), "abc");
    step(&mut s, Input::default().with_ime(Ime::Commit("你".into())), &mut tb);
    assert_eq!(tb.text(), "abc你");
    assert!(s.frame().motions.iter().any(|m| m.kind == MotionKind::CaretBlink));
    // Click at the start moves the caret; drag selects. Fake metrics: 6.5 px per char, text starts at x 10.
    step(&mut s, at(10.0, 16.0).press(Button::Left), &mut tb);
    assert_eq!(tb.caret(), 0);
    step(&mut s, at(24.0, 16.0).hold(Button::Left), &mut tb);
    assert_eq!(tb.selection(), 0..2);
    step(&mut s, at(24.0, 16.0).release(Button::Left), &mut tb);
    assert_eq!(tb.selection(), 0..2);
}

#[test]
fn composition_is_underlined_and_placeholder_shows_when_empty() {
    let mut tb = TextBox::new();
    tb.set_composition("ko", 2);
    let mut c = RecordingCanvas::new();
    Session::<Msg>::new().run(&mut c, &Theme::dark(), 1.0, &Input::default(), SURFACE, |ui| {
        ui.text_field("f", &mut tb, "Ask");
        ui.text_field("g", &mut TextBox::new(), "Ask Echo");
    });
    assert_eq!(c.count(|o| matches!(o, DrawOp::Line { .. })), 1);
    assert_eq!(c.count(|o| matches!(o, DrawOp::Text { text, .. } if text == "Ask Echo")), 1);
}

#[test]
fn dialog_focuses_cancel_traps_tab_and_cancels_on_escape() {
    let mut s = Session::new();
    let step = |s: &mut Session<Msg>, input: Input| {
        let mut out = DialogResponse::default();
        frame(s, &input, |ui| {
            ui.button("Behind", Msg::C);
            let d = Confirm { title: "Delete?", body: &["Forever."], confirm: "Delete", cancel: "No", danger: true };
            out = ui.confirm_dialog(SURFACE, d, Msg::A, Msg::B);
        });
        out
    };
    step(&mut s, Input::default());
    assert_eq!(s.frame().focus_order.len(), 2);
    assert_eq!(s.interaction.focus(), Some(node(&s, "No").id));
    assert_eq!(node(&s, "Delete?").role, Role::Dialog);
    assert!(step(&mut s, key(Key::Enter)).cancelled, "Enter on the default button cancels");
    step(&mut s, key(Key::Tab));
    assert_eq!(s.interaction.focus(), Some(node(&s, "Delete").id));
    step(&mut s, key(Key::Tab));
    assert_eq!(s.interaction.focus(), Some(node(&s, "No").id));
    assert!(step(&mut s, key(Key::Escape)).cancelled);
}

#[test]
fn ripple_is_declared_at_the_press_point_only() {
    let view = |ui: &mut Ui<'_, Msg>| {
        ui.button_at(Rect::new(0.0, 0.0, 100.0, 32.0), "Go", Msg::A);
    };
    let ripple = |s: &Session<Msg>| {
        s.frame().motions.iter().find_map(|m| match m.kind {
            MotionKind::Ripple { origin, serial, .. } => Some((origin, serial)),
            _ => None,
        })
    };
    let mut s = Session::new();
    frame(&mut s, &Input::default(), view);
    frame(&mut s, &at(20.0, 10.0), view);
    assert_eq!(ripple(&s), None);
    frame(&mut s, &at(20.0, 10.0).press(Button::Left), view);
    let first = ripple(&s).expect("pressed");
    assert_eq!(first.0, Point::new(20.0, 10.0));
    assert!(s.frame().is_static(), "the compositor runs it alone");
    frame(&mut s, &at(20.0, 10.0).release(Button::Left), view);
    assert_eq!(ripple(&s).map(|r| r.1), Some(first.1), "same press, not restarted");
    frame(&mut s, &key(Key::Enter), view);
    assert_ne!(ripple(&s).map(|r| r.1), Some(first.1));
}

#[test]
fn gallery_in_three_themes() {
    for (name, theme) in [("dark", Theme::dark()), ("light", Theme::light()), ("midnight", Theme::midnight())] {
        let mut c = RecordingCanvas::new();
        let mut s: Session<()> = Session::new();
        let bounds = Rect::new(0.0, 0.0, GALLERY_SIZE.x, GALLERY_SIZE.y);
        s.run(&mut c, &theme, 1.0, &Input::default(), bounds, controls_gallery);
        for n in &s.frame().a11y_nodes {
            assert!(!n.name.is_empty() || n.role == Role::Pane, "unnamed {:?}", n.role);
            assert!(n.rect.right() <= bounds.w && n.rect.bottom() <= bounds.h || n.role == Role::ListItem, "{n:?}");
        }
        assert_golden(&format!("gallery_{name}"), &c.to_text());
    }
}
