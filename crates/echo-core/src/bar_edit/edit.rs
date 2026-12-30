//! Edit mode: its state, the operations on a layout and where a dragged widget lands.

use std::cell::Cell;

use crate::settings::{groupable, normalize_bar_layout, variants, BarEntry, BarLayout, MAX_PAGE_BREAKS};

use super::group;
use super::place::screens;
use super::release::Release;

pub const SNAP_POINTS: [f32; 7] = [0.0, 0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.75, 1.0];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EditState {
    pub family: usize,
    /// Gallery scroll, DIPs; the view fills `scroll_max` and follows `jump` to `family`.
    pub scroll: Cell<f32>,
    pub scroll_max: Cell<f32>,
    pub jump: Cell<bool>,
    pub query: String,
    pub help: bool,
    /// The screen the bar shows.
    pub page: usize,
    /// Length of the bar along its edge, for the fill of each screen.
    pub bar_length: f32,
    pub selected: Option<String>,
    /// The widget under the pointer and the pointer along the bar, DIPs.
    pub drag: Option<(String, f32)>,
    /// What letting go would do now.
    pub aim: Release,
    /// Where the dragged widget was picked up, and its width.
    pub grab: (f32, f32),
    /// The drag carries the whole group of the widget.
    pub group: bool,
    /// Variant held from a gallery tile; absent for bar drags.
    pub gallery: Option<String>,
    /// A length handle is held.
    pub resizing: bool,
    /// Changes of this editing session, newest last; gone with the session.
    pub history: Vec<Step>,
    /// The options menu: its widget and where along the bar it was asked for, 0..=1.
    pub menu: Option<(String, f32)>,
    /// The menu was asked for on the grip: it means the whole group.
    pub menu_group: bool,
}

/// One change of the layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    before: BarLayout,
    after: BarLayout,
}

const MAX_HISTORY: usize = 100;

/// Where a dragged widget goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Drop {
    Before(String),
    After(String),
    /// Into one card with this widget, after it.
    Join(String),
    JoinBefore(String),
    /// A group of its own at this fraction of the screen.
    Group {
        screen: usize,
        at: f32,
    },
    Screen(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditMsg {
    /// Enter or leave edit mode.
    Toggle,
    Family(usize),
    Select(String),
    Drag(String, f32),
    /// A drag starts: the pointer inside the widget, and the widget's width.
    Grab(f32, f32),
    GalleryGrab(String, f32, f32),
    /// Tile metadata wraps its unchanged click action.
    Tile(String, String, Box<EditMsg>),
    /// Inserts or moves and changes variant as one history step.
    GalleryDrop(String, String, Option<Drop>),
    /// The same for a whole group, with the group's width.
    GrabGroup(f32, f32),
    /// The grip of a group was pressed; names what it shows.
    SelectGroup(Vec<String>),
    /// The group of this widget is dropped.
    DropGroup(String, Option<Drop>),
    /// A length handle is held or let go.
    Resize(bool),
    Drop(String, Option<Drop>),
    /// The drag ends without moving anything (released off the bar, or Esc).
    CancelDrag,
    /// Adds the widget, or changes the variant of one already on the bar.
    Add {
        id: String,
        variant: String,
        screen: usize,
    },
    Remove(String),
    /// The whole group of this widget, but never the Echo pill.
    RemoveGroup(String),
    /// What a release would do changed.
    Aim(Release),
    ToggleJoin(String),
    Shift(String, i8),
    ToScreen(String, usize),
    AddScreen,
    RemoveScreen(usize),
    /// All screens into one row, groups spread evenly.
    SingleScreen,
    SetMain(usize),
    MoveScreen(usize, i8),
    Align(&'static str),
    /// Wheel notches over the gallery.
    Scroll(f32),
    Help,
    /// The search field was clicked: the panel needs the keyboard.
    FocusSearch,
    /// A character typed into the search; backspace deletes, Esc clears.
    Type(char),
    Dock(&'static str),
    /// "reserve" or "autohide".
    Mode(&'static str),
    Length(f64),
    /// A length handle was pressed; the drag decides the length.
    Handle(bool),
    /// Takes back the last change of this session.
    Undo,
    OpenMenu(String, f32),
    /// The same from a group's grip, naming its first widget.
    OpenGroupMenu(String, f32),
    CloseMenu,
    /// Moves the group of this widget to a fraction of its screen.
    GroupAt(String, f64),
    /// Spreads the groups of this widget's screen evenly.
    Distribute(String),
    /// Extra space before this widget's card inside its group, DIPs.
    Offset(String, i32),
    /// "Hide when nothing is playing" of the music widget.
    HideIdleMusic(bool),
    /// Leaves edit mode for the music player chooser; the app does it.
    ChoosePlayer,
}

fn index(entries: &[BarEntry], id: &str) -> Option<usize> {
    entries.iter().position(|e| e.id == id)
}

/// Removes an entry and lets its neighbour take over the group position.
fn take(entries: &mut Vec<BarEntry>, i: usize) -> BarEntry {
    let e = entries.remove(i);
    if let Some(next) = entries.get_mut(i).filter(|n| !n.page && n.at.is_none()) {
        if e.at.is_some() {
            next.at = e.at;
        }
        if !e.joined {
            next.joined = false;
        }
    }
    e
}

fn loose(mut e: BarEntry) -> BarEntry {
    e.at = None;
    e.offset = 0;
    e.joined = false;
    e
}

fn to_screen(entries: &mut Vec<BarEntry>, e: BarEntry, screen: usize) {
    let ranges = screens(entries);
    let range = ranges[screen.min(ranges.len() - 1)].clone();
    let mut e = loose(e);
    if range.is_empty() {
        e.at = Some(0.5);
    }
    entries.insert(range.end, e);
}

fn drop_at(entries: &mut Vec<BarEntry>, id: &str, target: &Drop) -> bool {
    let other = match target {
        Drop::Before(o) | Drop::After(o) | Drop::Join(o) | Drop::JoinBefore(o) => Some(o.as_str()),
        _ => None,
    };
    if other == Some(id) || other.is_some_and(|o| index(entries, o).is_none()) {
        return false;
    }
    let Some(from) = index(entries, id) else { return false };
    let e = take(entries, from);
    match target {
        Drop::Screen(screen) => to_screen(entries, e, *screen),
        Drop::Group { screen, at } => {
            let ranges = screens(entries);
            let end = ranges[(*screen).min(ranges.len() - 1)].end;
            let mut e = loose(e);
            e.at = Some(f64::from(at.clamp(0.0, 1.0)));
            entries.insert(end, e);
        }
        Drop::Before(o) => {
            let i = index(entries, o).unwrap_or(0);
            let mut e = loose(e);
            e.at = entries[i].at.take();
            entries[i].joined = false;
            entries.insert(i, e);
        }
        Drop::After(o) => {
            let i = index(entries, o).unwrap_or(0);
            // Never into the middle of a joined card.
            let mut at = i + 1;
            while entries.get(at).is_some_and(|n| n.joined) {
                at += 1;
            }
            entries.insert(at, loose(e));
        }
        Drop::JoinBefore(o) => {
            let i = index(entries, o).unwrap_or(0);
            let mut e = loose(e);
            e.at = entries[i].at.take();
            e.joined = entries[i].joined;
            entries[i].joined = true;
            entries.insert(i, e);
        }
        Drop::Join(o) => {
            let i = index(entries, o).unwrap_or(0);
            let mut e = loose(e);
            e.joined = true;
            entries.insert(i + 1, e);
        }
    }
    true
}

fn swap_screens(entries: &mut Vec<BarEntry>, a: usize, b: usize) {
    let ranges = screens(entries);
    let breaks: Vec<BarEntry> = entries.iter().filter(|e| e.page).cloned().collect();
    let mut parts: Vec<Vec<BarEntry>> = ranges.into_iter().map(|r| entries[r].to_vec()).collect();
    parts.swap(a, b);
    let mut breaks = breaks.into_iter();
    entries.clear();
    for (i, part) in parts.into_iter().enumerate() {
        if i > 0 {
            entries.extend(breaks.next());
        }
        entries.extend(part);
    }
}

/// Applies an operation. Returns whether the layout changed and must be saved.
pub fn apply(layout: &mut BarLayout, state: &mut EditState, msg: &EditMsg) -> bool {
    if let EditMsg::Tile(_, _, click) = msg {
        return apply(layout, state, click);
    }
    match msg {
        EditMsg::OpenMenu(id, along) | EditMsg::OpenGroupMenu(id, along) => {
            state.menu_group = matches!(msg, EditMsg::OpenGroupMenu(..));
            state.menu = Some((id.clone(), along.clamp(0.0, 1.0)));
            state.selected = Some(id.clone());
            return false;
        }
        EditMsg::CloseMenu => {
            state.menu = None;
            return false;
        }
        EditMsg::Undo => {
            state.menu = None;
            return undo(layout, state);
        }
        // A menu belongs to the layout it was opened on.
        EditMsg::GalleryGrab(..)
        | EditMsg::GalleryDrop(..)
        | EditMsg::Grab(..)
        | EditMsg::GrabGroup(..)
        | EditMsg::Remove(_)
        | EditMsg::RemoveGroup(_) => state.menu = None,
        EditMsg::Add { .. } | EditMsg::HideIdleMusic(_) => state.menu = None,
        EditMsg::GroupAt(..) | EditMsg::Distribute(_) | EditMsg::Offset(..) | EditMsg::ToggleJoin(_) => {
            state.menu = None
        }
        _ => {}
    }
    // The drag is over.
    if matches!(
        msg,
        EditMsg::CancelDrag
            | EditMsg::GalleryDrop(..)
            | EditMsg::Drop(..)
            | EditMsg::DropGroup(..)
            | EditMsg::Remove(_)
            | EditMsg::RemoveGroup(_)
    ) {
        state.drag = None;
        state.gallery = None;
        state.aim = Release::OnBar;
    }
    let before = layout.clone();
    let main = layout.main_screen.max(0) as usize;
    let e = &mut layout.entries;
    match msg {
        // The wheel is animated by the app.
        EditMsg::ChoosePlayer | EditMsg::Toggle | EditMsg::Handle(_) | EditMsg::FocusSearch | EditMsg::Scroll(_) => {}
        // Handled above.
        EditMsg::Undo | EditMsg::OpenMenu(..) | EditMsg::OpenGroupMenu(..) | EditMsg::CloseMenu => {}
        EditMsg::GroupAt(id, at) => group::set_position(e, id, *at),
        EditMsg::Distribute(id) => group::distribute(e, id),
        EditMsg::Offset(id, px) => group::set_offset(e, id, *px),
        EditMsg::Tile(..) => unreachable!(),
        EditMsg::GalleryGrab(variant, at, width) => {
            state.gallery = Some(variant.clone());
            state.grab = (*at, *width);
            state.group = false;
        }
        EditMsg::GalleryDrop(id, variant, target) => {
            if let Some(target) = target {
                let valid = match target {
                    Drop::Before(o) | Drop::After(o) | Drop::Join(o) | Drop::JoinBefore(o) => index(e, o).is_some(),
                    _ => true,
                };
                if valid {
                    let variant =
                        if variants(id).contains(&variant.as_str()) { variant.clone() } else { String::new() };
                    match index(e, id) {
                        Some(i) => e[i].variant = variant,
                        None => {
                            e.push(BarEntry { id: id.clone(), r#type: "widget".into(), variant, ..BarEntry::default() })
                        }
                    }
                    drop_at(e, id, target);
                    state.selected = Some(id.clone());
                }
            }
        }
        EditMsg::Grab(at, width) | EditMsg::GrabGroup(at, width) => {
            state.gallery = None;
            state.grab = (*at, *width);
            state.group = matches!(msg, EditMsg::GrabGroup(..));
        }
        EditMsg::SelectGroup(ids) => state.selected = ids.first().cloned(),
        EditMsg::DropGroup(id, target) => {
            state.selected = Some(id.clone());
            if let Some(t) = target {
                group::drop_group(e, id, t);
            }
        }
        EditMsg::Resize(on) => state.resizing = *on,
        EditMsg::Family(f) => {
            state.family = *f;
            state.jump.set(true);
        }
        EditMsg::Help => {
            state.help = !state.help;
            state.scroll.set(0.0);
        }
        EditMsg::Type(c) => {
            match *c {
                '\u{8}' => {
                    state.query.pop();
                }
                '\u{1b}' => state.query.clear(),
                c if !c.is_control() && state.query.chars().count() < 40 => state.query.push(c),
                _ => {}
            }
            state.scroll.set(0.0);
        }
        EditMsg::Align(align) => layout.align = (*align).into(),
        EditMsg::SetMain(screen) => layout.main_screen = (*screen).min(screens(e).len() - 1) as i32,
        EditMsg::MoveScreen(screen, by) => {
            let other = screen.checked_add_signed(isize::from(*by));
            if let Some(other) = other.filter(|&o| o < screens(e).len() && *screen < screens(e).len()) {
                swap_screens(e, *screen, other);
                if main == *screen {
                    layout.main_screen = other as i32;
                } else if main == other {
                    layout.main_screen = *screen as i32;
                }
            }
        }
        EditMsg::SingleScreen => {
            if e.iter().any(|e| e.page) {
                e.retain(|e| !e.page);
                let heads: Vec<usize> = (0..e.len()).filter(|&i| e[i].at.is_some()).collect();
                for (n, &i) in heads.iter().enumerate() {
                    e[i].at = Some(if heads.len() < 2 { 0.5 } else { n as f64 / (heads.len() - 1) as f64 });
                }
                layout.main_screen = 0;
            }
        }
        EditMsg::Select(id) => state.selected = Some(id.clone()),
        EditMsg::Drag(id, pos) => state.drag = Some((id.clone(), *pos)),
        EditMsg::CancelDrag => {}
        EditMsg::Aim(aim) => state.aim = *aim,
        EditMsg::Drop(id, target) => {
            state.selected = Some(id.clone());
            if let Some(t) = target {
                drop_at(e, id, t);
            }
        }
        EditMsg::Add { id, variant, screen } => {
            state.selected = Some(id.clone());
            let variant = if variants(id).contains(&variant.as_str()) { variant.clone() } else { String::new() };
            match index(e, id) {
                Some(i) => e[i].variant = variant,
                None => {
                    let new = BarEntry { id: id.clone(), r#type: "widget".into(), variant, ..BarEntry::default() };
                    to_screen(e, new, *screen);
                }
            }
        }
        // The pill is how Echo is reached: it cannot be removed.
        EditMsg::Remove(id) => {
            if let Some(i) = index(e, id).filter(|_| id != "echo") {
                take(e, i);
                state.selected = None;
            }
        }
        EditMsg::RemoveGroup(id) => {
            if group::remove(e, id) {
                state.selected = None;
            }
        }
        EditMsg::ToggleJoin(id) => {
            if let Some(i) = index(e, id).filter(|&i| i > 0 && !e[i - 1].page) {
                if e[i].joined {
                    e[i].joined = false;
                } else if groupable(&e[i]) && groupable(&e[i - 1]) {
                    e[i].joined = true;
                    e[i].at = None;
                    e[i].offset = 0;
                }
            }
        }
        EditMsg::Shift(id, by) => {
            if let Some(i) = index(e, id) {
                let other = if *by < 0 { i.checked_sub(1) } else { (i + 1 < e.len()).then_some(i + 1) };
                if let Some(o) = other.filter(|&o| !e[o].page) {
                    let other = e[o].id.clone();
                    let target = if *by < 0 { Drop::Before(other) } else { Drop::After(other) };
                    drop_at(e, id, &target);
                }
            }
        }
        EditMsg::ToScreen(id, screen) => {
            if id.is_empty() {
                state.page = *screen;
            }
            drop_at(e, id, &Drop::Screen(*screen));
        }
        EditMsg::AddScreen => {
            if e.iter().filter(|e| e.page).count() < MAX_PAGE_BREAKS {
                e.push(BarEntry { r#type: "spacer".into(), page: true, ..BarEntry::default() });
            }
        }
        // Its widgets move to the previous screen (the next one for the first): only the break goes.
        EditMsg::RemoveScreen(screen) => {
            let breaks: Vec<usize> = e.iter().enumerate().filter(|(_, e)| e.page).map(|(i, _)| i).collect();
            let cut = screen.saturating_sub(1).min(breaks.len().saturating_sub(1));
            if let Some(&i) = breaks.get(cut) {
                e.remove(i);
                if let Some(next) = e.get_mut(i) {
                    next.joined = false;
                }
                if main > 0 && main >= *screen {
                    layout.main_screen = main as i32 - 1;
                }
            }
        }
        EditMsg::HideIdleMusic(hide) => crate::music_player::set_hides_idle(layout, *hide),
        EditMsg::Dock(dock) => layout.dock = (*dock).into(),
        EditMsg::Mode(mode) => layout.mode = (*mode).into(),
        EditMsg::Length(length) => layout.length = ((length * 100.0).round() / 100.0).clamp(0.3, 1.0),
    }
    if *layout == before {
        return false;
    }
    *layout = normalize_bar_layout(std::mem::take(layout));
    if *layout == before {
        return false;
    }
    if state.history.len() == MAX_HISTORY {
        state.history.remove(0);
    }
    state.history.push(Step { before, after: layout.clone() });
    true
}

/// Restores the layout as it was before the last change. A layout changed by something else
/// since (a pin, the settings) ends the history: undo must not take that back too.
fn undo(layout: &mut BarLayout, state: &mut EditState) -> bool {
    let Some(step) = state.history.pop() else { return false };
    if *layout != step.after {
        state.history.clear();
        return false;
    }
    *layout = step.before;
    state.drag = None;
    state.gallery = None;
    state.aim = Release::OnBar;
    true
}

/// A widget's extent along the bar.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub id: String,
    pub start: f32,
    pub end: f32,
    pub groupable: bool,
}

/// How far outside the bar a release still counts as on it, DIPs.
const RELEASE_SLACK: f32 = 8.0;

/// Whether a release at `(x, y)`, relative to a `w` by `h` bar, is away from it.
pub fn released_away(x: f32, y: f32, w: f32, h: f32) -> bool {
    x < -RELEASE_SLACK || y < -RELEASE_SLACK || x > w + RELEASE_SLACK || y > h + RELEASE_SLACK
}

/// The length a handle may stop at: 30..100 %, sticking to the half, three quarters and full.
pub fn snap_length(value: f64) -> f64 {
    let value = value.clamp(0.3, 1.0);
    [0.5, 0.75, 1.0].into_iter().find(|p| (p - value).abs() <= 0.025).unwrap_or(value)
}

/// New length fraction after a handle moved `delta` outwards (DIPs) on a bar `bar` long.
pub fn length_from_drag(length: f64, bar: f32, delta: f32, centered: bool) -> f64 {
    if bar <= 0.0 {
        return length;
    }
    let grown = f64::from(delta) * if centered { 2.0 } else { 1.0 };
    snap_length(length * (1.0 + grown / f64::from(bar)))
}
