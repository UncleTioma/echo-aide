use super::drag::{plan, Held, Label, Plan, Track};
use super::edit::{apply, length_from_drag, snap_length, Drop, EditMsg, EditState, Slot};
use super::place::{layout_groups, place, screens, widget_width, Content, Part, APP_GAP, DIVIDER_GAP};
use super::wheel::{turn, WheelGesture};
use crate::music_player::{hides_idle, room, Room};
use crate::settings::{import, BarEntry, BarLayout};

/// An old-Echo settings file: two screens, a joined group, variants, a vertical dock.
const OLD: &str = r#"{"language":"uk","bar_layout":{"version":5,"dock":"top","length":0.75,"align":"center",
"main_screen":1,"entries":[
 {"id":"apps","type":"widget","at":0.5},
 {"id":"sp-page","type":"spacer","page":true},
 {"id":"start","type":"widget","at":0},
 {"id":"filesearch","type":"widget"},
 {"id":"echo","type":"widget","at":0.5,"preset":"standard"},
 {"id":"cpu","type":"widget","at":1,"variant":"percent"},
 {"id":"ram","type":"widget","variant":"percent","joined":true},
 {"id":"clock","type":"widget","variant":"digital"}
],"items":{"pinned":{"custom":[{"name":"Notes","path":"C:\\n.txt"}]}}}}"#;

fn old() -> BarLayout {
    import::parse(OLD).settings.bar_layout
}

fn ids(l: &BarLayout) -> Vec<&str> {
    l.entries.iter().map(|e| e.id.as_str()).collect()
}

fn entry<'a>(l: &'a BarLayout, id: &str) -> &'a BarEntry {
    l.entries.iter().find(|e| e.id == id).unwrap()
}

const CONTENT: Content = Content {
    apps: 2,
    pinned_apps: 0,
    battery: true,
    ticker: 0.0,
    compact: false,
    editing: false,
    music: Room::Card,
    app_slot: None,
};

#[test]
fn imported_old_layout_looks_the_same() {
    let l = old();
    assert_eq!((l.dock.as_str(), l.length, l.main_screen), ("top", 0.75, 1));
    assert_eq!(ids(&l), ["pinned", "sp-page", "start", "filesearch", "echo", "cpu", "ram", "clock"]);
    assert!(entry(&l, "ram").joined);
    assert_eq!(entry(&l, "cpu").variant, "percent");
    let p = place(&l, CONTENT, 1000.0);
    assert_eq!(p.pages, 2);
    let at = |id: &str| p.items.iter().find(|i| l.entries[i.unit.entry].id == id).copied().unwrap();
    // Screen 1: the shortcut and both apps, centred, in one card.
    assert_eq!(p.items.iter().filter(|i| i.page == 0).count(), 3);
    assert_eq!(p.items[0].unit.part, Part::Shortcut(0));
    assert_eq!(p.cards[0].units, 3);
    assert!((p.cards[0].x + p.cards[0].width / 2.0 - 500.0).abs() < 1.0);
    // Screen 2: left group, centred pill, right group ending at the edge.
    assert_eq!((at("start").page, at("start").x), (1, 0.0));
    assert!(at("filesearch").x > at("start").x + 38.0);
    assert!((at("echo").x + 118.0 - 500.0).abs() < 1.0);
    let clock = at("clock");
    assert!((clock.x + clock.unit.width - 1000.0).abs() < 0.5);
    // Joined widgets touch and share a card.
    assert!((at("cpu").x + at("cpu").unit.width - at("ram").x).abs() < 0.5);
    assert!(p.cards.iter().any(|c| c.units == 2 && c.x == at("cpu").x));
}

#[test]
fn one_screen_scrolls_and_more_screens_spill() {
    let mut l = BarLayout::default();
    let many = Content { apps: 40, ..CONTENT };
    let p = place(&l, many, 600.0);
    assert_eq!(p.pages, 2);
    assert!(p.items.iter().filter(|i| i.page == 0).all(|i| i.x + i.unit.width <= 601.0));
    assert!(p.items.iter().any(|i| i.page == 1 && i.unit.part == Part::App(39)));
    assert_eq!(p.max_scroll, 0.0);
    apply(&mut l, &mut EditState::default(), &EditMsg::RemoveScreen(0));
    let p = place(&l, many, 600.0);
    assert_eq!(p.pages, 1);
    assert!(p.max_scroll > 0.0);
}

#[test]
fn the_last_screen_scrolls_when_it_is_too_full() {
    let l = BarLayout::default();
    let p = place(&l, Content { apps: 40, ..CONTENT }, 600.0);
    let end = p.items.iter().filter(|i| i.page == 1).map(|i| i.x + i.unit.width).fold(0.0, f32::max);
    assert!(end > 600.0);
    assert!((p.last_scroll - (end - 600.0)).abs() < 1.0, "{} {end}", p.last_scroll);
    assert_eq!(place(&l, CONTENT, 4000.0).last_scroll, 0.0);
}

#[test]
fn groups_sit_at_their_fraction_without_overlap() {
    assert_eq!(layout_groups(&[100.0, 100.0], &[0.0, 1.0], 500.0, 6.0), Some(vec![0.0, 400.0]));
    assert_eq!(layout_groups(&[100.0, 100.0], &[0.9, 0.9], 500.0, 6.0), Some(vec![294.0, 400.0]));
    assert_eq!(layout_groups(&[300.0, 300.0], &[0.0, 1.0], 500.0, 6.0), None);
}

#[test]
fn drops_reorder_group_and_cross_screens() {
    let mut l = old();
    let mut s = EditState::default();
    let mut run = |l: &mut BarLayout, t: Drop, id: &str| apply(l, &mut s, &EditMsg::Drop(id.into(), Some(t)));
    assert!(run(&mut l, Drop::Before("start".into()), "clock"));
    assert_eq!(&ids(&l)[2..4], ["clock", "start"]);
    assert!(entry(&l, "clock").at.is_some() && entry(&l, "start").at.is_none());
    assert!(run(&mut l, Drop::Join("cpu".into()), "clock"));
    assert!(entry(&l, "clock").joined);
    assert!(run(&mut l, Drop::Screen(0), "clock"));
    assert!(screens(&l.entries)[0].clone().any(|i| l.entries[i].id == "clock"));
    assert!(run(&mut l, Drop::Group { screen: 1, at: 0.25 }, "ram"));
    assert_eq!(entry(&l, "ram").at, Some(0.25));
    assert!(!run(&mut l, Drop::After("ram".into()), "ram"));
}

#[test]
fn gallery_operations() {
    let mut l = old();
    let mut s = EditState::default();
    let add = EditMsg::Add { id: "weather".into(), variant: "details".into(), screen: 0 };
    assert!(apply(&mut l, &mut s, &add));
    assert_eq!(entry(&l, "weather").variant, "details");
    assert!(!apply(&mut l, &mut s, &add));
    assert!(apply(&mut l, &mut s, &EditMsg::Remove("weather".into())));
    assert!(!apply(&mut l, &mut s, &EditMsg::Remove("echo".into())));
    assert!(apply(&mut l, &mut s, &EditMsg::AddScreen));
    assert_eq!(screens(&l.entries).len(), 3);
    assert!(apply(&mut l, &mut s, &EditMsg::Dock("left")));
    assert!(apply(&mut l, &mut s, &EditMsg::Length(0.5)));
    assert!((l.length - 0.5).abs() < 1e-9);
    assert!(!apply(&mut l, &mut s, &EditMsg::Family(2)));
}

/// `[a] ....... [b c]` on a 600 room starting at 10: a alone on the left, a capsule in the middle.
fn bar() -> (BarLayout, Vec<Slot>) {
    let entry = |id: &str, at: Option<f64>, joined| BarEntry {
        id: id.into(),
        r#type: "widget".into(),
        at,
        joined,
        ..BarEntry::default()
    };
    let layout = BarLayout {
        entries: vec![entry("clock", Some(0.0), false), entry("cpu", Some(0.5), false), entry("ram", None, true)],
        ..BarLayout::default()
    };
    let slot = |id: &str, start: f32, end: f32| Slot { id: id.into(), start, end, groupable: true };
    (layout, vec![slot("clock", 10.0, 50.0), slot("cpu", 270.0, 310.0), slot("ram", 310.0, 350.0)])
}

fn drag(id: &str, pos: f32) -> Plan {
    let (mut layout, slots) = bar();
    layout.entries.push(BarEntry { id: "gpu".into(), r#type: "widget".into(), ..BarEntry::default() });
    let held = Held { id, pos, grab: 20.0, width: 40.0, group: false };
    plan(&layout, &slots, held, Track { lead: 10.0, room: 600.0, screen: 0 })
}

#[test]
fn a_widget_lands_anywhere_along_the_free_length() {
    // Picked up 20 into the widget: its left edge goes to pos - 20.
    let p = drag("gpu", 200.0);
    assert_eq!(p.label, Label::NewGroup(None));
    assert_eq!(p.drop, Drop::Group { screen: 0, at: 170.0 / 560.0 });
    assert_eq!(p.ghost, Some((180.0, 40.0)));
    assert_eq!(p.snap_line, None);
    // Near a quarter point it sticks, and says where.
    let p = drag("gpu", 174.0);
    assert_eq!(p.label, Label::NewGroup(Some(1)));
    assert_eq!(p.drop, Drop::Group { screen: 0, at: 0.25 });
    assert_eq!(p.snap_line, Some(160.0));
    // The ends of the bar hold it inside.
    assert_eq!(drag("gpu", -100.0).drop, Drop::Group { screen: 0, at: 0.0 });
    assert_eq!(drag("gpu", 900.0).drop, Drop::Group { screen: 0, at: 1.0 });
}

#[test]
fn beside_a_group_it_goes_into_it_and_on_a_widget_it_joins() {
    let p = drag("gpu", 60.0);
    assert_eq!((p.drop, p.label), (Drop::After("clock".into()), Label::IntoGroup));
    assert_eq!(p.ghost, Some((10.0 + 40.0 + 8.0, 40.0)));
    assert_eq!(drag("gpu", 262.0).drop, Drop::Before("cpu".into()));
    // Middle half of a single widget: one capsule with it.
    assert_eq!(drag("gpu", 25.0).drop, Drop::JoinBefore("clock".into()));
    let p = drag("gpu", 35.0);
    assert_eq!((p.drop, p.ring), (Drop::Join("clock".into()), Some((10.0, 40.0))));
    // Anywhere on a capsule joins it; the line marks the place.
    let p = drag("gpu", 272.0);
    assert_eq!((p.drop, p.line), (Drop::JoinBefore("cpu".into()), Some(270.0)));
    assert_eq!(drag("gpu", 348.0).drop, Drop::Join("ram".into()));
}

#[test]
fn a_lone_widget_moves_freely_over_its_own_place() {
    assert_eq!(drag("clock", 40.0).drop, Drop::Group { screen: 0, at: 10.0 / 560.0 });
}

#[test]
fn joining_before_keeps_the_group_position() {
    let (mut layout, _) = bar();
    let drop = EditMsg::Drop("clock".into(), Some(Drop::JoinBefore("cpu".into())));
    assert!(apply(&mut layout, &mut EditState::default(), &drop));
    let e: Vec<_> = layout.entries.iter().map(|e| (e.id.as_str(), e.at, e.joined)).collect();
    assert_eq!(e[..3], [("clock", Some(0.5), false), ("cpu", None, true), ("ram", None, true)]);
}

#[test]
fn a_handle_stretches_and_sticks() {
    assert_eq!(length_from_drag(0.5, 500.0, 50.0, true), 0.6);
    assert_eq!(length_from_drag(0.5, 500.0, -500.0, false), 0.3);
    assert_eq!(length_from_drag(0.6, 600.0, 140.0, false), 0.75);
    assert_eq!(snap_length(0.97), 0.97);
    assert_eq!(snap_length(0.98), 1.0);
}

#[test]
fn one_swipe_is_one_screen_and_the_ends_do_not_wrap() {
    let mut g = WheelGesture::default();
    // A swipe with its decaying tail, then a wheel notch after a pause, then back.
    let swipe: i8 = [10.0, 30.0, 60.0, 40.0, 20.0, 10.0, 5.0].iter().zip(0..).map(|(d, i)| g.feed(*d, i * 16)).sum();
    assert_eq!(swipe, 1);
    assert_eq!(g.feed(100.0, 1000), 1);
    assert_eq!(g.feed(-100.0, 2000), -1);
    assert_eq!((turn(0, -1, 3), turn(1, 1, 3), turn(2, 1, 3)), (0, 2, 2));
}

#[test]
fn cancelled_drag_changes_nothing() {
    use super::edit::{apply, released_away, EditMsg, EditState};
    let mut layout = crate::settings::BarLayout::default();
    let before = layout.clone();
    let mut state = EditState::default();
    assert!(!apply(&mut layout, &mut state, &EditMsg::Drag("clock".into(), 10.0)));
    assert!(state.drag.is_some());
    assert!(!apply(&mut layout, &mut state, &EditMsg::CancelDrag));
    assert_eq!((state.drag, layout), (None, before));
    assert!(!released_away(100.0, 20.0, 800.0, 48.0));
    assert!(!released_away(100.0, -5.0, 800.0, 48.0));
    assert!(released_away(100.0, -200.0, 800.0, 48.0));
    assert!(released_away(-40.0, 20.0, 800.0, 48.0));
    assert!(released_away(100.0, 90.0, 800.0, 48.0));
}

#[test]
fn variant_names_are_unique_per_widget() {
    for w in super::catalog::WIDGETS {
        let mut names: Vec<_> =
            crate::settings::variants(w.id).iter().map(|v| super::catalog::variant_label(v)).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "{}", w.id);
    }
}

#[test]
fn screens_move_merge_and_carry_the_main_star() {
    let mut layout = BarLayout::default();
    let mut state = EditState::default();
    apply(&mut layout, &mut state, &EditMsg::SingleScreen);
    apply(&mut layout, &mut state, &EditMsg::AddScreen);
    let count = |l: &BarLayout| super::place::screens(&l.entries).len();
    assert_eq!(count(&layout), 2);
    apply(&mut layout, &mut state, &EditMsg::SetMain(1));
    assert_eq!(layout.main_screen, 1);
    let ids = |l: &BarLayout| l.entries.iter().filter(|e| !e.page).count();
    let n = ids(&layout);
    apply(&mut layout, &mut state, &EditMsg::MoveScreen(1, -1));
    assert_eq!((layout.main_screen, count(&layout), ids(&layout)), (0, 2, n));
    assert!(layout.entries[0].page);
    apply(&mut layout, &mut state, &EditMsg::RemoveScreen(0));
    assert_eq!((layout.main_screen, count(&layout), ids(&layout)), (0, 1, n));
}

#[test]
fn search_state() {
    let mut layout = BarLayout::default();
    let mut state = EditState::default();
    for c in "Cla\u{8}".chars() {
        assert!(!apply(&mut layout, &mut state, &EditMsg::Type(c)));
    }
    assert_eq!(state.query, "Cl");
    assert!(super::catalog::matches("Clock", "Time and calendar", "cal cl"));
    assert!(!super::catalog::matches("Clock", "Time and calendar", "lock"));
}

#[test]
fn divider_only_between_pinned_and_running() {
    let l = BarLayout {
        entries: vec![BarEntry { id: "pinned".into(), r#type: "widget".into(), at: Some(0.0), ..Default::default() }],
        ..BarLayout::default()
    };
    let gaps = |l: &BarLayout, apps, pinned_apps| {
        let p = place(l, Content { apps, pinned_apps, ..CONTENT }, 1000.0);
        let gaps: Vec<f32> = p.items.windows(2).map(|w| w[1].x - w[0].x - w[0].unit.width).collect();
        assert_eq!(p.items.iter().any(|i| i.unit.divided), gaps.contains(&DIVIDER_GAP));
        (gaps, p.cards[0].width)
    };
    let (plain, width) = gaps(&l, 3, 0);
    assert_eq!(plain, [APP_GAP, APP_GAP]);
    assert_eq!(gaps(&l, 3, 3), (plain.clone(), width));
    let (split, wider) = gaps(&l, 3, 2);
    assert_eq!(split, [APP_GAP, DIVIDER_GAP]);
    assert_eq!(wider - width, DIVIDER_GAP - APP_GAP);
    // A custom shortcut alone is a pinned group too.
    let notes = old().items;
    let with_shortcut = BarLayout { items: notes, ..l };
    assert_eq!(gaps(&with_shortcut, 2, 0).0, [DIVIDER_GAP, APP_GAP]);
}

#[test]
fn battery_chip_uses_icon_width_and_details_keeps_148() {
    let chip = BarEntry { id: "battery".into(), r#type: "widget".into(), variant: "chip".into(), ..Default::default() };
    let default = BarEntry { id: "battery".into(), r#type: "widget".into(), ..Default::default() };
    let details =
        BarEntry { id: "battery".into(), r#type: "widget".into(), variant: "details".into(), ..Default::default() };
    let icon_only = BarEntry { id: "password".into(), r#type: "widget".into(), ..Default::default() };
    let icon_w = widget_width(&icon_only, CONTENT);
    assert_eq!(widget_width(&chip, CONTENT), icon_w);
    assert_eq!(widget_width(&default, CONTENT), icon_w);
    assert_eq!(widget_width(&details, CONTENT), 148.0);
    assert_eq!(widget_width(&details, Content { compact: true, ..CONTENT }), icon_w);
}

#[test]
fn the_idle_music_widget_shrinks_hides_and_stays_while_editing() {
    let entry = |id: &str, at| BarEntry { id: id.into(), r#type: "widget".into(), at, ..BarEntry::default() };
    let mut l = BarLayout {
        entries: vec![entry("music", Some(0.0)), entry("start", None), entry("echo", Some(0.5))],
        ..BarLayout::default()
    };
    let mut state = EditState::default();
    let at = |l: &BarLayout, playing, editing, compact| {
        let c = Content { music: room(playing, hides_idle(l), editing), editing, compact, ..CONTENT };
        let p = place(l, c, 1000.0);
        let find = |i: usize| p.items.iter().find(|p| p.unit.entry == i).map(|p| (p.x, p.unit.width));
        (find(0), find(1).unwrap().0, p.cards.len())
    };
    assert_eq!(at(&l, true, false, false), (Some((0.0, 273.0)), 281.0, 3));
    for compact in [false, true] {
        assert_eq!(at(&l, false, false, compact), (Some((0.0, 36.0)), 44.0, 3));
    }
    assert!(apply(&mut l, &mut state, &EditMsg::HideIdleMusic(true)));
    // No room and no gap: the next widget of its group takes the place.
    assert_eq!(at(&l, false, false, false), (None, 0.0, 2));
    assert_eq!(at(&l, false, true, false), (Some((0.0, 36.0)), 44.0, 3));
    assert_eq!(at(&l, true, false, false).0, Some((0.0, 273.0)));
    assert!(apply(&mut l, &mut state, &EditMsg::Undo));
    assert!(!hides_idle(&l));
}

#[test]
fn notifications_widget_is_in_catalog_and_places_as_icon() {
    let w = super::catalog::widget("notifications").expect("notifications widget in catalog");
    assert_eq!(w.name, "Notifications");
    let icon = BarEntry { id: "notifications".into(), r#type: "widget".into(), ..Default::default() };
    let password = BarEntry { id: "password".into(), r#type: "widget".into(), ..Default::default() };
    assert_eq!(widget_width(&icon, CONTENT), widget_width(&password, CONTENT));
}

#[test]
fn downloads_widget_places_as_icon_even_from_saved_layout() {
    let password = BarEntry { id: "password".into(), r#type: "widget".into(), ..Default::default() };
    let icon_w = widget_width(&password, CONTENT);
    let saved = r#"{"bar_layout":{"version":5,"entries":[{"id":"downloads","type":"widget","at":0.5,"width":192,"variant":"full"}]}}"#;
    let layout = import::parse(saved).settings.bar_layout;
    let dl = entry(&layout, "downloads");
    assert_eq!(widget_width(dl, CONTENT), icon_w);
    assert_eq!(widget_width(dl, Content { compact: true, ..CONTENT }), icon_w);
    let placed = place(&layout, CONTENT, 1000.0);
    let item = placed.items.iter().find(|p| layout.entries[p.unit.entry].id == "downloads").unwrap();
    assert_eq!(item.unit.width, icon_w);
}

#[test]
fn gallery_plans_a_widget_absent_from_the_layout() {
    let (layout, slots) = bar();
    let held = |pos| Held { id: "gpu", pos, grab: 20.0, width: 40.0, group: false };
    let track = Track { lead: 10.0, room: 600.0, screen: 0 };
    let p = super::drag::gallery_plan(&layout, &slots, held(30.0), track, "");
    assert_eq!(p.label, Label::Join);
    assert!(matches!(p.drop, Drop::Join(_) | Drop::JoinBefore(_)));
    let p = super::drag::gallery_plan(&layout, &slots, held(174.0), track, "");
    assert_eq!(p.drop, Drop::Group { screen: 0, at: 0.25 });
    assert_eq!(p.ghost, Some((150.0, 40.0)));
    assert!(!layout.entries.iter().any(|e| e.id == "gpu"));
}

#[test]
fn gallery_planning_uses_the_tiles_groupability() {
    let (layout, slots) = bar();
    let held = Held { id: "clock", pos: 290.0, grab: 20.0, width: 40.0, group: false };
    let track = Track { lead: 10.0, room: 600.0, screen: 0 };
    assert_eq!(super::drag::gallery_plan(&layout, &slots, held, track, "digital").label, Label::Join);
    assert_ne!(super::drag::gallery_plan(&layout, &slots, held, track, "analog").label, Label::Join);
}

#[test]
fn gallery_slop_measures_both_axes_from_the_press_and_stays_latched() {
    use super::drag::gallery_moved;
    let origin = (200.0, -500.0);
    assert!(!gallery_moved(origin, origin, 6.0));
    assert!(!gallery_moved(origin, (203.0, -496.0), 6.0));
    assert!(gallery_moved(origin, (205.0, -495.0), 6.0));
    for point in [(207.0, -500.0), (200.0, -507.0)] {
        let mut moved = gallery_moved(origin, point, 6.0);
        moved |= gallery_moved(origin, origin, 6.0);
        assert!(moved);
    }
}

#[test]
fn drag_edge_scrolling_stops_at_limits_and_outside_the_track() {
    use super::drag::{edge_direction, edge_scroll};
    assert_eq!(edge_direction(2.0, 400.0), -1);
    assert_eq!(edge_direction(398.0, 400.0), 1);
    assert_eq!(edge_direction(200.0, 400.0), 0);
    assert_eq!(edge_direction(-1.0, 400.0), 0);
    assert_eq!(edge_scroll(0.0, 100.0, -1, 1.0), 0.0);
    assert_eq!(edge_scroll(100.0, 100.0, 1, 1.0), 100.0);
    assert_eq!(edge_scroll(24.0, 100.0, -1, 2.0), 8.0);
}
