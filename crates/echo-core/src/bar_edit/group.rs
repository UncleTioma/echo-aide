//! A whole group (an anchored run of widgets) picked up and moved as one, keeping its
//! capsules and gaps.

use std::ops::Range;

use crate::settings::{groupable, BarEntry, BarLayout};

use super::edit::Drop;
use super::place::screens;

/// Entries of the group holding entry `i`: from its anchor to the next anchor or screen end.
fn range(entries: &[BarEntry], i: usize) -> Range<usize> {
    let start = (0..=i).rev().find(|&h| h == 0 || entries[h].at.is_some() || entries[h - 1].page).unwrap_or(0);
    let end = (start + 1..entries.len()).find(|&j| entries[j].page || entries[j].at.is_some()).unwrap_or(entries.len());
    start..end
}

/// Ids of everything that moves with `id`, shown or not.
pub fn members(layout: &BarLayout, id: &str) -> Vec<String> {
    let entries = &layout.entries;
    let Some(i) = entries.iter().position(|e| e.id == id && !e.page) else { return Vec::new() };
    entries[range(entries, i)].iter().map(|e| e.id.clone()).collect()
}

fn find(entries: &[BarEntry], id: &str) -> Option<usize> {
    entries.iter().position(|e| e.id == id && !e.page)
}

/// Where the card of entry `i` starts inside its group.
fn run_head(entries: &[BarEntry], i: usize, start: usize) -> usize {
    (start..=i).rev().find(|&h| h == start || !entries[h].joined).unwrap_or(start)
}

/// Heads of the groups on the screen of entry `i`, in order.
fn heads(entries: &[BarEntry], i: usize) -> Vec<usize> {
    let screen = screens(entries).into_iter().find(|r| r.contains(&i)).unwrap_or(0..0);
    let start = screen.start;
    screen.filter(|&h| h == start || entries[h].at.is_some()).collect()
}

/// What the options menu of a widget offers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    /// The group's place along its screen, 0..=1.
    pub at: f64,
    /// Space before the widget's card; `None` for the first card of a group, which has none.
    pub offset: Option<i32>,
    /// Groups on the widget's screen.
    pub groups: usize,
    /// The widget is in one card with its left neighbour, or could be.
    pub joined: bool,
    pub can_join: bool,
}

pub fn info(layout: &BarLayout, id: &str) -> Option<Info> {
    let entries = &layout.entries;
    let i = find(entries, id)?;
    let start = range(entries, i).start;
    let head = run_head(entries, i, start);
    let neighbour = i.checked_sub(1).map(|p| &entries[p]).filter(|p| !p.page);
    Some(Info {
        at: entries[start].at.unwrap_or(0.5),
        offset: (head != start).then(|| entries[head].offset),
        groups: heads(entries, i).len(),
        joined: entries[i].joined,
        can_join: neighbour.is_some_and(|p| groupable(p) && groupable(&entries[i])),
    })
}

pub(super) fn set_position(entries: &mut [BarEntry], id: &str, at: f64) {
    let Some(i) = find(entries, id) else { return };
    let head = &mut entries[range(entries, i).start];
    head.at = Some(at.clamp(0.0, 1.0));
    head.offset = 0;
    head.joined = false;
}

pub(super) fn distribute(entries: &mut [BarEntry], id: &str) {
    let Some(i) = find(entries, id) else { return };
    let heads = heads(entries, i);
    for (n, &h) in heads.iter().enumerate() {
        entries[h].at = Some(if heads.len() < 2 { 0.5 } else { n as f64 / (heads.len() - 1) as f64 });
        entries[h].offset = 0;
        entries[h].joined = false;
    }
}

pub(super) fn set_offset(entries: &mut [BarEntry], id: &str, px: i32) {
    let Some(i) = find(entries, id) else { return };
    let start = range(entries, i).start;
    let head = run_head(entries, i, start);
    if head != start {
        entries[head].offset = px.max(0);
    }
}

/// Takes the group of `id` off the bar. The Echo pill stays, and takes over the group's place.
pub(super) fn remove(entries: &mut Vec<BarEntry>, id: &str) -> bool {
    let Some(i) = find(entries, id) else { return false };
    let span = range(entries, i);
    let start = span.start;
    let (at, count) = (entries[start].at, span.len());
    let mut kept: Vec<BarEntry> = entries.drain(span).filter(|e| e.id == "echo").collect();
    if let Some(pill) = kept.first_mut() {
        pill.at = at;
        pill.joined = false;
        pill.offset = 0;
    }
    let removed = kept.len() < count;
    entries.splice(start..start, kept);
    removed
}

/// Moves the group of `id`. Returns false, leaving `entries` alone, for a target that cannot take it.
pub(super) fn drop_group(entries: &mut Vec<BarEntry>, id: &str, target: &Drop) -> bool {
    let Some(from) = entries.iter().position(|e| e.id == id && !e.page) else { return false };
    let span = range(entries, from);
    let other = match target {
        Drop::Before(o) | Drop::After(o) => Some(o),
        // A group does not go into a capsule.
        Drop::Join(_) | Drop::JoinBefore(_) => return false,
        Drop::Group { .. } | Drop::Screen(_) => None,
    };
    if let Some(o) = other {
        if !entries.iter().enumerate().any(|(i, e)| &e.id == o && !span.contains(&i)) {
            return false;
        }
    }
    let mut moved: Vec<BarEntry> = entries.drain(span).collect();
    let head = &mut moved[0];
    head.joined = false;
    head.offset = 0;
    let found = other.and_then(|o| entries.iter().position(|e| &e.id == o));
    let at = match (target, found) {
        (Drop::Before(_), Some(i)) => {
            head.at = entries[i].at.take();
            entries[i].joined = false;
            i
        }
        (Drop::After(_), Some(i)) => {
            head.at = None;
            // Never into the middle of a joined card.
            (i + 1..entries.len()).find(|&j| !entries[j].joined).unwrap_or(entries.len())
        }
        (Drop::Group { screen, at }, _) => {
            head.at = Some(f64::from(at.clamp(0.0, 1.0)));
            screen_range(entries, *screen).end
        }
        (Drop::Screen(screen), _) => {
            let range = screen_range(entries, *screen);
            head.at = range.is_empty().then_some(0.5);
            range.end
        }
        _ => return false,
    };
    entries.splice(at..at, moved);
    true
}

fn screen_range(entries: &[BarEntry], screen: usize) -> Range<usize> {
    let ranges = screens(entries);
    ranges[screen.min(ranges.len() - 1)].clone()
}
