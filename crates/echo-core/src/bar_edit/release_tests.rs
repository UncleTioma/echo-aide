use super::edit::{apply, EditMsg, EditState};
use super::release::{release, removable, Release};
use crate::settings::{normalize_bar_layout, BarEntry, BarLayout};

fn entry(id: &str, at: Option<f64>, joined: bool) -> BarEntry {
    BarEntry { id: id.into(), r#type: "widget".into(), at, joined, ..BarEntry::default() }
}

/// `clock`, `[cpu ram] gpu`, `weather echo music`.
fn layout() -> BarLayout {
    let mut gpu = entry("gpu", None, false);
    gpu.offset = 32;
    let mut cpu = entry("cpu", Some(0.5), false);
    cpu.variant = "bars".into();
    normalize_bar_layout(BarLayout {
        version: 5,
        entries: vec![
            entry("clock", Some(0.1), false),
            cpu,
            entry("ram", None, true),
            gpu,
            entry("weather", Some(1.0), false),
            entry("echo", None, false),
            entry("music", None, false),
        ],
        ..BarLayout::default()
    })
}

fn ids(l: &BarLayout) -> Vec<&str> {
    l.entries.iter().map(|e| e.id.as_str()).collect()
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// Bars of the four docks: along the top and bottom they are wide, on the sides tall.
const BARS: [(f32, f32); 2] = [(1600.0, 64.0), (64.0, 900.0)];

#[test]
fn a_drop_on_the_bar_or_just_beside_it_lands_there() {
    for (w, h) in BARS {
        for (x, y) in [(w / 2.0, h / 2.0), (-8.0, h / 2.0), (w + 8.0, h / 2.0), (w / 2.0, -8.0), (w / 2.0, h + 8.0)] {
            assert_eq!(release(x, y, w, h, None, true), Release::OnBar, "{x} {y} on {w}x{h}");
            assert_eq!(release(x, y, w, h, None, false), Release::OnBar);
        }
    }
}

#[test]
fn away_from_the_bar_on_any_side_removes_but_never_the_pill() {
    for (w, h) in BARS {
        for (x, y) in [(-9.0, h / 2.0), (w + 9.0, h / 2.0), (w / 2.0, -9.0), (w / 2.0, h + 9.0), (-4000.0, 3000.0)] {
            assert_eq!(release(x, y, w, h, None, true), Release::Remove, "{x} {y} on {w}x{h}");
            assert_eq!(release(x, y, w, h, None, false), Release::Cancel);
        }
    }
}

#[test]
fn a_screen_card_moves_there_even_the_pill() {
    for removable in [true, false] {
        assert_eq!(release(100.0, -500.0, 1600.0, 64.0, Some(2), removable), Release::Screen(2));
    }
}

#[test]
fn only_the_pill_alone_is_not_removable() {
    assert!(!removable(&names(&["echo"])));
    assert!(removable(&names(&["clock"])));
    assert!(removable(&names(&["weather", "echo"])));
}

/// The change takes `gone` off, keeps the rest in order and is one step of undo.
fn check(msg: EditMsg, gone: &[&str]) -> BarLayout {
    let (mut l, mut s) = (layout(), EditState::default());
    s.drag = Some(("x".into(), 0.0));
    s.aim = Release::Remove;
    assert!(apply(&mut l, &mut s, &msg), "{msg:?}");
    let left: Vec<String> = ids(&layout()).into_iter().filter(|i| !gone.contains(i)).map(str::to_string).collect();
    assert_eq!(ids(&l), left, "{msg:?}");
    assert_eq!((s.history.len(), s.aim, s.menu.is_some()), (1, Release::OnBar, false));
    assert!(s.drag.is_none());
    let after = l.clone();
    assert!(apply(&mut l, &mut s, &EditMsg::Undo));
    assert_eq!(l, layout(), "{msg:?}");
    after
}

#[test]
fn a_widget_goes_alone_and_undo_restores_it_exactly() {
    for id in ["clock", "cpu", "ram", "gpu", "weather", "music"] {
        check(EditMsg::Remove(id.into()), &[id]);
    }
}

#[test]
fn a_group_goes_whole_by_any_member() {
    for id in ["cpu", "ram", "gpu"] {
        check(EditMsg::RemoveGroup(id.into()), &["cpu", "ram", "gpu"]);
    }
    check(EditMsg::RemoveGroup("clock".into()), &["clock"]);
}

#[test]
fn a_group_with_the_pill_loses_the_others_and_the_pill_keeps_their_place() {
    for id in ["weather", "echo", "music"] {
        let after = check(EditMsg::RemoveGroup(id.into()), &["weather", "music"]);
        let pill = after.entries.iter().find(|e| e.id == "echo").unwrap();
        assert_eq!((pill.at, pill.joined, pill.offset), (Some(1.0), false, 0));
    }
}

#[test]
fn the_pill_alone_stays() {
    let (mut l, mut s) = (layout(), EditState::default());
    assert!(!apply(&mut l, &mut s, &EditMsg::Remove("echo".into())));
    assert_eq!(l, layout());
}

#[test]
fn cancelling_removes_nothing_and_clears_the_aim() {
    let (mut l, mut s) = (layout(), EditState::default());
    apply(&mut l, &mut s, &EditMsg::Drag("clock".into(), 5.0));
    apply(&mut l, &mut s, &EditMsg::Aim(Release::Remove));
    assert_eq!(s.aim, Release::Remove);
    assert!(!apply(&mut l, &mut s, &EditMsg::CancelDrag));
    assert_eq!((l, s.drag, s.aim), (layout(), None, Release::OnBar));
    assert!(s.history.is_empty());
}

#[test]
fn the_grip_menu_means_the_group_and_the_widget_menu_the_widget() {
    let (mut l, mut s) = (layout(), EditState::default());
    apply(&mut l, &mut s, &EditMsg::OpenGroupMenu("cpu".into(), 0.5));
    assert_eq!((s.menu.clone(), s.menu_group), (Some(("cpu".into(), 0.5)), true));
    apply(&mut l, &mut s, &EditMsg::OpenMenu("cpu".into(), 0.5));
    assert!(!s.menu_group);
}

#[test]
fn gallery_releases_away_cancel_and_screen_cards_still_accept_them() {
    for (w, h) in BARS {
        assert_eq!(release(w / 2.0, h / 2.0, w, h, None, false), Release::OnBar);
        assert_eq!(release(-100.0, -200.0, w, h, None, false), Release::Cancel);
        assert_eq!(release(-100.0, -200.0, w, h, Some(1), false), Release::Screen(1));
    }
}
