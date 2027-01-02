//! Free placement while dragging, as the old bar did it: into a capsule, onto a widget,
//! into a neighbouring group or as a new group anywhere along the free length.

use crate::settings::{groupable, BarEntry, BarLayout};

use super::edit::{Drop, Slot, SNAP_POINTS};
use super::group;
use super::place::{layout_groups, GAP};

/// A new group sticks to the edges, the quarters, thirds and the centre within this, DIPs.
const SNAP: f32 = 8.0;
/// This close to a group the widget goes into it instead of standing alone.
const NEAR: f32 = 12.0;

/// The pointer and the widget it holds; all lengths in bar DIPs.
#[derive(Clone, Copy, Debug)]
pub struct Held<'a> {
    pub id: &'a str,
    pub pos: f32,
    /// Where inside the widget it was picked up.
    pub grab: f32,
    pub width: f32,
    /// The whole group of `id` is held; `width` is then the group's.
    pub group: bool,
}

/// The stretch of the bar widgets are placed in.
#[derive(Clone, Copy, Debug)]
pub struct Track {
    pub lead: f32,
    pub room: f32,
    pub screen: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    /// With the index of the snap point it sits on.
    NewGroup(Option<usize>),
    IntoGroup,
    Join,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub drop: Drop,
    pub label: Label,
    /// Where the widget would sit: start and width along the bar.
    pub ghost: Option<(f32, f32)>,
    pub snap_line: Option<f32>,
    /// The widget or capsule to be joined.
    pub ring: Option<(f32, f32)>,
    /// Insertion marker inside a capsule.
    pub line: Option<f32>,
}

struct Run {
    ids: Vec<(String, f32, f32)>,
    start: f32,
    end: f32,
    groupable: bool,
}

pub struct Group {
    head: usize,
    pub at: f32,
    pub start: f32,
    pub end: f32,
    runs: Vec<Run>,
}

impl Group {
    /// Widgets of the group that are on the shown screen, in order.
    pub fn members(&self) -> Vec<String> {
        self.runs.iter().flat_map(|r| &r.ids).map(|m| m.0.clone()).collect()
    }
}

/// The groups and capsules the slots of one screen make up.
pub fn groups(layout: &BarLayout, slots: &[Slot]) -> Vec<Group> {
    let entries = &layout.entries;
    let mut out: Vec<Group> = Vec::new();
    for s in slots {
        let Some(i) = entries.iter().position(|e| e.id == s.id) else { continue };
        let head = (0..=i).rev().find(|&h| entries[h].at.is_some()).unwrap_or(0);
        if out.last().is_none_or(|g| g.head != head) {
            let at = entries[head].at.unwrap_or(0.5) as f32;
            out.push(Group { head, at, start: s.start, end: s.end, runs: Vec::new() });
        }
        let Some(group) = out.last_mut() else { continue };
        group.end = s.end;
        let member = (s.id.clone(), s.start, s.end);
        match group.runs.last_mut().filter(|_| entries[i].joined) {
            Some(run) => {
                run.end = s.end;
                run.ids.push(member);
            }
            None => group.runs.push(Run { ids: vec![member], start: s.start, end: s.end, groupable: s.groupable }),
        }
    }
    out
}

/// Joining a capsule or the middle half of a single widget.
fn join(groups: &[Group], held: Held) -> Option<Plan> {
    let pos = held.pos;
    let run = groups.iter().flat_map(|g| &g.runs).find(|r| pos >= r.start && pos <= r.end)?;
    let others: Vec<_> = run.ids.iter().filter(|m| m.0 != held.id).collect();
    let (first, last) = (others.first()?, others.last()?);
    let quarter = (run.end - run.start) * 0.25;
    let capsule = run.ids.len() > 1;
    if !capsule && (!run.groupable || pos < run.start + quarter || pos > run.end - quarter) {
        return None;
    }
    let (member, before) = if capsule && pos < run.start + quarter {
        (first, true)
    } else if capsule && pos > run.end - quarter {
        (last, false)
    } else {
        let member = others.iter().find(|m| pos < m.2).unwrap_or(last);
        (member, pos < (member.1 + member.2) / 2.0)
    };
    let drop = if before { Drop::JoinBefore(member.0.clone()) } else { Drop::Join(member.0.clone()) };
    Some(Plan {
        drop,
        label: Label::Join,
        ghost: None,
        snap_line: None,
        ring: Some((run.start, run.end - run.start)),
        line: capsule.then_some(if before { member.1 } else { member.2 }),
    })
}

/// Width of a group without what is held, and of its capsules.
fn without(group: &Group, moving: &[String]) -> (f32, Vec<f32>) {
    let runs: Vec<f32> = group
        .runs
        .iter()
        .filter_map(|r| {
            let gone: f32 = r.ids.iter().filter(|m| moving.contains(&m.0)).map(|m| m.2 - m.1).sum();
            r.ids.iter().any(|m| !moving.contains(&m.0)).then_some(r.end - r.start - gone)
        })
        .collect();
    let width = runs.iter().sum::<f32>() + GAP * runs.len().saturating_sub(1) as f32;
    (width, runs)
}

/// Where the widget lands if released now, and what to show meanwhile.
pub fn plan(layout: &BarLayout, slots: &[Slot], held: Held, track: Track) -> Plan {
    let all = groups(layout, slots);
    let moving = if held.group { group::members(layout, held.id) } else { vec![held.id.to_owned()] };
    // A group never goes into a capsule, only beside widgets or on its own.
    let can_join = !held.group && layout.entries.iter().any(|e| e.id == held.id && groupable(e));
    if let Some(plan) = can_join.then(|| join(&all, held)).flatten() {
        return plan;
    }
    let stays = |m: &(String, f32, f32)| !moving.contains(&m.0);
    let rest: Vec<&Group> = all.iter().filter(|g| g.runs.iter().any(|r| r.ids.iter().any(stays))).collect();
    let widths: Vec<f32> = rest.iter().map(|g| without(g, &moving).0).collect();
    let distance = |g: &Group| (g.start - held.pos).max(held.pos - g.end).max(0.0);
    let near = (0..rest.len()).min_by(|&a, &b| distance(rest[a]).total_cmp(&distance(rest[b])));
    if let Some(n) = near.filter(|&n| distance(rest[n]) <= NEAR) {
        let group = rest[n];
        let runs: Vec<&Run> = group.runs.iter().filter(|r| r.ids.iter().any(stays)).collect();
        let index = runs.iter().filter(|r| held.pos >= (r.start + r.end) / 2.0).count();
        let other = |m: &&(String, f32, f32)| stays(m);
        let target = match runs.get(index) {
            Some(run) => run.ids.iter().find(other).map(|m| Drop::Before(m.0.clone())),
            None => runs.last().and_then(|r| r.ids.iter().rfind(other)).map(|m| Drop::After(m.0.clone())),
        };
        if let Some(drop) = target {
            let ats: Vec<f32> = rest.iter().map(|g| g.at).collect();
            let grown: Vec<f32> =
                widths.iter().enumerate().map(|(i, w)| if i == n { w + GAP + held.width } else { *w }).collect();
            let left = lefts(&grown, &ats, track.room)[n];
            let before: f32 = without(group, &moving).1.iter().take(index).map(|w| w + GAP).sum();
            let ghost = Some((track.lead + left + before, held.width));
            return Plan { drop, label: Label::IntoGroup, ghost, snap_line: None, ring: None, line: None };
        }
    }
    let free = track.room - held.width;
    let mut at = if free > 0.0 { ((held.pos - held.grab - track.lead) / free).clamp(0.0, 1.0) } else { 0.5 };
    let snapped = (0..SNAP_POINTS.len())
        .filter(|&i| free > 0.0 && (SNAP_POINTS[i] - at).abs() * free <= SNAP)
        .min_by(|&a, &b| (SNAP_POINTS[a] - at).abs().total_cmp(&(SNAP_POINTS[b] - at).abs()));
    if let Some(i) = snapped {
        at = SNAP_POINTS[i];
    }
    let mut sim: Vec<(f32, f32, bool)> = rest.iter().zip(&widths).map(|(g, w)| (g.at, *w, false)).collect();
    sim.push((at, held.width, true));
    sim.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (ats, sizes): (Vec<f32>, Vec<f32>) = sim.iter().map(|s| (s.0, s.1)).unzip();
    let me = sim.iter().position(|s| s.2).unwrap_or(0);
    Plan {
        drop: Drop::Group { screen: track.screen, at },
        label: Label::NewGroup(snapped),
        ghost: Some((track.lead + lefts(&sizes, &ats, track.room)[me], held.width)),
        snap_line: snapped.map(|_| track.lead + at * track.room),
        ring: None,
        line: None,
    }
}

/// `layout_groups`, packed from the start when the groups do not fit.
fn lefts(widths: &[f32], ats: &[f32], room: f32) -> Vec<f32> {
    layout_groups(widths, ats, room, GAP).unwrap_or_else(|| {
        let mut x = 0.0;
        widths
            .iter()
            .map(|w| {
                let left = x;
                x += w + GAP;
                left
            })
            .collect()
    })
}

/// Shared bar/hub edge drag zone, DIPs.
pub const EDGE_ZONE: f32 = 40.0;
pub fn edge_direction(pos: f32, length: f32) -> i8 {
    if pos < 0.0 || pos > length {
        0
    } else if pos < EDGE_ZONE {
        -1
    } else if pos > length - EDGE_ZONE {
        1
    } else {
        0
    }
}
/// The bar's eight DIPs per frame, clamped so an edge at rest needs no further wake.
pub fn edge_scroll(offset: f32, max: f32, direction: i8, frames: f32) -> f32 {
    (offset + f32::from(direction) * 8.0 * frames).clamp(0.0, max.max(0.0))
}

/// Gallery presses measure travel from their source, independently of bar orientation.
pub fn gallery_moved(start: (f32, f32), point: (f32, f32), slop: f32) -> bool {
    (point.0 - start.0).hypot(point.1 - start.1) > slop
}

/// Plan with the tile's variant, including a widget not yet present on the bar.
pub fn gallery_plan(layout: &BarLayout, slots: &[Slot], held: Held, track: Track, variant: &str) -> Plan {
    let mut layout = layout.clone();
    if let Some(entry) = layout.entries.iter_mut().find(|e| e.id == held.id) {
        entry.variant = variant.into();
    } else {
        layout.entries.push(BarEntry {
            id: held.id.into(),
            r#type: "widget".into(),
            variant: variant.into(),
            ..BarEntry::default()
        });
    }
    plan(&layout, slots, held, track)
}
