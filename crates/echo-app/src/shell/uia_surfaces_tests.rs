//! The trees built from headless frames: no window, no device.

use echo_core::{pill_input::ItemKind, spotlight::Row, textbox::TextBox};
use echo_ui::{A11yItem, DrawOp, Input, RecordingCanvas, Theme, Ui};

use super::*;

fn painted<A: Clone>(size: (f32, f32), view: impl FnOnce(&mut Ui<'_, A>)) -> Session<A> {
    let mut session = Session::new();
    let mut canvas = RecordingCanvas::new();
    let bounds = Rect::new(0.0, 0.0, size.0, size.1);
    session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, view);
    let _: Vec<DrawOp> = canvas.ops;
    session
}

fn named<'a>(tree: &'a A11yTree, start: &str) -> &'a A11yItem {
    let all = || tree.nodes.iter().map(|n| (&n.name, n.role)).collect::<Vec<_>>();
    tree.nodes.iter().find(|n| n.name.starts_with(start)).unwrap_or_else(|| panic!("{start}: {:?}", all()))
}

fn bar_of(data: &BarData, keyboard: bool) -> A11yTree {
    let session = painted((1100.0, 48.0), |ui| {
        view::bar(ui, data, false, 0.0, 0.0);
    });
    bar_tree(data, Some((&session, Point::new(0.0, 700.0))), None, None, keyboard, (1100.0, 800.0))
}

#[test]
fn bar_buttons_have_names_states_and_an_invoke() {
    let mut data = super::super::render::sample_data();
    let entry = |id: &str, kind: &str| echo_core::settings::BarEntry {
        id: id.into(),
        r#type: kind.into(),
        ..Default::default()
    };
    data.layout.entries = vec![entry("pinned", "widget"), entry("volume", "widget"), entry("clock", "widget")];
    if data.layout.entries.is_empty() || data.apps.is_empty() {
        panic!("the sample has apps");
    }
    data.system.volume = Some(0.4);
    data.system.muted = false;
    data.actions.open = Some(PanelKind::Volume);
    let tree = bar_of(&data, false);
    let volume = named(&tree, "Volume 40%");
    assert_eq!((volume.role, volume.expanded), (Role::Button, Some(true)));
    assert!(volume.supports_invoke());
    let clock = named(&tree, "Calendar ");
    assert!(clock.name.contains(&data.clock));
    assert_eq!(clock.expanded, Some(false));
    let first = &data.apps[0];
    let app = named(&tree, &first.name);
    assert_eq!(app.name, a11y_names::app_button(&first.name, first.windows.len(), first.active, first.attention));
    // In window coordinates, under the group of the bar.
    assert!(app.rect.y >= 700.0);
    assert_eq!(tree.nodes[app.parent.expect("parent")].name, "Bar");
    assert_eq!(tree.focused, None, "a bar without the keyboard has no focus");
}

#[test]
fn the_pill_on_the_bar_is_a_field_with_its_state() {
    let mut data = super::super::render::sample_data();
    data.layout.entries =
        vec![echo_core::settings::BarEntry { id: "echo".into(), r#type: "widget".into(), ..Default::default() }];
    data.ask.text = "weather".into();
    data.ask.focused = true;
    let tree = bar_of(&data, true);
    let field = named(&tree, "Ask Echo");
    assert_eq!((field.role, field.value.as_deref()), (Role::Edit, Some("weather")));
    assert!(field.focused);
    assert!(named(&tree, "Voice mode").supports_invoke());
    assert!(tree.nodes.iter().any(|n| n.role == Role::Text && n.parent == field.parent));
}

#[test]
fn a_volume_on_the_pill_is_told_and_hides_the_microphone() {
    let mut data = super::super::render::sample_data();
    data.layout.entries =
        vec![echo_core::settings::BarEntry { id: "echo".into(), r#type: "widget".into(), ..Default::default() }];
    data.pill.volume = Some(echo_core::pill::Volume { value: 0.2, changed_at: data.now });
    data.volume_motion = super::super::pill_volume::VolumeMotion::settled(Some(0.2));
    data.system.muted = false;
    let tree = bar_of(&data, false);
    assert_eq!(named(&tree, "Ask Echo").role, Role::Edit, "still the field to type into");
    assert_eq!(named(&tree, "Volume").name, "Volume 20%");
    assert!(tree.nodes.iter().all(|n| n.name != "Voice mode"));
    data.system.muted = true;
    assert_eq!(named(&bar_of(&data, false), "Volume").name, "Volume 20%, muted");
}

fn quick_of(data: &BarData) -> A11yTree {
    let (w, h) = super::super::quick_view::size_dip(data);
    let size = (w as f32, h as f32);
    let session = painted(size, |ui| view::panel(ui, data, PanelKind::Quick));
    bar_tree(data, None, Some((&session, Point::default(), PanelKind::Quick)), None, false, size)
}

#[test]
fn quick_tiles_are_switches_and_sliders_have_a_range() {
    let mut data = super::super::render::sample_data();
    data.quick = super::super::quick_view::sample();
    data.system.volume = Some(0.3);
    let tree = quick_of(&data);
    let wifi = named(&tree, "Wi-Fi: ");
    assert_eq!((wifi.role, wifi.checked), (Role::Switch, Some(true)));
    assert!(wifi.supports_toggle());
    let volume = tree.nodes.iter().find(|n| n.role == Role::Slider && n.name == "Volume").expect("slider");
    assert_eq!(volume.range.map(|r| (r.0, r.1, r.2.round())), Some((0.0, 100.0, 30.0)));
    assert!(volume.supports_range_value() && !volume.is_range_readonly());
    named(&tree, "Brightness 1");
}

#[test]
fn wifi_and_bluetooth_are_lists() {
    let mut data = super::super::render::sample_data();
    data.quick = super::super::quick_view::sample();
    data.quick.open(View::Wifi);
    let tree = quick_of(&data);
    let home = named(&tree, "Home 5G: ");
    assert_eq!((home.role, home.selected), (Role::ListItem, true));
    let list = &tree.nodes[home.parent.expect("list")];
    assert_eq!((list.role, list.name.as_str()), (Role::List, "Wi-Fi networks"));
    named(&tree, "Forget Home 5G");

    data.quick.open(View::Bluetooth);
    let tree = quick_of(&data);
    assert_eq!(named(&tree, "Mouse: ").role, Role::ListItem);
    named(&tree, "Disconnect Headphones");
}

#[test]
fn the_wifi_password_is_never_in_the_tree() {
    let mut data = super::super::render::sample_data();
    data.quick = super::super::quick_view::sample();
    data.quick.ask_password("Cafe".into());
    data.quick.password = TextBox::from_text("hunter22");
    for shown in [false, true] {
        data.quick.show_password = shown;
        let tree = quick_of(&data);
        let field = named(&tree, "Password");
        assert!(field.password, "shown: {shown}");
        assert_eq!(field.value, None);
        assert!(!format!("{:?}", tree.nodes).contains("hunter22"));
    }
}

fn spotlight_of(state: &mut spotlight::State) -> A11yTree {
    let session = painted((spotlight::WIDTH, spotlight::HEIGHT), |ui| {
        spotlight::view(ui, state);
    });
    spotlight_tree(&session, state)
}

#[test]
fn spotlight_lists_results_and_follows_the_arrows() {
    let row = |title: &str| Row {
        group: "Apps",
        title: title.into(),
        detail: String::new(),
        intent: echo_core::spotlight::Intent::Slash("/x".into()),
        path: None,
        icon: None,
    };
    let mut state = spotlight::State { text: TextBox::from_text("no"), ..Default::default() };
    state.rows = vec![row("Notepad"), row("Notes")];
    let tree = spotlight_of(&mut state);
    let field = named(&tree, "Search");
    assert_eq!((field.role, field.value.as_deref()), (Role::Edit, Some("no")));
    let first = named(&tree, "Notepad");
    assert_eq!((first.role, first.selected), (Role::ListItem, true));
    assert!(first.supports_invoke() && first.supports_selection_item());
    assert_eq!(tree.nodes[first.parent.expect("list")].role, Role::List);
    assert_ne!(tree.focused, Some(first.id));

    state.arrowed = true;
    state.selected = 1;
    let next = spotlight_of(&mut state);
    let second = named(&next, "Notes");
    assert_eq!(next.focused, Some(second.id));
    let diff = echo_ui::A11yDiff::between(&tree, &next);
    assert_eq!(diff.focus_changed, Some(Some(second.id)));
}

#[test]
fn the_pill_window_reads_suggestions_and_the_answer() {
    let items = [echo_core::pill_input::Item {
        kind: ItemKind::App,
        title: "Notepad".into(),
        detail: "App".into(),
        requires_args: false,
        intent: echo_core::spotlight::Intent::Slash("/notepad".into()),
    }];
    let list = painted((600.0, 80.0), |ui| pill_view::list(ui, &items, 0, 0.0, 60.0));
    let shown = PillShown { voice: None, answer: None, items: &items, selected: 0, arrowed: true };
    let tree = pill_tree(None, Some((&list, Point::new(0.0, 50.0))), &shown, (600.0, 200.0));
    let row = named(&tree, "Notepad, App");
    assert_eq!((row.selected, tree.focused), (true, Some(row.id)));

    let empty = painted::<pill_view::Msg>((600.0, 80.0), |_| {});
    let answer = Some(("2+2?", "4", false));
    let shown = PillShown { voice: None, answer, items: &[], selected: 0, arrowed: false };
    let tree = pill_tree(None, Some((&empty, Point::default())), &shown, (600.0, 200.0));
    named(&tree, "Answer: 4");
}

#[test]
fn the_voice_wave_does_not_ask_for_a_new_tree() {
    let field = painted::<pill_view::Msg>((600.0, 40.0), |_| {});
    let key = |level, text: &str| {
        let view = voice::View { phase: voice::Phase::Listening, level, text: text.into() };
        let shown = PillShown { voice: Some(&view), answer: None, items: &[], selected: 0, arrowed: false };
        PillKey::new(Some((&field, Point::default())), None, &shown, (600.0, 40.0))
    };
    assert!(key(0.1, "") == key(0.9, ""));
    assert!(key(0.1, "") != key(0.1, "hi"));
}

/// `cargo test -p echo-app bar_tree_cost -- --nocapture` prints the time of one build.
#[test]
fn bar_tree_cost() {
    let data = super::super::render::sample_data();
    let session = painted((1100.0, 48.0), |ui| {
        view::bar(ui, &data, false, 0.0, 0.0);
    });
    const RUNS: u32 = 200;
    let started = std::time::Instant::now();
    let mut nodes = 0;
    for _ in 0..RUNS {
        let bar = Some((&session, Point::default()));
        nodes = std::hint::black_box(bar_tree(&data, bar, None, None, false, (1100.0, 800.0))).len();
    }
    let each = started.elapsed().as_secs_f64() * 1e6 / f64::from(RUNS);
    println!("bar_tree: {each:.1} us, {nodes} nodes");
}

#[test]
fn notification_card_is_announced_with_its_content_and_close_button() {
    let data = super::super::render::sample_data();
    let notif = echo_core::notifications::WindowsNotification {
        id: 7,
        aumid: "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
        app_name: "Notepad".into(),
        title: "Saved".into(),
        body: "notes.txt".into(),
        extra: 2,
    };
    let size = (360.0, 76.0);
    let session = painted(size, |ui| {
        super::super::pill_notif::draw(ui, Rect::new(0.0, 0.0, size.0, size.1), &notif, None);
    });
    let tree = bar_tree(&data, None, None, Some((&session, Point::new(100.0, 620.0))), false, (1100.0, 800.0));
    let group = named(&tree, "Notification");
    assert_eq!(group.role, Role::Group);
    let open = named(&tree, "Notepad. Saved. notes.txt");
    assert_eq!(open.role, Role::Button);
    assert!(open.supports_invoke());
    assert!(open.rect.x >= 100.0 && open.rect.y >= 620.0);
    assert_eq!(tree.nodes[open.parent.expect("parent")].name, "Notification");
    let close = named(&tree, "Hide from pill");
    assert_eq!(close.role, Role::Button);
    assert!(close.supports_invoke());
    assert_eq!(tree.focused, None);
}
