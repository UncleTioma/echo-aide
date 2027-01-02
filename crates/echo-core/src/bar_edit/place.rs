//! Where the units of a saved layout sit on the bar. A screen (between `page` spacers) holds
//! groups; a group starts at an entry with `at`, a fraction of the free length. `joined`
//! entries share one card. One screen scrolls when full; with more, the rest spills forward.

use crate::bar_actions::{item_width, shortcuts, ActionItem, ActionKind};
use crate::music_player::Room;
use crate::settings::{BarEntry, BarLayout};

pub const GAP: f32 = 8.0;
/// Gap between the buttons of one app list.
pub const APP_GAP: f32 = 3.0;
/// Gap between the last pinned button and the first running one; the divider sits in its middle.
pub const DIVIDER_GAP: f32 = 2.0 * APP_GAP + 9.0;
const ICON: f32 = 36.0;
/// The Echo pill: full width, and the narrowest it gets on a crowded bar.
const PILL: f32 = 236.0;
const PILL_MIN: f32 = 148.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppSlot {
    Insert(usize),
    Move { from: usize, to: usize },
}

/// What the bar has to show besides the layout.
#[derive(Clone, Copy, Debug, Default)]
pub struct Content {
    pub apps: usize,
    /// How many of the first `apps` are pinned.
    pub pinned_apps: usize,
    pub battery: bool,
    /// Width of the crypto ticker's text (`bar_faces::ticker_width`); 0 without a price.
    pub ticker: f32,
    /// Vertical or short bar: icons only.
    pub compact: bool,
    /// Edit mode keeps empty widgets visible so they can be moved.
    pub editing: bool,
    /// What the music widget shows now.
    pub music: Room,
    pub app_slot: Option<AppSlot>,
}

/// One drawable piece: a widget, or one button of the app list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unit {
    /// Index into `BarLayout::entries`.
    pub entry: usize,
    pub part: Part,
    pub width: f32,
    /// A divider separates it from the pinned button before it.
    pub divided: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Whole,
    Shortcut(usize),
    App(usize),
    DropSlot,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub unit: Unit,
    pub page: usize,
    pub x: f32,
}

/// A background shared by neighbouring units (one widget, an app list or a joined group).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub page: usize,
    pub x: f32,
    pub width: f32,
    pub units: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    pub items: Vec<Placed>,
    pub cards: Vec<Card>,
    pub pages: usize,
    /// Scroll range; only with a single screen.
    pub max_scroll: f32,
    /// How far the last screen runs past its end: nothing can spill further, so it scrolls. The same
    /// as `max_scroll` with a single screen.
    pub last_scroll: f32,
}

/// Entry index ranges of the screens, page breaks excluded.
pub fn screens(entries: &[BarEntry]) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, e) in entries.iter().enumerate() {
        if e.page {
            out.push(start..i);
            start = i + 1;
        }
    }
    out.push(start..entries.len());
    out
}

pub fn widget_width(entry: &BarEntry, c: Content) -> f32 {
    let action = |kind| item_width(&ActionItem { kind, variant: entry.variant.clone() }, c.compact);
    let size = |full: f32| if c.compact { ICON } else { full };
    let missing = |w: f32| if c.editing { ICON } else { w };
    match entry.id.as_str() {
        "music" => match c.music {
            Room::Card => action(ActionKind::Music),
            Room::Button => ICON,
            Room::Hidden => 0.0,
        },
        "timer" => action(ActionKind::Timer),
        "recorder" => action(ActionKind::Recorder),
        "aliases" => action(ActionKind::Aliases),
        "echo" => size(PILL),
        "start" => size(44.0),
        "clock" => size(match entry.variant.as_str() {
            "analog" => ICON,
            "date" => 104.0,
            _ => 76.0,
        }),
        "volume" => size(match entry.variant.as_str() {
            "icon" => ICON,
            "slider" => 100.0,
            _ => 72.0,
        }),
        "battery" if !c.battery => missing(0.0),
        "battery" => size(if entry.variant == "details" { 148.0 } else { ICON }),
        "weather" => size(match entry.variant.as_str() {
            "details" => 172.0,
            "day" | "week" => crate::bar_faces::width("weather", &entry.variant).unwrap_or(48.0),
            "chip" => 48.0,
            _ => 100.0,
        }),
        "news" => size(224.0),
        "recycle_bin" => size(if entry.variant == "icon" { ICON } else { 272.0 }),
        "windows_theme" => size(if entry.variant == "icon" { ICON } else { 66.0 }),
        "quick_toggles" if c.compact => 4.0 * ICON,
        "quick_toggles" => {
            if entry.variant == "compact" {
                148.0
            } else {
                196.0
            }
        }
        "wifi" | "bluetooth" => size(if entry.variant == "compact" { 36.0 } else { 58.0 }),
        "quick_panel" | "quick_settings" => size(80.0),
        "layout" => 48.0,
        // Off with its provider (echo-app, quota_sources.rs); an old layout may still name it.
        "quota_gemini" => 0.0,
        // Two numbers under a small icon.
        "speedtest" if c.compact => 48.0,
        "crypto" if c.ticker > 0.0 => size(c.ticker),
        id => crate::bar_faces::width(id, &entry.variant).map_or(ICON, size),
    }
}

fn units(layout: &BarLayout, range: std::ops::Range<usize>, c: Content) -> Vec<Unit> {
    let mut out = Vec::new();
    for i in range {
        let e = &layout.entries[i];
        if e.r#type != "widget" {
            continue;
        }
        let unit = |part, width| Unit { entry: i, part, width, divided: false };
        if e.id == "pinned" {
            let before = out.len();
            let shortcut_count = shortcuts(layout).len();
            out.extend((0..shortcut_count).map(|s| unit(Part::Shortcut(s), ICON)));
            let pinned_count = c.pinned_apps.min(c.apps);
            let mut pinned_parts: Vec<Part> = (0..pinned_count).map(Part::App).collect();
            match c.app_slot {
                Some(AppSlot::Insert(at)) => {
                    pinned_parts.insert(at.min(pinned_parts.len()), Part::DropSlot);
                }
                Some(AppSlot::Move { from, to })
                    if from < pinned_parts.len() && to < pinned_parts.len() && from != to =>
                {
                    let item = pinned_parts.remove(from);
                    pinned_parts.insert(to, item);
                }
                _ => {}
            }
            let pinned = shortcut_count + pinned_parts.len();
            out.extend(pinned_parts.into_iter().map(|part| unit(part, ICON)));
            out.extend(
                (pinned_count..c.apps)
                    .map(|a| Unit { divided: a == pinned_count && pinned > 0, ..unit(Part::App(a), ICON) }),
            );
            if out.len() == before && c.editing {
                out.push(unit(Part::Whole, ICON));
            }
        } else {
            let w = widget_width(e, c);
            if w > 0.0 {
                out.push(unit(Part::Whole, w));
            }
        }
    }
    out
}

/// Space before `b` when it follows `a` in the same group.
fn lead(layout: &BarLayout, a: Unit, b: Unit) -> f32 {
    let e = &layout.entries[b.entry];
    if a.entry == b.entry {
        if b.divided {
            DIVIDER_GAP
        } else {
            APP_GAP
        }
    } else if e.joined {
        0.0
    } else {
        GAP + e.offset as f32
    }
}

struct Group {
    at: f32,
    units: Vec<Unit>,
}

impl Group {
    fn width(&self, layout: &BarLayout) -> f32 {
        let gaps: f32 = self.units.windows(2).map(|p| lead(layout, p[0], p[1])).sum();
        self.units.iter().map(|u| u.width).sum::<f32>() + gaps
    }
}

fn groups(layout: &BarLayout, units: Vec<Unit>, range: std::ops::Range<usize>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for u in units {
        // The nearest `at` at or before this entry names the group, even if its own widget hid.
        let head = (range.start..=u.entry).rev().find(|&i| layout.entries[i].at.is_some());
        let at = head.and_then(|i| layout.entries[i].at).unwrap_or(0.5) as f32;
        let new_head = head == Some(u.entry) && out.last().is_none_or(|g| g.units.last().map(|l| l.entry) != head);
        match out.last_mut() {
            Some(g) if !new_head && g.at == at => g.units.push(u),
            _ => out.push(Group { at, units: vec![u] }),
        }
    }
    out
}

/// Left edges of blocks: each at its fraction of the free length, never overlapping.
/// `None` when they do not fit.
pub fn layout_groups(widths: &[f32], ats: &[f32], length: f32, gap: f32) -> Option<Vec<f32>> {
    let total: f32 = widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32;
    if total > length + 1.0 {
        return None;
    }
    let mut lefts: Vec<f32> = widths.iter().zip(ats).map(|(w, at)| at.clamp(0.0, 1.0) * (length - w)).collect();
    for i in 0..lefts.len() {
        let min = if i == 0 { 0.0 } else { lefts[i - 1] + widths[i - 1] + gap };
        lefts[i] = lefts[i].max(min);
    }
    let mut limit = length;
    for i in (0..lefts.len()).rev() {
        lefts[i] = lefts[i].min(limit - widths[i]);
        limit = lefts[i] - gap;
    }
    Some(lefts)
}

pub fn place(layout: &BarLayout, c: Content, length: f32) -> Placement {
    let ranges = screens(&layout.entries);
    let count = ranges.len();
    let mut out = Placement { pages: count, ..Placement::default() };
    let mut carry: Vec<Unit> = Vec::new();
    for (page, range) in ranges.into_iter().enumerate() {
        let mut list = groups(layout, units(layout, range.clone(), c), range);
        if !carry.is_empty() {
            list.insert(0, Group { at: 0.0, units: std::mem::take(&mut carry) });
        }
        // Everything past the page moves on, except on the last page and with one screen.
        if page + 1 < count {
            let mut used = 0.0;
            let mut full = false;
            for g in &mut list {
                let mut keep = 0;
                for i in 0..g.units.len() {
                    let step = if i == 0 {
                        g.units[0].width + if used > 0.0 { GAP } else { 0.0 }
                    } else {
                        g.units[i].width + lead(layout, g.units[i - 1], g.units[i])
                    };
                    // A unit wider than the page stays alone rather than moving forever.
                    full |= used > 0.0 && used + step > length + 1.0;
                    if full {
                        break;
                    }
                    used += step;
                    keep += 1;
                }
                carry.extend(g.units.split_off(keep));
            }
            list.retain(|g| !g.units.is_empty());
        }
        // A crowded screen narrows the pill before anything scrolls.
        let total: f32 = list.iter().map(|g| g.width(layout)).sum::<f32>() + GAP * list.len().saturating_sub(1) as f32;
        let mut over = (total - length).max(0.0);
        for u in list.iter_mut().flat_map(|g| &mut g.units) {
            if layout.entries[u.entry].id == "echo" && u.part == Part::Whole && u.width > PILL_MIN {
                let cut = over.min(u.width - PILL_MIN);
                u.width -= cut;
                over -= cut;
            }
        }
        let widths: Vec<f32> = list.iter().map(|g| g.width(layout)).collect();
        let ats: Vec<f32> = list.iter().map(|g| g.at).collect();
        let lefts = layout_groups(&widths, &ats, length, GAP).unwrap_or_else(|| {
            let mut x = 0.0;
            let lefts = widths
                .iter()
                .map(|w| {
                    let left = x;
                    x += w + GAP;
                    left
                })
                .collect();
            if page + 1 == count {
                out.last_scroll = (x - GAP - length).max(0.0);
                out.max_scroll = if count == 1 { out.last_scroll } else { 0.0 };
            }
            lefts
        });
        for (g, left) in list.iter().zip(lefts) {
            let mut x = left;
            for (i, &u) in g.units.iter().enumerate() {
                let previous = (i > 0).then(|| g.units[i - 1]);
                if let Some(p) = previous {
                    x += lead(layout, p, u);
                }
                let shared = previous.is_some_and(|p| p.entry == u.entry || layout.entries[u.entry].joined);
                match out.cards.last_mut().filter(|_| shared) {
                    Some(card) => {
                        card.width = x + u.width - card.x;
                        card.units += 1;
                    }
                    None => out.cards.push(Card { page, x, width: u.width, units: 1 }),
                }
                out.items.push(Placed { unit: u, page, x });
                x += u.width;
            }
        }
    }
    out
}

/// How full each screen is, percent of the bar's room.
pub fn fills(layout: &BarLayout, c: Content, room: f32) -> Vec<u32> {
    let p = place(layout, c, room);
    (0..p.pages)
        .map(|page| {
            let widths: Vec<f32> = p.cards.iter().filter(|c| c.page == page).map(|c| c.width).collect();
            let used = widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32;
            if room > 0.0 {
                (used / room * 100.0).round() as u32
            } else {
                0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{BarEntry, BarLayout};

    #[test]
    fn notifications_widget_sits_next_to_pill_as_its_own_island() {
        let echo = BarEntry { id: "echo".into(), r#type: "widget".into(), at: Some(0.5), ..Default::default() };
        let without =
            place(&BarLayout { entries: vec![echo.clone()], ..Default::default() }, Content::default(), 1000.0);
        assert_eq!(without.items.len(), 1);
        assert_eq!(without.cards.len(), 1);

        let with_widget = place(
            &BarLayout {
                entries: vec![
                    echo,
                    BarEntry { id: "notifications".into(), r#type: "widget".into(), ..Default::default() },
                ],
                ..Default::default()
            },
            Content::default(),
            1000.0,
        );
        assert_eq!(with_widget.items.len(), 2);
        assert_eq!(with_widget.items[0].unit.part, Part::Whole);
        assert_eq!(with_widget.items[1].unit.part, Part::Whole);
        assert_eq!(with_widget.items[1].unit.width, ICON);
        assert_eq!(with_widget.cards.len(), 2);
        assert!(
            (with_widget.items[1].x - (with_widget.items[0].x + with_widget.items[0].unit.width + GAP)).abs() < 0.01
        );
    }

    #[test]
    fn crowded_bar_narrows_pill_but_not_notifications_widget() {
        let layout = BarLayout {
            entries: vec![
                BarEntry { id: "music".into(), r#type: "widget".into(), variant: "full".into(), ..Default::default() },
                BarEntry { id: "echo".into(), r#type: "widget".into(), ..Default::default() },
                BarEntry { id: "notifications".into(), r#type: "widget".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        let placed = place(&layout, Content { music: Room::Card, ..Default::default() }, 420.0);
        let echo = placed.items.iter().find(|p| p.unit.entry == 1).expect("echo");
        let notifications = placed.items.iter().find(|p| p.unit.entry == 2).expect("notifications");
        assert!(echo.unit.width < PILL && echo.unit.width >= PILL_MIN);
        assert_eq!(notifications.unit.part, Part::Whole);
        assert_eq!(notifications.unit.width, ICON);
    }

    #[test]
    fn app_slot_opens_free_space_and_reorders_within_pinned() {
        let layout = BarLayout {
            entries: vec![
                BarEntry { id: "pinned".into(), r#type: "widget".into(), at: Some(0.0), ..Default::default() },
                BarEntry { id: "echo".into(), r#type: "widget".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        let base = Content { apps: 3, pinned_apps: 2, ..Default::default() };
        let at_rest = place(&layout, base, 1000.0);
        let with_insert = place(&layout, Content { app_slot: Some(AppSlot::Insert(1)), ..base }, 1000.0);
        let parts: Vec<_> = with_insert.items.iter().map(|i| (i.unit.part, i.unit.divided)).collect();
        assert_eq!(
            parts,
            [
                (Part::App(0), false),
                (Part::DropSlot, false),
                (Part::App(1), false),
                (Part::App(2), true),
                (Part::Whole, false),
            ]
        );
        assert!((with_insert.items[4].x - (at_rest.items[3].x + ICON + APP_GAP)).abs() < 0.01);

        let moved = place(&layout, Content { app_slot: Some(AppSlot::Move { from: 0, to: 1 }), ..base }, 1000.0);
        let moved_parts: Vec<_> = moved.items.iter().map(|i| i.unit.part).collect();
        assert_eq!(moved_parts, [Part::App(1), Part::App(0), Part::App(2), Part::Whole]);
        assert!((moved.items[3].x - at_rest.items[3].x).abs() < 0.01);

        let empty_running = place(
            &layout,
            Content { apps: 1, pinned_apps: 0, app_slot: Some(AppSlot::Insert(0)), ..Default::default() },
            1000.0,
        );
        assert_eq!(
            empty_running.items.iter().take(2).map(|i| (i.unit.part, i.unit.divided)).collect::<Vec<_>>(),
            [(Part::DropSlot, false), (Part::App(0), true)]
        );
    }
}
