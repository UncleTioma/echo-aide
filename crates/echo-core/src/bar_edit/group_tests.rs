use super::drag::{plan, Held, Label, Plan, Track};
use super::edit::{apply, Drop, EditMsg, EditState, Slot};
use super::group::members;
use super::place::{place, screens, Content};
use crate::settings::{normalize_bar_layout, BarEntry, BarLayout};

fn entry(id: &str, at: Option<f64>, joined: bool) -> BarEntry {
    BarEntry { id: id.into(), r#type: "widget".into(), at, joined, ..BarEntry::default() }
}

fn page() -> BarEntry {
    BarEntry { id: "sp".into(), r#type: "spacer".into(), page: true, ..BarEntry::default() }
}

/// `clock` on the left, `[cpu ram] gpu` in the middle (gpu 5 further), the pill on the right.
fn layout() -> BarLayout {
    let mut gpu = entry("gpu", None, false);
    gpu.offset = 5;
    normalize_bar_layout(BarLayout {
        version: 5,
        entries: vec![
            entry("clock", Some(0.0), false),
            entry("cpu", Some(0.5), false),
            entry("ram", None, true),
            gpu,
            entry("echo", Some(1.0), false),
        ],
        ..BarLayout::default()
    })
}

fn shape(l: &BarLayout) -> Vec<(&str, Option<f64>, bool, i32)> {
    l.entries.iter().map(|e| (e.id.as_str(), e.at, e.joined, e.offset)).collect()
}

fn drop_group(l: &mut BarLayout, id: &str, to: Drop) -> bool {
    apply(l, &mut EditState::default(), &EditMsg::DropGroup(id.into(), Some(to)))
}

#[test]
fn a_group_runs_from_its_anchor_to_the_next_one() {
    let l = layout();
    assert_eq!(members(&l, "ram"), ["cpu", "ram", "gpu"]);
    assert_eq!(members(&l, "clock"), ["clock"]);
    assert!(members(&l, "nothing").is_empty());
    let mut l = layout();
    l.entries.insert(3, page());
    assert_eq!(members(&l, "ram"), ["cpu", "ram"]);
    assert_eq!(members(&l, "gpu"), ["gpu"]);
}

#[test]
fn moving_keeps_capsules_and_gaps_and_persists() {
    let mut l = layout();
    assert!(drop_group(&mut l, "gpu", Drop::Group { screen: 0, at: 0.25 }));
    assert_eq!(
        shape(&l),
        [
            ("clock", Some(0.0), false, 0),
            ("cpu", Some(0.25), false, 0),
            ("ram", None, true, 0),
            ("gpu", None, false, 5),
            ("echo", Some(1.0), false, 0),
        ]
    );
    let saved = serde_json::to_string(&l).unwrap();
    assert_eq!(normalize_bar_layout(serde_json::from_str(&saved).unwrap()), l);
    // Past another group the order of the saved entries follows.
    assert!(drop_group(&mut l, "cpu", Drop::Group { screen: 0, at: 0.0 }));
    assert_eq!(members(&l, "cpu"), ["cpu", "ram", "gpu"]);
    assert_eq!(members(&l, "echo"), ["echo"]);
}

#[test]
fn a_group_merges_into_a_neighbour() {
    let mut l = layout();
    assert!(drop_group(&mut l, "cpu", Drop::After("clock".into())));
    assert_eq!(members(&l, "clock"), ["clock", "cpu", "ram", "gpu"]);
    assert!(l.entries[2].joined && !l.entries[1].joined);
    let mut l = layout();
    assert!(drop_group(&mut l, "cpu", Drop::Before("clock".into())));
    assert_eq!(members(&l, "clock"), ["cpu", "ram", "gpu", "clock"]);
    assert_eq!(l.entries[0].at, Some(0.0));
}

#[test]
fn targets_that_cannot_take_a_group_change_nothing() {
    let mut l = layout();
    for to in [Drop::After("ram".into()), Drop::Join("clock".into()), Drop::Before("nothing".into())] {
        assert!(!drop_group(&mut l, "cpu", to));
    }
    assert_eq!(l, layout());
    let mut state = EditState::default();
    apply(&mut l, &mut state, &EditMsg::GrabGroup(3.0, 90.0));
    apply(&mut l, &mut state, &EditMsg::Drag("cpu".into(), 100.0));
    assert!(state.group);
    assert!(!apply(&mut l, &mut state, &EditMsg::CancelDrag));
    assert_eq!((state.drag, l), (None, layout()));
}

#[test]
fn a_single_widget_dragged_out_leaves_the_group() {
    let mut l = layout();
    let to = Drop::Group { screen: 0, at: 0.25 };
    assert!(apply(&mut l, &mut EditState::default(), &EditMsg::Drop("cpu".into(), Some(to))));
    assert_eq!(members(&l, "cpu"), ["cpu"]);
    assert_eq!(members(&l, "ram"), ["ram", "gpu"]);
}

#[test]
fn a_group_goes_to_another_screen_whole_and_spills_like_widgets() {
    let mut l = layout();
    apply(&mut l, &mut EditState::default(), &EditMsg::AddScreen);
    assert!(drop_group(&mut l, "cpu", Drop::Screen(1)));
    let second = screens(&l.entries)[1].clone();
    let ids: Vec<_> = l.entries[second].iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["cpu", "ram", "gpu"]);
    // Back onto a first screen too narrow for it: what does not fit goes on to the second.
    assert!(drop_group(&mut l, "cpu", Drop::Group { screen: 0, at: 0.5 }));
    let content =
        Content { battery: true, editing: true, ..Content::default() };
    let p = place(&l, content, 170.0);
    let of = |id: &str| p.items.iter().find(|i| l.entries[i.unit.entry].id == id).unwrap().page;
    assert_eq!(of("clock"), 0);
    assert_eq!(of("gpu"), 1);
    assert_eq!(members(&l, "cpu"), ["cpu", "ram", "gpu"]);
}

/// Slots of `layout()` on a 600 room starting at 10.
fn slots() -> Vec<Slot> {
    let slot = |id: &str, start: f32, end: f32| Slot { id: id.into(), start, end, groupable: id != "echo" };
    vec![
        slot("clock", 10.0, 50.0),
        slot("cpu", 250.0, 290.0),
        slot("ram", 290.0, 330.0),
        slot("gpu", 343.0, 383.0),
        slot("echo", 462.0, 610.0),
    ]
}

/// The middle group held by its middle.
fn drag(pos: f32) -> Plan {
    let held = Held { id: "cpu", pos, grab: 66.5, width: 133.0, group: true };
    plan(&layout(), &slots(), held, Track { lead: 10.0, room: 600.0, screen: 0 })
}

#[test]
fn a_held_group_lands_snaps_and_merges() {
    // Over its own place it moves freely; capsules under the pointer are not joined.
    let p = drag(290.0);
    assert_eq!(p.label, Label::NewGroup(None));
    assert_eq!(p.ghost.map(|g| g.1), Some(133.0));
    assert!(p.ring.is_none());
    // Near the centre it sticks.
    let p = drag(312.0);
    assert_eq!(p.drop, Drop::Group { screen: 0, at: 0.5 });
    assert_eq!(p.label, Label::NewGroup(Some(3)));
    assert_eq!(p.snap_line, Some(310.0));
    // The bar's ends hold it inside.
    assert_eq!(drag(-200.0).drop, Drop::Group { screen: 0, at: 0.0 });
    // Beside another group, or over it, the two become one.
    let p = drag(58.0);
    assert_eq!((p.drop, p.label), (Drop::After("clock".into()), Label::IntoGroup));
    assert_eq!(drag(20.0).drop, Drop::Before("clock".into()));
    assert_eq!(drag(455.0).drop, Drop::Before("echo".into()));
}
