mod common;
use common::*;
use echo_ui::*;

fn render(theme: &Theme, view: impl FnOnce(&mut Ui<'_, Msg>)) -> String {
    let mut s = Session::new();
    let mut c = RecordingCanvas::new();
    s.run(&mut c, theme, 1.0, &Input::default(), BOUNDS, view);
    c.to_text()
}

#[test]
fn golden_toolbar() {
    let text = render(&Theme::dark(), |ui| {
        ui.inset(Insets::all(8.0), 8.0, |ui| {
            ui.label("Volume");
            ui.row(Size::Fixed(32.0), 8.0, |ui| {
                ui.icon_button('\u{E767}', "Mute", Msg::A);
                ui.button("Save", Msg::B);
                ui.button("Cancel", Msg::C);
            });
        });
    });
    assert_golden("toolbar_dark", &text);
}

#[test]
fn golden_settings_panel_light() {
    let text = render(&Theme::light(), |ui| {
        ui.inset(Insets::all(12.0), 4.0, |ui| {
            ui.toggle("Launch at startup", true, Msg::Toggle);
            ui.toggle("Calm motion", false, Msg::Toggle);
            ui.disabled(true, |ui| {
                ui.button("Update", Msg::A);
            });
        });
    });
    assert_golden("settings_light", &text);
}

#[test]
fn golden_list_with_clip_and_selection() {
    let list = VirtualList { count: 50, item_h: 30.0, overscan: 0 };
    let text = render(&Theme::dark(), |ui| {
        ui.virtual_list(&list, Rect::new(0.0, 0.0, 200.0, 70.0), 15.0, |ui, i, r| {
            ui.list_row_at(r, &format!("Chat {i}"), i == 1, Msg::Row(i));
        });
    });
    assert_golden("list_dark", &text);
}

#[test]
fn golden_hover_and_focus_ring_state() {
    let view = |ui: &mut Ui<'_, Msg>| {
        ui.column(Size::Fixed(100.0), 4.0, |ui| {
            ui.button("A", Msg::A);
            ui.button("B", Msg::B);
        });
    };
    let mut s = Session::new();
    let th = Theme::dark();
    let mut c = RecordingCanvas::new();
    s.run(&mut c, &th, 1.0, &Input::default(), BOUNDS, view);
    s.run(&mut c, &th, 1.0, &at(10.0, 10.0).with_key(KeyPress::plain(Key::Tab)), BOUNDS, view);
    let mut c = RecordingCanvas::new();
    s.run(&mut c, &th, 1.0, &at(10.0, 10.0), BOUNDS, view);
    assert_golden("hover_focus_dark", &c.to_text());
}
