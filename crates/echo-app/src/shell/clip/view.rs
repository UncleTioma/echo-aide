//! What the clipboard window shows: one list of what was copied and what lies on the shelf, and a
//! card with the chosen entry.

use std::collections::{HashMap, HashSet};

use echo_core::{
    clip::{
        merged::{merge, search},
        Body, Entry, Filter, Kind, Place, Selection,
    },
    i18n::{tr, tr_args, tr_in, trn},
    textbox::TextBox,
};
use echo_platform::clip::{listen::now_ms, spots, Lists, Spot, Which};
use echo_ui::{
    ButtonKind, Color, Event, FieldResponse, ImageId, Insets, Key, MenuItem, MenuOutcome, MenuState, Point, Rect,
    Response, Role, Spec, TextAlign, TextOpts, TextStyle, Theme, Ui, WidgetId,
};

use super::text::TextView;
use crate::shell::lucide::{self, Icon};

pub const SIZE: Point = Point { x: 840.0, y: 580.0 };
/// A smaller screen than this cuts the window off.
const MIN: Point = Point { x: 440.0, y: 320.0 };
/// Below this the filters have a line of their own.
const ONE_LINE: f32 = 800.0;
const TWO_PANES: f32 = 640.0;
const PAD: f32 = 14.0;
const FOOTER: f32 = 40.0;
const ROW_H: f32 = 62.0;
pub const COLUMNS: usize = 4;
const GAP: f32 = 10.0;
const HINT_H: f32 = 46.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Filter(Filter),
    Row(u64),
    /// A button on a row, whether the row is chosen or not.
    On(u64, Act),
    /// Something for the chosen entries.
    Act(Act),
    AskClear,
    Clear,
    CancelClear,
    KeepOpen,
    Settings,
    TurnOn,
    DeleteStored,
    /// A web or mail address in the text on the card.
    OpenLink(String),
    CopyText(String),
    CopySelection,
    SelectText,
}

/// What can be done with the chosen entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Paste,
    PastePlain,
    Copy,
    Open,
    /// A picture, in the program for that.
    Edit,
    Reveal,
    /// Onto the shelf, or off it when it lies there.
    Shelve,
    Attach,
    Pin,
    Delete,
    /// Chooses the whole shelf, so that the next drag takes all of it.
    DragAll,
}

/// One entry as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: u64,
    pub place: Place,
    pub kind: Kind,
    pub title: String,
    /// Age, size or names, program.
    pub detail: String,
    pub folder: bool,
    pub pinned: bool,
}

impl Row {
    pub fn on_shelf(&self) -> bool {
        self.place.shelf.is_some()
    }

    fn spoken(&self, missing: bool) -> String {
        let mut out = vec![self.title.clone(), self.detail.clone()];
        out.extend(self.pinned.then(|| tr_in("entry", "Pinned").to_string()));
        out.extend(self.on_shelf().then(|| tr("On the shelf").to_string()));
        out.extend(missing.then(|| tr("Missing").to_string()));
        out.join(", ")
    }
}

pub struct State {
    /// Of the window, DIPs.
    pub size: Point,
    pub filter: Filter,
    pub query: TextBox,
    pub selection: Selection,
    pub offset: f32,
    pub rows: Vec<Row>,
    /// Whole number of entries, found or not.
    pub total: usize,
    pub shelf_count: usize,
    /// How many "Clear" would take, from the history or, with that filter, from the shelf.
    pub to_clear: usize,
    /// The history is on.
    pub on: bool,
    /// Entries left from before it was switched off.
    pub stored: usize,
    /// The entry the keys act on, and where it lies.
    pub current: Option<(Entry, Place)>,
    pub images: HashMap<ImageId, echo_gfx::Image>,
    pub missing: HashSet<Spot>,
    /// Sizes of the users' files.
    pub sizes: HashMap<Spot, u64>,
    pub status: Option<String>,
    /// Said once: the history is on by itself.
    pub hint: Option<String>,
    pub keep_open: bool,
    /// A drag from another program is over the window.
    pub drop_over: bool,
    /// The question before clearing is open.
    pub confirm: bool,
    pub menu: Option<(Point, MenuState)>,
    /// The menu is about the text on the card, and about this link in it.
    pub text_menu: Option<Option<String>>,
    /// The text on the card.
    pub text: TextView,
    /// Chosen in the menu; the window takes it after painting.
    pub picked: Option<Msg>,
    /// The arrows moved last: a screen reader follows the row instead of the field.
    pub arrowed: bool,
    /// The time in a picture; a live window asks the clock.
    pub clock: Option<i64>,
}

impl Default for State {
    fn default() -> Self {
        State {
            size: SIZE,
            filter: Filter::All,
            query: TextBox::new(),
            selection: Selection::default(),
            offset: 0.0,
            rows: Vec::new(),
            total: 0,
            shelf_count: 0,
            to_clear: 0,
            on: false,
            stored: 0,
            current: None,
            images: HashMap::new(),
            missing: HashSet::new(),
            sizes: HashMap::new(),
            status: None,
            hint: None,
            keep_open: false,
            drop_over: false,
            confirm: false,
            menu: None,
            text_menu: None,
            text: TextView::default(),
            picked: None,
            arrowed: false,
            clock: None,
        }
    }
}

/// Small picture of an entry.
pub fn thumb_id((which, id): Spot) -> ImageId {
    ImageId(((id as u32) << 2) | u32::from(which == Which::Shelf))
}

/// The one on the card and in the grid.
pub fn large_id(spot: Spot) -> ImageId {
    ImageId(thumb_id(spot).0 | 2)
}

/// The window's size on a screen with this much room, DIPs.
pub fn fit(room: Point) -> Point {
    Point::new(SIZE.x.min(room.x).max(MIN.x), SIZE.y.min(room.y).max(MIN.y))
}

pub fn time_text(at: i64, now: i64) -> String {
    let ((month, day, hour, minute), today) = echo_platform::clip::service::local_clock(at, now);
    if today {
        format!("{hour}:{minute:02}")
    } else {
        format!("{day}.{month:02} {hour}:{minute:02}")
    }
}

/// "now", "5 min", "3 h", then the date.
fn age(at: i64, now: i64) -> String {
    const MINUTE: i64 = 60_000;
    let n = |key: &str, n: i64| tr_args(key, &[("n", &n.to_string())]);
    match (now - at).max(0) {
        ms if ms < MINUTE => tr_in("age", "now").into(),
        ms if ms < 60 * MINUTE => n("{n} min", ms / MINUTE),
        ms if ms < 24 * 60 * MINUTE => n("{n} h", ms / (60 * MINUTE)),
        _ => time_text(at, now),
    }
}

fn size_text(bytes: u64) -> String {
    let (n, unit) = match bytes {
        0..1024 => (format!("{bytes}"), tr_in("size", "B")),
        1024..1_048_576 => (format!("{:.0}", bytes as f64 / 1024.0), tr("KB")),
        1_048_576..1_073_741_824 => (format!("{:.1}", bytes as f64 / 1_048_576.0), tr("MB")),
        _ => (format!("{:.1}", bytes as f64 / 1_073_741_824.0), tr("GB")),
    };
    format!("{n} {unit}")
}

fn joined(parts: &[&str]) -> String {
    parts.iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ")
}

/// One line about an entry whose content is shown beside it.
pub fn caption(e: &Entry, now: i64) -> String {
    let name = match &e.body {
        Body::Text { .. } => String::new(),
        Body::Image { width, height } => format!("{width} × {height}"),
        Body::Files(_) => e.title(),
    };
    joined(&[&name, &e.source, &time_text(e.at, now)])
}

pub fn row(e: &Entry, place: Place, now: i64) -> Row {
    let (title, fact) = match &e.body {
        Body::Text { .. } => (e.title(), String::new()),
        Body::Image { width, height } => (tr("Picture").into(), format!("{width} × {height}")),
        Body::Files(files) if files.len() > 1 => {
            (e.title(), files.iter().map(|f| f.name()).collect::<Vec<_>>().join(", "))
        }
        Body::Files(_) => (e.title(), String::new()),
    };
    let detail = joined(&[&age(e.at, now), &fact, &e.source]);
    let folder = matches!(&e.body, Body::Files(files) if files.iter().all(|f| f.dir));
    Row { key: e.key(), place, kind: e.kind(), title, detail, folder, pinned: e.pinned }
}

/// The rectangles of the window, for painting and for the keys.
pub struct Lay {
    pub list: Rect,
    pub card: Option<Rect>,
    grid: bool,
    line_h: f32,
}

impl State {
    /// Takes the lists anew: after a change, another filter or search.
    pub fn refresh(&mut self, lists: &Lists, now: i64) {
        self.on = lists.on;
        self.stored = lists.history.entries.len();
        self.shelf_count = lists.shelf.entries.len();
        let mut items = merge(lists.on.then_some(&lists.history), &lists.shelf);
        self.total = items.len();
        self.to_clear = if self.clears_shelf() {
            lists.shelf.entries.iter().filter(|e| !e.pinned).count()
        } else {
            items.iter().filter(|i| !i.pinned && i.place.shelf.is_none()).count()
        };
        search(&mut items, self.query.text(), self.filter);
        let place = self.selection.current.and_then(|c| self.rows.iter().position(|r| r.key == c)).unwrap_or(0);
        // Without a search the newest one is chosen, and pinned ones stand above it.
        let newest = items.iter().max_by_key(|i| i.at).filter(|_| self.query.text().is_empty());
        if let (None, Some(newest)) = (self.selection.current, newest) {
            self.selection.only(newest.entry.key());
        }
        let columns = if self.grid() { COLUMNS } else { 1 };
        let top = (self.offset / self.line_h()) as usize * columns;
        let top = self.rows.get(top).map(|r| (r.key, top)).filter(|_| self.offset > 0.0);
        let was = self.selection.current.filter(|_| self.sees(place));
        self.rows = items.iter().map(|i| row(&i.whole(), i.place, now)).collect();
        self.selection.retain(&self.shown(), place);
        let current = self.selection.current.and_then(|c| items.iter().find(|i| i.entry.key() == c));
        self.current = current.map(|i| (i.whole(), i.place));
        // What came in above does not move the rows in sight, nor the chosen one out of it.
        let find = |key| self.rows.iter().position(|r| r.key == key);
        let moved = top.and_then(|(key, from)| Some((find(key)? / columns) as f32 - (from / columns) as f32));
        let down = was.and_then(find).is_some_and(|at| at > place);
        self.offset = (self.offset + moved.unwrap_or(0.0) * self.line_h()).clamp(0.0, self.max_offset());
        if down {
            self.reveal();
        }
        let shown =
            self.current.as_ref().filter(|(e, _)| self.selection.len() == 1 && !matches!(e.kind(), Kind::Color(_)));
        self.text.show(shown.and_then(|(e, _)| match &e.body {
            Body::Text { text, more } => Some((e.key(), text.as_str(), *more)),
            _ => None,
        }));
    }

    /// Whether the whole row is in sight.
    fn sees(&self, row: usize) -> bool {
        let lay = self.lay();
        let y = (row / if lay.grid { COLUMNS } else { 1 }) as f32 * lay.line_h - self.offset;
        y >= 0.0 && y + lay.line_h <= lay.list.h
    }

    pub fn shown(&self) -> Vec<u64> {
        self.rows.iter().map(|r| r.key).collect()
    }

    /// The chosen rows, as they are shown.
    pub fn chosen(&self) -> Vec<&Row> {
        self.rows.iter().filter(|r| self.selection.has(r.key)).collect()
    }

    pub fn is_missing(&self, place: Place) -> bool {
        spots(place).any(|s| self.missing.contains(&s))
    }

    /// Pictures as tiles instead of rows.
    pub fn grid(&self) -> bool {
        self.filter == Filter::Pictures
    }

    /// The bin is about the shelf: that is all there is to see.
    pub fn clears_shelf(&self) -> bool {
        self.filter == Filter::Shelf || !self.on
    }

    /// Nothing to list while the history is off: the window explains instead.
    fn explains(&self) -> bool {
        !self.on && self.shelf_count == 0
    }

    /// There is a line above the list.
    fn banded(&self) -> bool {
        if self.on {
            self.hint.is_some()
        } else {
            !self.explains()
        }
    }

    pub fn lay(&self) -> Lay {
        let (w, h) = (self.size.x, self.size.y);
        let mut top = if w < ONE_LINE { 104.0 } else { 64.0 };
        if self.banded() {
            top += HINT_H;
        }
        let room = Rect::new(PAD, top, w - 2.0 * PAD, h - top - FOOTER - 8.0);
        let grid = self.grid();
        if grid || w < TWO_PANES {
            let tile = (room.w - GAP * COLUMNS as f32) / COLUMNS as f32;
            let line_h = if grid { (tile * 0.66).round() + 26.0 + GAP } else { ROW_H };
            return Lay { list: room, card: None, grid, line_h };
        }
        let list = Rect::new(room.x, room.y, (room.w * 0.48).round(), room.h);
        let x = list.right() + 8.0;
        Lay { list, card: Some(Rect::new(x, room.y, room.right() - x, room.h)), grid, line_h: ROW_H }
    }

    fn lines(&self) -> usize {
        self.rows.len().div_ceil(if self.grid() { COLUMNS } else { 1 })
    }

    pub fn max_offset(&self) -> f32 {
        let lay = self.lay();
        (self.lines() as f32 * lay.line_h - lay.list.h).max(0.0)
    }

    /// Height of a row or of a line of tiles.
    pub fn line_h(&self) -> f32 {
        self.lay().line_h
    }

    /// Rows in sight, with one line more on each side.
    pub fn in_sight(&self) -> std::ops::Range<usize> {
        let (lay, columns) = (self.lay(), if self.grid() { COLUMNS } else { 1 });
        let first = ((self.offset / lay.line_h) as usize).saturating_sub(1);
        let last = ((self.offset + lay.list.h) / lay.line_h) as usize + 2;
        (first * columns).min(self.rows.len())..(last * columns).min(self.rows.len())
    }

    /// Width a large picture is shown at.
    pub fn large_w(&self) -> f32 {
        let lay = self.lay();
        lay.card.map_or(lay.list.w / COLUMNS as f32 * 1.3, |c| c.w)
    }

    /// Scrolls the current row into sight.
    pub fn reveal(&mut self) {
        let Some(at) = self.selection.current.and_then(|c| self.rows.iter().position(|r| r.key == c)) else { return };
        let lay = self.lay();
        let top = (at / if self.grid() { COLUMNS } else { 1 }) as f32 * lay.line_h;
        self.offset = self.offset.min(top).max(top + lay.line_h - lay.list.h).max(0.0);
    }

    /// Where a key takes the current row; `None` when it is not a key of the list.
    pub fn step(&self, key: Key) -> Option<usize> {
        let count = self.rows.len();
        let at = self.selection.current.and_then(|c| self.rows.iter().position(|r| r.key == c));
        let page = ((self.lay().list.h / self.line_h()) as usize).max(1);
        if !self.grid() {
            return echo_ui::list_key(at, key, count, page).filter(|_| !matches!(key, Key::Home | Key::End));
        }
        let last = count.checked_sub(1)?;
        let Some(at) = at else {
            let ours = matches!(key, Key::Up | Key::Down | Key::Left | Key::Right | Key::PageUp | Key::PageDown);
            return ours.then_some(0);
        };
        let up = |lines: usize| at - (lines * COLUMNS).min(at / COLUMNS * COLUMNS);
        // A shorter last line still takes the step down.
        let down = |lines: usize| match at + lines * COLUMNS {
            to if to <= last => to,
            _ if at / COLUMNS < last / COLUMNS => last,
            _ => at,
        };
        Some(match key {
            Key::Left => at.saturating_sub(1),
            Key::Right => (at + 1).min(last),
            Key::Up => up(1),
            Key::Down => down(1),
            Key::PageUp => up(page),
            Key::PageDown => down(page),
            _ => return None,
        })
    }

    /// What can be done now, in the order of the menu.
    pub fn acts(&self) -> Vec<(Act, &'static str)> {
        let Some((e, place)) = &self.current else { return Vec::new() };
        let chosen = self.chosen();
        let shelved = if chosen.len() > 1 { chosen.iter().all(|r| r.on_shelf()) } else { place.shelf.is_some() };
        let mut out = acts(e, chosen.len() > 1, shelved, self.is_missing(*place));
        if self.filter == Filter::Shelf && self.rows.len() > 1 {
            out.push((Act::DragAll, tr("Drag everything out")));
        }
        out
    }

    fn menu_items(&self) -> Vec<MenuItem<Msg>> {
        let mut out = Vec::new();
        if let Some(link) = &self.text_menu {
            if let Some(link) = link {
                out.push(MenuItem::new(tr("Open link"), Msg::OpenLink(link.clone())));
                out.push(MenuItem::new(tr("Copy link"), Msg::CopyText(link.clone())));
                out.push(MenuItem::Separator);
            }
            let copy = MenuItem::new(tr("Copy"), Msg::CopySelection).shortcut("Ctrl+C");
            out.push(if self.text.reader.selection().is_empty() { copy.disabled() } else { copy });
            out.push(MenuItem::new(tr("Select all"), Msg::SelectText).shortcut("Ctrl+A"));
            return out;
        }
        for (act, label) in self.acts() {
            if matches!(act, Act::Copy | Act::Shelve | Act::DragAll) && !out.is_empty() {
                out.push(MenuItem::Separator);
            }
            let item = MenuItem::new(label, Msg::Act(act));
            out.push(match act {
                Act::Paste => item.shortcut("Enter"),
                Act::PastePlain => item.shortcut("Ctrl+Enter"),
                Act::Copy => item.shortcut("Ctrl+C"),
                Act::Pin => item.shortcut("Ctrl+P"),
                Act::Delete => item.shortcut("Shift+Del"),
                _ => item,
            });
        }
        out
    }
}

/// What makes sense for an entry; `many` are chosen, `shelved` ones lie on the shelf.
pub fn acts(e: &Entry, many: bool, shelved: bool, missing: bool) -> Vec<(Act, &'static str)> {
    let files = matches!(e.body, Body::Files(_));
    let several = matches!(&e.body, Body::Files(list) if list.len() > 1);
    let there = many || !missing;
    let mut out = Vec::new();
    if there {
        out.push((Act::Paste, tr("Paste")));
    }
    if !many && files {
        out.push((Act::PastePlain, tr("Paste the path")));
    } else if !many && e.rich {
        out.push((Act::PastePlain, tr("Paste as text")));
    }
    if there {
        out.push((Act::Copy, tr("Copy")));
    }
    if !many {
        if !missing && !several && (files || matches!(e.kind(), Kind::Link | Kind::Image)) {
            out.push((Act::Open, tr("Open")));
        }
        if e.kind() == Kind::Image {
            out.push((Act::Edit, tr("Edit")));
        }
        if files {
            out.push((Act::Reveal, tr("Show in folder")));
        }
    }
    if there {
        out.push((Act::Attach, tr("Attach to chat")));
    }
    out.push((Act::Shelve, if shelved { tr("Take off the shelf") } else { tr("Put on the shelf") }));
    if !many {
        out.push((Act::Pin, if e.pinned { tr("Unpin") } else { tr("Pin") }));
    }
    out.push((Act::Delete, tr("Delete")));
    out
}

fn plain(align: TextAlign) -> TextOpts {
    TextOpts { align, ellipsis: true }
}

/// Breaks text into lines that fit, words whole where they can be.
fn wrap<A: Clone>(ui: &mut Ui<'_, A>, text: &str, style: &TextStyle, width: f32, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest: String = line.chars().take(4000).map(|c| if c == '\t' { ' ' } else { c }).collect();
        loop {
            if out.len() >= max {
                if let Some(last) = out.last_mut() {
                    *last = format!("{last}…");
                }
                return out;
            }
            // The widest beginning that fits, found by halving.
            let marks: Vec<usize> = rest.char_indices().map(|(i, _)| i).chain([rest.len()]).collect();
            let (mut fits, mut over) = (0, marks.len().min(200));
            while fits + 1 < over {
                let mid = (fits + over) / 2;
                if ui.measure(&rest[..marks[mid]], style).x <= width {
                    fits = mid;
                } else {
                    over = mid;
                }
            }
            if marks[fits] >= rest.len() {
                out.push(rest);
                break;
            }
            let hard = marks[fits.max(1)];
            let cut = rest[..hard].rfind(' ').map_or(hard, |i| i + 1);
            let tail = rest.split_off(cut);
            out.push(rest.trim_end().to_string());
            rest = tail;
        }
    }
    out
}

/// A small button with a picture; its name is the tooltip too.
fn icon_button(ui: &mut Ui<'_, Msg>, rect: Rect, icon: Icon, name: &str, on: bool, quiet: bool, msg: Msg) -> Response {
    let t = ui.theme();
    let id = ui.make_id(&("icon", name, rect.y as i32));
    let mut spec = Spec::clickable(Role::Button, name, msg);
    spec.checked = on.then_some(true);
    spec.tooltip = Some(name.to_string());
    let r = ui.widget(id, rect, spec);
    if (r.hovered && r.enabled) || on {
        ui.fill(rect, t.radius_md, if on { t.accent_bg } else { t.hover });
    }
    let ink = if on {
        t.accent
    } else if quiet && !r.hovered {
        t.text_dim
    } else {
        t.text
    };
    let ink = ui.tint(ink);
    lucide::draw(ui, icon, rect, if rect.w > 32.0 { 17.0 } else { 15.0 }, ink);
    ring(ui, &r, t.radius_md);
    r
}

fn ring(ui: &mut Ui<'_, Msg>, r: &Response, radius: f32) {
    if r.focus_visible {
        let c = ui.theme().focus_ring;
        ui.stroke(r.rect, radius, 2.0, c);
    }
}

pub fn kind_icon(kind: Kind, folder: bool) -> Icon {
    match kind {
        Kind::Text | Kind::Color(_) => Icon::Type,
        Kind::Link => Icon::Link,
        Kind::Image => Icon::Image,
        Kind::Files if folder => Icon::Folder,
        Kind::Files => Icon::File,
    }
}

fn act_icon(act: Act) -> Icon {
    match act {
        Act::Paste | Act::PastePlain => Icon::Clipboard,
        Act::Copy => Icon::Copy,
        Act::Open => Icon::ExternalLink,
        Act::Edit => Icon::Pencil,
        Act::Reveal => Icon::FolderOpen,
        Act::Shelve => Icon::Shelf,
        Act::Attach => Icon::MessageSquare,
        Act::Pin => Icon::Pin,
        Act::Delete => Icon::Trash,
        Act::DragAll => Icon::Layers,
    }
}

/// A picture in the middle of `area`, never larger than it is: whole, or filling the area.
fn picture<A: Clone>(ui: &mut Ui<'_, A>, id: ImageId, size: (u32, u32), area: Rect, fill: bool) {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let (kx, ky) = (area.w / w, area.h / h);
    let k = if fill { kx.max(ky) } else { kx.min(ky) }.min(1.0);
    let (w, h) = (w * k, h * k);
    ui.image(id, Rect::new(area.x + (area.w - w) / 2.0, area.y + (area.h - h) / 2.0, w, h));
}

impl State {
    /// The first of these pictures that is there.
    fn image(&self, ids: impl Iterator<Item = ImageId>) -> Option<(ImageId, (u32, u32))> {
        ids.filter_map(|id| self.images.get(&id).map(|i| (id, i.size()))).next()
    }

    fn thumb(&self, place: Place) -> Option<(ImageId, (u32, u32))> {
        self.image(spots(place).map(thumb_id))
    }

    fn large(&self, place: Place) -> Option<(ImageId, (u32, u32))> {
        self.image(spots(place).map(large_id)).or_else(|| self.thumb(place))
    }
}

/// The row of buttons that a row or a tile has under the pointer.
fn row_buttons(ui: &mut Ui<'_, Msg>, row: &Row, missing: bool, right: f32, y: f32) {
    let pin = if row.pinned { tr("Unpin") } else { tr("Pin") };
    let buttons = [(Act::Copy, tr("Copy"), false), (Act::Pin, pin, row.pinned), (Act::Delete, tr("Delete"), false)];
    for (i, (act, name, on)) in buttons.into_iter().enumerate().skip(usize::from(missing)) {
        let r = Rect::new(right - (3 - i) as f32 * 28.0, y, 26.0, 26.0);
        icon_button(ui, r, act_icon(act), name, on, true, Msg::On(row.key, act));
    }
}

/// The small mark of something that lies on the shelf.
fn shelf_mark(ui: &mut Ui<'_, Msg>, x: f32, y: f32) {
    let t = ui.theme();
    let dot = Rect::new(x, y, 18.0, 18.0);
    ui.fill(dot.inflate(1.5), 10.5, t.popup_solid);
    ui.fill(dot, 9.0, t.accent);
    lucide::draw(ui, Icon::Shelf, dot, 11.0, t.on_accent);
}

/// Hit, background and outline that rows and tiles share.
fn row_base(ui: &mut Ui<'_, Msg>, state: &State, row: &Row, rect: Rect) -> (Response, bool, bool) {
    let t = ui.theme();
    let missing = state.is_missing(row.place);
    let chosen = state.selection.has(row.key);
    let id = ui.make_id(&("row", row.key));
    let mut spec = Spec::clickable(Role::ListItem, row.spoken(missing), Msg::Row(row.key));
    spec.selected = chosen;
    spec.draggable = true;
    let r = ui.widget(id, rect, spec);
    if chosen || r.hovered {
        ui.fill(rect, t.radius_widget, if chosen { t.selected } else { t.hover });
    }
    if chosen || r.focus_visible {
        ui.stroke(rect, t.radius_widget, 1.5, t.accent);
    }
    // The buttons lie on the row and take the pointer from it.
    let over = ui.input().pointer.is_some_and(|p| rect.contains(p)) && state.menu.is_none() && !state.confirm;
    let buttons = over || state.selection.current == Some(row.key) && state.selection.len() == 1;
    (r, missing, buttons)
}

fn thumbnail(ui: &mut Ui<'_, Msg>, row: &Row, shown: Option<(ImageId, (u32, u32))>, mark: Rect, icon: f32) {
    let t = ui.theme();
    ui.fill(mark, t.radius_md, t.fill_hover);
    match (shown, row.kind) {
        (Some((id, size)), _) => ui.clip(mark, t.radius_md, |ui| picture(ui, id, size, mark, true)),
        (None, Kind::Color(c)) => {
            ui.fill(mark, t.radius_md, Color::hex(c, 1.0));
            ui.stroke(mark, t.radius_md, 1.0, t.border);
        }
        (None, kind) => lucide::draw(ui, kind_icon(kind, row.folder), mark, icon, t.icon),
    }
}

fn list_row(ui: &mut Ui<'_, Msg>, state: &State, row: &Row, rect: Rect) {
    let t = ui.theme();
    let (_, missing, buttons) = row_base(ui, state, row, rect);
    let mark = Rect::new(rect.x + 7.0, rect.y + 6.0, 64.0, rect.h - 12.0);
    thumbnail(ui, row, state.thumb(row.place), mark, 21.0);
    if row.on_shelf() {
        shelf_mark(ui, mark.right() - 13.0, mark.bottom() - 14.0);
    }
    let x = mark.right() + 13.0;
    let right = rect.right()
        - if buttons {
            94.0
        } else if row.pinned {
            34.0
        } else {
            10.0
        };
    let title = TextStyle { weight: 500, ..t.font_body };
    let ink = if missing { t.text_faint } else { t.text_strong };
    ui.draw_text(&row.title, Rect::new(x, rect.y + 9.0, right - x, 21.0), &title, ink, plain(TextAlign::Start));
    let detail = if missing { joined(&[tr("Missing"), &row.detail]) } else { row.detail.clone() };
    let ink = if missing { t.danger } else { t.text_dim };
    ui.draw_text(&detail, Rect::new(x, rect.y + 31.0, right - x, 18.0), &t.font_caption, ink, plain(TextAlign::Start));
    if buttons {
        row_buttons(ui, row, missing, rect.right() - 6.0, rect.y + (rect.h - 26.0) / 2.0);
    } else if row.pinned {
        let at = Rect::new(rect.right() - 28.0, rect.y, 16.0, rect.h);
        lucide::draw(ui, Icon::Pin, at, 14.0, t.accent);
    }
}

fn tile(ui: &mut Ui<'_, Msg>, state: &State, row: &Row, rect: Rect) {
    let t = ui.theme();
    let (_, missing, buttons) = row_base(ui, state, row, rect);
    let mark = Rect::new(rect.x + 5.0, rect.y + 5.0, rect.w - 10.0, rect.h - 31.0);
    thumbnail(ui, row, state.large(row.place), mark, 28.0);
    if row.on_shelf() {
        shelf_mark(ui, mark.right() - 22.0, mark.bottom() - 22.0);
    }
    if buttons {
        let bar = Rect::new(mark.right() - 88.0, mark.y + 4.0, 84.0, 28.0);
        ui.fill(bar, t.radius_md, t.popup_solid.mul_alpha(0.92));
        row_buttons(ui, row, missing, bar.right(), bar.y + 1.0);
    } else if row.pinned {
        let at = Rect::new(mark.right() - 28.0, mark.y + 4.0, 24.0, 24.0);
        ui.fill(at, t.radius_md, t.popup_solid.mul_alpha(0.92));
        lucide::draw(ui, Icon::Pin, at, 14.0, t.accent);
    }
    let at = Rect::new(rect.x + 8.0, mark.bottom() + 3.0, rect.w - 16.0, 20.0);
    ui.draw_text(&row.detail, at, &t.font_caption, t.text_dim, plain(TextAlign::Center));
}

/// A picture, a line and an explanation in the middle of `area`; returns where buttons go.
fn message(ui: &mut Ui<'_, Msg>, area: Rect, icon: Icon, title: &str, text: &str) -> f32 {
    let t = ui.theme();
    let lines = wrap(ui, text, &t.font_body, (area.w - 40.0).min(440.0), 8);
    let mut y = area.y + ((area.h - 150.0 - lines.len() as f32 * 21.0) / 2.0).max(0.0);
    let disc = Rect::new(area.x + (area.w - 64.0) / 2.0, y, 64.0, 64.0);
    ui.fill(disc, 32.0, t.accent_bg);
    lucide::draw(ui, icon, disc, 28.0, t.icon);
    y += 78.0;
    ui.draw_text(title, Rect::new(area.x, y, area.w, 24.0), &t.font_title, t.text_strong, plain(TextAlign::Center));
    y += 30.0;
    for line in &lines {
        ui.draw_text(line, Rect::new(area.x, y, area.w, 20.0), &t.font_body, t.text_dim, plain(TextAlign::Center));
        y += 21.0;
    }
    let id = ui.make_id(title);
    ui.a11y_text(id, Role::Text, &format!("{title}. {text}"), area);
    y + 14.0
}

fn stored_label(state: &State) -> String {
    tr_args("Delete what is still stored: {n}", &[("n", &state.stored.to_string())])
}

fn explain(ui: &mut Ui<'_, Msg>, state: &State) {
    let (w, h) = (state.size.x, state.size.y);
    let area = Rect::new(PAD, 56.0, w - 2.0 * PAD, h - 56.0 - FOOTER);
    let text = tr(
        "Echo can keep what you copy: texts, links, pictures and files. It stays on this computer, encrypted for your Windows account, and goes to the AI only when you attach it to a chat. What password managers mark as private is not kept.",
    );
    let y = message(ui, area, Icon::Clipboard, tr("Clipboard history is off"), text);
    let x = (w - 260.0) / 2.0;
    ui.button_kind_at(Rect::new(x, y, 260.0, 34.0), tr("Turn on"), ButtonKind::Primary, Msg::TurnOn);
    if state.stored > 0 {
        let r = Rect::new(x, y + 42.0, 260.0, 32.0);
        ui.button_kind_at(r, &stored_label(state), ButtonKind::Secondary, Msg::DeleteStored);
    }
}

/// Where to turn it off, for somebody who never turned it on.
pub fn hint_text(keep: &str) -> String {
    let time = match keep {
        "8h" => tr("8 hours"),
        "7d" => tr("7 days"),
        _ => tr("1 day"),
    };
    tr_args("Echo keeps what you copy, encrypted and on this PC only, for {time}. You can turn it off in Settings > General.", &[("time", time)])
}

/// The line above the list: where the history can be turned off, or, while it is off, that only the
/// shelf's things are here.
fn hint(ui: &mut Ui<'_, Msg>, state: &State) {
    let t = ui.theme();
    let list = state.lay().list;
    let r = Rect::new(PAD, list.y - HINT_H, state.size.x - 2.0 * PAD, HINT_H - 10.0);
    ui.fill(r, t.radius_md, t.fill);
    lucide::draw(ui, Icon::Info, Rect::new(r.x + 10.0, r.y, 16.0, r.h), 15.0, t.text_dim);
    let mut right = r.right() - 5.0;
    let told = state.hint.as_ref().filter(|_| state.on);
    let button = if told.is_some() { (tr("Settings"), Msg::Settings) } else { (tr("Turn on"), Msg::TurnOn) };
    let stored =
        (told.is_none() && state.stored > 0).then(|| (stored_label(state), ButtonKind::Subtle, Msg::DeleteStored));
    for (label, kind, msg) in [(button.0.to_string(), ButtonKind::Secondary, button.1)].into_iter().chain(stored) {
        let w = ui.measure(&label, &t.font_label).x + 24.0;
        right -= w;
        ui.button_kind_at(Rect::new(right, r.y + 4.0, w, r.h - 8.0), &label, kind, msg);
        right -= 6.0;
    }
    let at = Rect::new(r.x + 36.0, r.y, (right - r.x - 36.0).max(0.0), r.h);
    if let Some(text) = told {
        let lines = wrap(ui, text, &t.font_caption, at.w, 2);
        let top = at.y + (at.h - lines.len() as f32 * 16.0) / 2.0;
        for (i, line) in lines.iter().enumerate() {
            let at = Rect::new(at.x, top + i as f32 * 16.0, at.w, 16.0);
            ui.draw_text(line, at, &t.font_caption, t.text, plain(TextAlign::Start));
        }
        let id = ui.make_id("hint");
        return ui.a11y_text(id, Role::Text, text, at);
    }
    let text = tr("Clipboard history is off. Here is what lies on the shelf");
    ui.draw_text(text, at, &t.font_body, t.text, plain(TextAlign::Start));
    let id = ui.make_id("off");
    ui.a11y_text(id, Role::Text, text, at);
}

/// Size, number of characters and the like.
fn facts(state: &State, e: &Entry, place: Place) -> String {
    match &e.body {
        Body::Image { width, height } => joined(&[&format!("{width} × {height}"), &size_text(e.bytes)]),
        Body::Text { more: true, .. } => size_text(e.bytes),
        Body::Text { text, .. } => match e.kind() {
            Kind::Color(c) => format!("RGB {}, {}, {}", c >> 16, c >> 8 & 0xff, c & 0xff),
            _ => trn(text.chars().count() as u64, "{n} character", "{n} characters"),
        },
        Body::Files(files) => {
            let size = spots(place).find_map(|s| state.sizes.get(&s)).map(|n| size_text(*n)).unwrap_or_default();
            let folder = match files.as_slice() {
                [one] => one.path.trim_end_matches(one.name()).trim_end_matches('\\'),
                _ => "",
            };
            joined(&[&size, folder])
        }
    }
}

fn card(ui: &mut Ui<'_, Msg>, state: &State, text: &mut TextView, field: Option<WidgetId>, r: Rect) -> Option<Msg> {
    let t = ui.theme();
    let (e, place) = state.current.as_ref()?;
    ui.fill(r, t.radius_lg, t.card);
    ui.stroke(r, t.radius_lg, 1.0, t.card_line);
    let r = r.deflate(Insets::all(14.0));
    let acts = state.acts();
    let many = state.selection.len() > 1;

    let small: Vec<(Act, &'static str)> = acts
        .iter()
        .filter(|(a, _)| match a {
            // A picture is edited here; opening it is in the menu.
            Act::Open => e.kind() != Kind::Image,
            Act::Copy | Act::Edit | Act::Reveal | Act::Shelve | Act::Pin | Act::Delete => true,
            _ => false,
        })
        .copied()
        .collect();
    let (side, gap) = (36.0, 8.0);
    let width = small.len() as f32 * (side + gap) - gap;
    let mut x = r.x + (r.w - width) / 2.0;
    let y = r.bottom() - side;
    for (act, name) in small {
        let on = match act {
            Act::Shelve => name == tr("Take off the shelf"),
            Act::Pin => e.pinned,
            _ => false,
        };
        icon_button(ui, Rect::new(x, y, side, side), act_icon(act), name, on, false, Msg::Act(act));
        x += side + gap;
    }
    let paste = Rect::new(r.x, y - 48.0, r.w, 38.0);
    let can = acts.iter().any(|(a, _)| *a == Act::Paste);
    ui.disabled(!can, |ui| {
        ui.button_kind_at(paste, tr("Paste"), ButtonKind::Primary, Msg::Act(Act::Paste));
    });

    let centred = |ui: &mut Ui<'_, Msg>, y: f32, h: f32, text: &str, style: &TextStyle, ink: Color| {
        ui.draw_text(text, Rect::new(r.x, y, r.w, h), style, ink, plain(TextAlign::Center));
    };
    if many {
        let n = tr_args("Selected: {n}", &[("n", &state.selection.len().to_string())]);
        let area = Rect::new(r.x, r.y, r.w, paste.y - r.y - 12.0);
        lucide::draw(ui, Icon::Layers, Rect::new(area.x, area.y, area.w, area.h - 40.0), 44.0, t.icon);
        centred(ui, area.y + area.h / 2.0 + 16.0, 24.0, &n, &t.font_title, t.text_strong);
        return None;
    }
    let missing = state.is_missing(*place);
    let title = match e.kind() {
        Kind::Text => tr("Text").to_string(),
        Kind::Link => tr_in("entry", "Link").to_string(),
        Kind::Color(_) => e.title(),
        Kind::Image => tr("Picture").to_string(),
        Kind::Files => e.title(),
    };
    let text_y = paste.y - 78.0;
    centred(ui, text_y, 22.0, &title, &t.font_title, t.text_strong);
    let (line, ink) = if missing {
        (tr("The file was moved or deleted").to_string(), t.danger)
    } else {
        (facts(state, e, *place), t.text_dim)
    };
    centred(ui, text_y + 23.0, 18.0, &line, &t.font_caption, ink);
    let now = state.clock.unwrap_or_else(now_ms);
    centred(ui, text_y + 41.0, 18.0, &joined(&[&e.source, &time_text(e.at, now)]), &t.font_caption, t.text_dim);
    let area = Rect::new(r.x, r.y, r.w, text_y - r.y - 8.0);
    if area.h > 36.0 {
        ui.fill(area, t.radius_widget, t.fill);
        let mut clicked = None;
        ui.clip(area, t.radius_widget, |ui| {
            if text.reader.key().is_some() {
                clicked = text.paint(ui, area, field, state.menu.is_some() || state.confirm);
            } else {
                preview(ui, state.large(*place), e, area);
            }
        });
        return clicked;
    }
    None
}

/// The entry in small; `shown` is its picture, if there is one, and its size.
pub fn preview<A: Clone>(ui: &mut Ui<'_, A>, shown: Option<(ImageId, (u32, u32))>, e: &Entry, area: Rect) {
    let t = ui.theme();
    if let Some((id, size)) = shown {
        return picture(ui, id, size, area, false);
    }
    let inner = area.deflate(Insets::all(12.0));
    match &e.body {
        Body::Text { text, .. } => {
            if let Kind::Color(c) = e.kind() {
                return ui.fill(area, 0.0, Color::hex(c, 1.0));
            }
            let room = (inner.h / 20.0).max(1.0) as usize;
            for (i, line) in
                wrap(ui, text.trim_start_matches(['\r', '\n']), &t.font_body, inner.w, room).iter().enumerate()
            {
                let at = Rect::new(inner.x, inner.y + i as f32 * 20.0, inner.w, 20.0);
                ui.draw_text(line, at, &t.font_body, t.text, TextOpts { ellipsis: false, ..plain(TextAlign::Start) });
            }
        }
        Body::Files(files) if files.len() > 1 => {
            let room = ((inner.h / 24.0) as usize).max(1);
            for (i, f) in files.iter().take(room).enumerate() {
                let y = inner.y + i as f32 * 24.0;
                let icon = if f.dir { Icon::Folder } else { Icon::File };
                lucide::draw(ui, icon, Rect::new(inner.x, y, 18.0, 22.0), 14.0, t.icon);
                let at = Rect::new(inner.x + 26.0, y, inner.w - 26.0, 22.0);
                let rest = files.len() - i;
                let last = i + 1 == room && rest > 1;
                let name =
                    if last { tr_args("and {n} more", &[("n", &rest.to_string())]) } else { f.name().to_string() };
                ui.draw_text(&name, at, &t.font_body, t.text, plain(TextAlign::Start));
            }
        }
        _ => {
            let folder = matches!(&e.body, Body::Files(files) if files.iter().all(|f| f.dir));
            lucide::draw(ui, kind_icon(e.kind(), folder), area, 52.0, t.icon);
        }
    }
}

/// The window is solid, and so is its menu.
pub fn theme(t: &Theme) -> Theme {
    Theme { popup_bg: t.card, ..t.clone() }
}

/// The window's own ground.
pub fn backdrop(ui: &mut Ui<'_, Msg>, all: Rect) {
    let t = ui.theme();
    ui.fill(all.inflate(-0.5), 16.0, t.popup_solid);
    ui.stroke(all.inflate(-0.5), 16.0, 1.0, t.border);
}

pub fn view(ui: &mut Ui<'_, Msg>, state: &mut State) -> FieldResponse {
    let t = ui.theme();
    ui.set_static_carets(true);
    let (w, h) = (state.size.x, state.size.y);
    let field = top(ui, state);
    if state.explains() {
        explain(ui, state);
    } else {
        if state.banded() {
            hint(ui, state);
        }
        list(ui, state, field.response.id);
    }
    footer(ui, state);
    if state.confirm {
        confirm(ui, state);
    }
    if let Some((at, mut menu)) = state.menu.take() {
        let items = state.menu_items();
        let bounds = Rect::new(4.0, 4.0, w - 8.0, h - 8.0);
        match ui.context_menu(tr("Actions"), at, bounds, &items, &mut menu) {
            MenuOutcome::None if !items.is_empty() => state.menu = Some((at, menu)),
            MenuOutcome::Activate(msg) => state.picked = Some(msg),
            _ => {}
        }
    }
    if state.drop_over {
        let r = Rect::new(8.0, 8.0, w - 16.0, h - 16.0);
        ui.fill(r, t.radius_popup, t.popup_solid.mul_alpha(0.92));
        ui.fill(r, t.radius_popup, t.accent_bg);
        ui.stroke(r, t.radius_popup, 2.0, t.accent);
        lucide::draw(ui, Icon::Shelf, Rect::new(r.x, r.y, r.w, r.h - 50.0), 48.0, t.accent);
        let at = Rect::new(r.x, r.y + r.h / 2.0 + 14.0, r.w, 30.0);
        ui.draw_text(tr("Put on the shelf"), at, &t.font_title, t.text_strong, plain(TextAlign::Center));
    }
    field
}

fn top(ui: &mut Ui<'_, Msg>, state: &mut State) -> FieldResponse {
    let t = ui.theme();
    let w = state.size.x;
    let explains = state.explains();
    let corner = |i: f32| Rect::new(w - PAD - 28.0 - i * 30.0, 18.0, 28.0, 28.0);
    let mut field = FieldResponse::default();
    if !explains {
        let name = if state.clears_shelf() {
            tr("Clear the shelf. Pinned entries stay")
        } else {
            tr("Clear the history. Pinned entries and the shelf stay")
        };
        ui.disabled(state.to_clear == 0, |ui| {
            icon_button(ui, Rect::new(PAD, 14.0, 36.0, 36.0), Icon::Trash, name, false, true, Msg::AskClear);
        });
        let labels = Filter::ALL.map(|f| match (f, state.shelf_count) {
            (Filter::Shelf, n) if n > 0 => format!("{} · {n}", tr(f.label())),
            _ => tr(f.label()).to_string(),
        });
        let font = TextStyle { weight: 600, ..t.font_label };
        let widths = labels.each_ref().map(|l| ui.measure(l, &font).x.ceil() + 24.0);
        let strip_w = widths.iter().sum::<f32>() + 6.0;
        let two = w < ONE_LINE;
        let strip = if two {
            Rect::new(PAD, 60.0, strip_w, 34.0)
        } else {
            Rect::new(corner(1.0).x - 10.0 - strip_w, 15.0, strip_w, 34.0)
        };
        let x = PAD + 44.0;
        let r = Rect::new(x, 14.0, (if two { corner(1.0).x } else { strip.x }) - 10.0 - x, 36.0);
        field = ui.text_field_after(r, 22.0, tr("Search"), &mut state.query, tr("Search"));
        lucide::draw(ui, Icon::Search, Rect::new(r.x + 10.0, r.y, 16.0, r.h), 15.0, t.text_dim);
        if let Some(id) = field.response.id {
            ui.request_focus(id);
        }
        filters(ui, state.filter, strip, &labels, &widths, &font);
    }
    icon_button(ui, corner(1.0), Icon::Pin, tr("Keep open"), state.keep_open, true, Msg::KeepOpen);
    icon_button(ui, corner(0.0), Icon::Sliders, tr("Settings"), false, true, Msg::Settings);
    field
}

/// One strip, one tab stop; the arrows go along it.
fn filters(ui: &mut Ui<'_, Msg>, now: Filter, strip: Rect, labels: &[String; 5], widths: &[f32; 5], font: &TextStyle) {
    let t = ui.theme();
    ui.fill(strip, t.radius_widget, t.fill_hover);
    ui.a11y_group(Role::Group, tr("Filters"), strip, |ui| {
        ui.focus_group("filters", |ui| {
            let mut x = strip.x + 3.0;
            for ((f, label), w) in Filter::ALL.into_iter().zip(labels).zip(widths) {
                let rect = Rect::new(x, strip.y + 3.0, *w, strip.h - 6.0);
                x += w;
                let id = ui.make_id(&("filter", f));
                let mut spec = Spec::clickable(Role::Tab, label, Msg::Filter(f));
                spec.selected = f == now;
                let r = ui.widget(id, rect, spec);
                if f == now {
                    ui.fill(rect, t.radius_md, t.accent);
                } else if r.hovered {
                    ui.fill(rect, t.radius_md, t.hover);
                }
                let ink = if f == now { t.on_accent } else { t.text };
                ui.draw_text(label, rect, font, ink, TextOpts { align: TextAlign::Center, ellipsis: false });
                if r.focus_visible {
                    ui.stroke(rect.inflate(1.5), t.radius_md + 1.5, 1.5, t.focus_ring);
                }
            }
        });
    });
}

/// What "Clear" takes and what it leaves, before it does.
fn confirm(ui: &mut Ui<'_, Msg>, state: &mut State) {
    let t = ui.theme();
    let (title, text) = if state.clears_shelf() {
        (tr("Clear the shelf?"), "Entries to take off: {n}. Pinned entries stay, and so do your files on the disk.")
    } else {
        (tr("Clear the history?"), "Entries to delete: {n}. Pinned entries and what lies on the shelf stay.")
    };
    let text = tr_args(text, &[("n", &state.to_clear.to_string())]);
    let all = Rect::new(0.0, 0.0, state.size.x, state.size.y);
    ui.modal(all, title);
    let outside = ui.make_id("outside");
    ui.widget(outside, all, Spec::new(Role::Pane, title));
    let lines = wrap(ui, &text, &t.font_body, 288.0, 5);
    let r = Rect::new(PAD, 56.0, 320.0, 92.0 + lines.len() as f32 * 20.0);
    ui.shadow(r, t.radius_lg, &t.shadow_popup);
    ui.block(r, title);
    ui.fill(r, t.radius_lg, t.popup_solid);
    ui.stroke(r, t.radius_lg, 1.0, t.border);
    let x = r.x + 16.0;
    ui.draw_text(title, Rect::new(x, r.y + 12.0, 288.0, 22.0), &t.font_title, t.text_strong, plain(TextAlign::Start));
    for (i, line) in lines.iter().enumerate() {
        let at = Rect::new(x, r.y + 38.0 + i as f32 * 20.0, 288.0, 20.0);
        ui.draw_text(line, at, &t.font_body, t.text, plain(TextAlign::Start));
    }
    let id = ui.make_id("question");
    ui.a11y_text(id, Role::Text, &format!("{title} {text}"), r);
    let button = |i: f32| Rect::new(x + i * 148.0, r.bottom() - 46.0, 140.0, 32.0);
    ui.button_kind_at(button(0.0), tr("Clear"), ButtonKind::Danger, Msg::Clear);
    let cancel = ui.button_kind_at(button(1.0), tr("Cancel"), ButtonKind::Secondary, Msg::CancelClear);
    if let Some(id) = cancel.id {
        ui.request_focus(id);
    }
    let away = |e: &Event<Msg>| matches!(e, Event::Escape) || matches!(e, Event::Click { id, .. } if *id == outside);
    if ui.events().iter().any(away) {
        state.picked = Some(Msg::CancelClear);
    }
}

fn empty(state: &State) -> (Icon, &'static str, &'static str) {
    let what = tr("What you copy from now on appears here.");
    if !state.query.text().is_empty() {
        return (Icon::Search, tr("Nothing found"), tr("Try other words or another filter."));
    }
    match state.filter {
        Filter::Shelf => (
            Icon::Shelf,
            tr("The shelf is empty"),
            tr("Drop files, pictures or text here, on the pill or on the shelf button. Drag them out where you need them."),
        ),
        Filter::All => (Icon::Clipboard, tr("Nothing copied yet"), what),
        Filter::Pictures => (Icon::Image, tr("No pictures here"), what),
        Filter::Texts => (Icon::Type, tr("No texts here"), what),
        Filter::Files => (Icon::File, tr("No files here"), what),
    }
}

fn list(ui: &mut Ui<'_, Msg>, state: &mut State, field: Option<WidgetId>) {
    state.text.forget_place();
    let t = ui.theme();
    let lay = state.lay();
    let view = lay.list;
    if state.rows.is_empty() {
        let (icon, title, text) = empty(state);
        message(ui, Rect::new(PAD, view.y, state.size.x - 2.0 * PAD, view.h), icon, title, text);
        return;
    }
    ui.clip(view, 0.0, |ui| {
        ui.a11y_group(Role::List, tr("Entries"), view, |ui| {
            // One tab stop: the arrows of the window move the selection.
            ui.focus_group("entries", |ui| {
                for i in state.in_sight() {
                    let row = &state.rows[i];
                    if lay.grid {
                        let w = (view.w - GAP * COLUMNS as f32) / COLUMNS as f32;
                        let (column, line) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
                        let y = view.y + line * lay.line_h - state.offset;
                        let at = Rect::new(view.x + 1.0 + column * (w + GAP), y + 1.0, w, lay.line_h - GAP);
                        tile(ui, state, row, at);
                    } else {
                        let y = view.y + i as f32 * lay.line_h - state.offset;
                        list_row(ui, state, row, Rect::new(view.x + 1.0, y + 1.0, view.w - 9.0, lay.line_h - 4.0));
                    }
                }
            });
        });
    });
    let all = state.lines() as f32 * lay.line_h;
    if all > view.h {
        let h = (view.h * view.h / all).max(28.0);
        let y = view.y + (view.h - h) * state.offset / state.max_offset().max(1.0);
        ui.fill(Rect::new(view.right() - 4.0, y, 3.0, h), 1.5, t.scroll_thumb);
    }
    if let Some(r) = lay.card {
        let mut text = std::mem::take(&mut state.text);
        if let Some(msg) = card(ui, state, &mut text, field, r) {
            state.picked = Some(msg);
        }
        state.text = text;
    }
}

fn footer(ui: &mut Ui<'_, Msg>, state: &State) {
    let t = ui.theme();
    let (w, y) = (state.size.x, state.size.y - FOOTER);
    ui.line(Point::new(PAD, y), Point::new(w - PAD, y), 1.0, t.line);
    let mut right = w - PAD;
    if !state.rows.is_empty() {
        let n = trn(state.rows.len() as u64, "{n} entry", "{n} entries");
        let count_w = ui.measure(&n, &t.font_caption).x.ceil() + 2.0;
        right -= count_w;
        let r = Rect::new(right, y, count_w, FOOTER);
        ui.draw_text(&n, r, &t.font_caption, t.text_dim, plain(TextAlign::End));
        let id = ui.make_id("count");
        ui.a11y_text(id, Role::Text, &n, r);
        right -= 12.0;
    }
    if let Some(text) = &state.status {
        let r = Rect::new(PAD + 2.0, y, right - PAD, FOOTER);
        ui.draw_text(text, r, &t.font_caption, t.text_strong, plain(TextAlign::Start));
        let id = ui.make_id("status");
        ui.a11y_text(id, Role::Text, text, r);
        return;
    }
    let can = |act: Act| state.acts().iter().any(|(a, _)| *a == act);
    let hints: [(&[&str], &str, bool); 7] = [
        (&["Enter"], tr("Paste"), can(Act::Paste)),
        (&["Ctrl", "C"], tr("Copy"), can(Act::Copy)),
        (&["Ctrl", "P"], tr("Pin"), can(Act::Pin)),
        (&["Shift", "Del"], tr("Delete"), can(Act::Delete)),
        (&["Ctrl", "Tab"], tr("Filters"), !state.explains()),
        (&["Esc"], tr("Close"), true),
        (&["Shift", "F10"], tr("More"), can(Act::Delete)),
    ];
    let mut x = PAD;
    for (keys, label, _) in hints.into_iter().filter(|h| h.2) {
        let caps: Vec<f32> = keys.iter().map(|k| (ui.measure(k, &t.font_tiny).x.ceil() + 10.0).max(20.0)).collect();
        let label_w = ui.measure(label, &t.font_caption).x.ceil() + 1.0;
        let all = caps.iter().map(|w| w + 3.0).sum::<f32>() + 3.0 + label_w;
        if x + all > right {
            break;
        }
        for (key, w) in keys.iter().zip(&caps) {
            let cap = Rect::new(x, y + 11.0, *w, 19.0);
            ui.fill(cap, 5.0, t.fill_hover);
            ui.stroke(cap, 5.0, 1.0, t.line);
            ui.draw_text(key, cap, &t.font_tiny, t.text, TextOpts { align: TextAlign::Center, ellipsis: false });
            x += w + 3.0;
        }
        x += 3.0;
        ui.draw_text(
            label,
            Rect::new(x, y, label_w, FOOTER),
            &t.font_caption,
            t.text_dim,
            TextOpts { ellipsis: false, ..plain(TextAlign::Start) },
        );
        x += label_w + 13.0;
    }
}
