use super::edit::{apply, Drop, EditMsg, EditState};
use super::group::info;
use crate::settings::{normalize_bar_layout, BarEntry, BarLayout};

fn entry(id: &str, at: Option<f64>, joined: bool) -> BarEntry {
    BarEntry { id: id.into(), r#type: "widget".into(), at, joined, ..BarEntry::default() }
}

/// Two screens: `clock`, `[cpu ram] gpu` and the pill; then `battery`.
fn layout() -> BarLayout {
    let page = BarEntry { id: "sp".into(), r#type: "spacer".into(), page: true, ..BarEntry::default() };
    normalize_bar_layout(BarLayout {
        version: 5,
        main_screen: 0,
        entries: vec![
            entry("clock", Some(0.1), false),
            entry("cpu", Some(0.5), false),
            entry("ram", None, true),
            entry("gpu", None, false),
            entry("echo", Some(1.0), false),
            page,
            entry("battery", Some(0.5), false),
        ],
        ..BarLayout::default()
    })
}

/// One change of every kind that touches the layout.
fn edits() -> Vec<EditMsg> {
    let id = |s: &str| s.to_string();
    vec![
        EditMsg::Drop(id("clock"), Some(Drop::After(id("echo")))),
        EditMsg::Drop(id("gpu"), Some(Drop::Join(id("clock")))),
        EditMsg::DropGroup(id("cpu"), Some(Drop::Screen(1))),
        EditMsg::Add { id: id("network"), variant: id(""), screen: 0 },
        EditMsg::Add { id: id("cpu"), variant: id("bars"), screen: 0 },
        EditMsg::Remove(id("gpu")),
        EditMsg::ToggleJoin(id("ram")),
        EditMsg::Shift(id("gpu"), -1),
        EditMsg::ToScreen(id("clock"), 1),
        EditMsg::AddScreen,
        EditMsg::RemoveScreen(1),
        EditMsg::SingleScreen,
        EditMsg::SetMain(1),
        EditMsg::MoveScreen(0, 1),
        EditMsg::Align("start"),
        EditMsg::Dock("left"),
        EditMsg::Mode("autohide"),
        EditMsg::Length(0.5),
        EditMsg::GroupAt(id("ram"), 1.0),
        EditMsg::Distribute(id("clock")),
        EditMsg::Offset(id("gpu"), 32),
    ]
}

#[test]
fn every_edit_is_undone_exactly() {
    for msg in edits() {
        let (mut l, mut s) = (layout(), EditState::default());
        assert!(apply(&mut l, &mut s, &msg), "{msg:?} changes nothing");
        assert!(apply(&mut l, &mut s, &EditMsg::Undo), "{msg:?}");
        assert_eq!(l, layout(), "{msg:?}");
        assert!(s.history.is_empty());
    }
}

#[test]
fn several_edits_are_undone_one_by_one() {
    let (mut l, mut s) = (layout(), EditState::default());
    let mut seen = Vec::new();
    for msg in edits() {
        let before = l.clone();
        if apply(&mut l, &mut s, &msg) {
            seen.push(before);
        }
    }
    assert!(seen.len() > 10);
    while let Some(before) = seen.pop() {
        assert!(apply(&mut l, &mut s, &EditMsg::Undo));
        assert_eq!(l, before);
    }
    assert!(!apply(&mut l, &mut s, &EditMsg::Undo));
}

#[test]
fn only_changes_are_kept() {
    let (mut l, mut s) = (layout(), EditState::default());
    for msg in [EditMsg::Select("cpu".into()), EditMsg::Help, EditMsg::Remove("echo".into())] {
        apply(&mut l, &mut s, &msg);
    }
    assert!(s.history.is_empty());
}

#[test]
fn a_layout_changed_from_outside_ends_the_history() {
    let (mut l, mut s) = (layout(), EditState::default());
    assert!(apply(&mut l, &mut s, &EditMsg::Dock("top")));
    assert!(apply(&mut l, &mut s, &EditMsg::Align("start")));
    l.dock = "right".into();
    let outside = l.clone();
    assert!(!apply(&mut l, &mut s, &EditMsg::Undo));
    assert_eq!(l, outside);
    assert!(s.history.is_empty());
}

#[test]
fn the_history_is_bounded() {
    let (mut l, mut s) = (layout(), EditState::default());
    for i in 0..130 {
        apply(&mut l, &mut s, &EditMsg::Dock(if i % 2 == 0 { "top" } else { "left" }));
    }
    assert_eq!(s.history.len(), 100);
}

#[test]
fn the_menu_knows_the_group_and_closes_on_an_action() {
    let l = layout();
    let ram = info(&l, "ram").unwrap();
    assert_eq!((ram.at, ram.offset, ram.groups, ram.joined, ram.can_join), (0.5, None, 3, true, true));
    let gpu = info(&l, "gpu").unwrap();
    assert_eq!((gpu.offset, gpu.joined), (Some(0), false));
    assert_eq!(info(&l, "battery").unwrap().groups, 1);
    assert!(info(&l, "nothing").is_none());

    let (mut l, mut s) = (layout(), EditState::default());
    apply(&mut l, &mut s, &EditMsg::OpenMenu("gpu".into(), 0.4));
    assert_eq!(s.menu, Some(("gpu".into(), 0.4)));
    assert!(s.history.is_empty());
    apply(&mut l, &mut s, &EditMsg::Offset("gpu".into(), 12));
    assert_eq!(s.menu, None);
    assert_eq!(info(&l, "gpu").unwrap().offset, Some(12));
    apply(&mut l, &mut s, &EditMsg::Distribute("gpu".into()));
    let at: Vec<f64> = l.entries.iter().take_while(|e| !e.page).filter_map(|e| e.at).collect();
    assert_eq!(at, [0.0, 0.5, 1.0]);
}
