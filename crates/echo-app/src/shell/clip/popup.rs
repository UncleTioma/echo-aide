//! The window of the clipboard history and the shelf, one list. Made when it opens, gone when it closes.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use echo_core::{
    blur_hide::{BlurHide, Front, Now, TYPING_GRACE},
    clip::{links, Body, Entry, Filter, Kind, Place, Selection},
    i18n::tr,
    screen_side::{Dock, Rect as PxRect},
};
use echo_gfx::windows::{
    core::{w, Result},
    Win32::{
        Foundation::{HWND, POINT},
        Graphics::Gdi::ScreenToClient,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::{
                Ime::{ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, CANDIDATEFORM, CFS_CANDIDATEPOS},
                KeyboardAndMouse::{GetAsyncKeyState, GetDoubleClickTime, ReleaseCapture, SetCapture},
            },
            WindowsAndMessaging::*,
        },
    },
};
use echo_gfx::{Gfx, Surface, WindowTarget};
use echo_platform::{
    clip::{
        drag::DragEnd,
        drop::{self, Over, ShelfTarget},
        listen::now_ms,
        service::{Dropped, To, Use},
        spots, Service, Spot, Which,
    },
    launcher,
    monitors::Monitor,
    uiloop::{self, Event},
    warn,
    windows::info,
};
use echo_ui::{Button, Cursor, Input, Key, KeyPress, MenuState, Mods, Point, Rect, Session, Theme, WidgetId};
use windows_numerics::Vector2;

use super::drag_host;
use super::view::{self, large_id, thumb_id, Act, Msg, State};
use crate::shell::canvas::{replay, MeasuredCanvas, PainterCanvas};
use crate::shell::chat::view::paint_tooltip;
use crate::shell::spotlight::{self, WindowEvent};

/// What only the app can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Settings,
    TurnOn,
    /// The hint in the window was shown.
    Hinted,
    Attach(Vec<PathBuf>),
    Notice(String),
}

pub struct Popup {
    surface: Option<Surface>,
    target: WindowTarget,
    hwnd: HWND,
    pub state: State,
    session: Session<Msg>,
    scale: f32,
    pub dirty: bool,
    ops: Vec<echo_ui::DrawOp>,
    /// Taken before the window goes.
    drop: Option<ShelfTarget>,
    over: Rc<Cell<bool>>,
    /// A drag of our own is on its way.
    dragging: Rc<Cell<bool>>,
    dragged: Vec<Place>,
    /// The drag ended on our own bar.
    pub came_back: bool,
    /// Pictures already asked for, and how large.
    asked: HashMap<echo_ui::ImageId, u32>,
    /// The click that pasted last: the second one of a double click does not paste again.
    clicked: Option<(Point, Instant)>,
    /// The entry whose whole text was asked for.
    whole: Option<u64>,
    pointer: Option<Point>,
    /// Where the pointer was seen last, client pixels. Windows also reports a move when only
    /// something under the pointer changed.
    pub(super) seen: Option<Point>,
    /// Follows the pointer a little behind it, DIPs: where that one is heading.
    trail: Option<Point>,
    /// The pointer crosses rows on its way to the card: the one under it is chosen if it stops there.
    stops: Option<Instant>,
    /// A selection was let go outside the card here, DIPs: the rows near it do not count yet.
    let_go: Option<Point>,
    /// The left button is down on the window.
    pressing: bool,
    /// The choice made with Ctrl or Shift: hovering leaves it alone while it lasts.
    picked: Option<Selection>,
    /// What was sent to be pasted.
    #[cfg(test)]
    pub pasted: Vec<Vec<Spot>>,
    /// Texts copied and links opened from the card.
    #[cfg(test)]
    pub done: Vec<(&'static str, String)>,
    /// The ages in the rows are of this moment.
    refreshed: Instant,
    field: Option<WidgetId>,
    blur: BlurHide,
    born: Instant,
    pub closed: bool,
}

/// How often the ages change.
const MINUTE: Duration = Duration::from_secs(60);
/// A pointer that was heading for the card has stopped on a row after this long.
pub(super) const STOPPED: Duration = Duration::from_millis(150);
/// How far behind the pointer its trail is, DIPs.
const TRAIL: f32 = 12.0;
/// How far from the end of a selection the rows count again, DIPs.
const NEAR: f32 = 60.0;
/// Between frames while a selection pulls the text along.
const FRAME: Duration = Duration::from_millis(12);

/// Where the popup goes: by the button that opened it, or in the upper middle of the screen.
/// Always whole inside the work area.
pub fn place(work: PxRect, size: (i32, i32), gap: i32, anchor: Option<(PxRect, Dock)>) -> (i32, i32) {
    let (w, h) = size;
    let (x, y) = match anchor {
        Some((a, dock)) => {
            let (middle, beside) = ((a.left + a.right - w) / 2, (a.top + a.bottom - h) / 2);
            match dock {
                Dock::Bottom => (middle, a.top - gap - h),
                Dock::Top => (middle, a.bottom + gap),
                Dock::Left => (a.right + gap, beside),
                Dock::Right => (a.left - gap - w, beside),
            }
        }
        None => (work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 3),
    };
    (x.min(work.right - w).max(work.left), y.min(work.bottom - h).max(work.top))
}

fn held(key: i32) -> bool {
    // SAFETY: plain query.
    unsafe { GetAsyncKeyState(key) < 0 }
}

/// The pointer in client pixels, wherever it is.
fn pointer_in(hwnd: HWND) -> Option<Point> {
    let mut at = POINT::default();
    // SAFETY: a valid pointer and our own window.
    let known = unsafe { GetCursorPos(&mut at).is_ok() && ScreenToClient(hwnd, &mut at).as_bool() };
    known.then(|| Point::new(at.x as f32, at.y as f32))
}

/// Everything but pasting, which needs the window. `entry` is the one it is about when it is one
/// only. What to tell the user, if anything.
pub fn act_on(act: Act, places: &[Place], entry: Option<&Entry>, service: &Service) -> Option<String> {
    let first: Vec<Spot> = places.iter().filter_map(|p| spots(*p).next()).collect();
    let on_shelf: Vec<u64> = places.iter().filter_map(|p| p.shelf).collect();
    match act {
        Act::Paste | Act::PastePlain | Act::DragAll => {}
        Act::Copy => service.deliver(first, false, To::Clipboard),
        Act::Open => {
            let entry = entry?;
            let target = match &entry.body {
                Body::Files(files) => files.first()?.path.clone(),
                Body::Text { text, .. } if entry.kind() == Kind::Link => text.trim().to_string(),
                _ => {
                    service.deliver(first, false, To::Files(Use::Open));
                    return None;
                }
            };
            if launcher::open(&target, "", None, false).is_err() {
                return Some(tr("Could not open it").into());
            }
        }
        Act::Edit => service.deliver(first, false, To::Files(Use::Edit)),
        Act::Reveal => {
            if let Body::Files(files) = &entry?.body {
                let _ = files.first().map(|f| launcher::reveal(&f.path));
            }
        }
        Act::Shelve if on_shelf.len() == places.len() => {
            service.remove(Which::Shelf, on_shelf);
            return Some(tr("Taken off the shelf").into());
        }
        Act::Shelve => service.shelve(places.iter().filter(|p| p.shelf.is_none()).filter_map(|p| p.history).collect()),
        Act::Attach => service.deliver(first, false, To::Files(Use::Attach)),
        Act::Pin => {
            let place = *places.first()?;
            service.pin(place, !entry?.pinned);
        }
        Act::Delete => {
            for which in [Which::History, Which::Shelf] {
                let ids = places.iter().flat_map(|p| spots(*p)).filter(|s| s.0 == which).map(|s| s.1).collect();
                service.remove(which, ids);
            }
        }
    }
    None
}

impl Popup {
    pub fn open(
        gfx: &Gfx,
        theme: &Theme,
        monitor: &Monitor,
        anchor: Option<(PxRect, Dock)>,
        mut state: State,
        dropped: Option<Dropped>,
    ) -> Result<Popup> {
        let scale = echo_gfx::metrics::dpi_scale(monitor.dpi);
        let gap = (8.0 * scale) as i32;
        let (work_w, work_h) = (monitor.work.right - monitor.work.left, monitor.work.bottom - monitor.work.top);
        let room = Point::new((work_w - 2 * gap) as f32 / scale, (work_h - 2 * gap) as f32 / scale);
        state.size = view::fit(room);
        let size = ((state.size.x * scale) as i32, (state.size.y * scale) as i32);
        let (x, y) = place(monitor.work, size, gap, anchor);
        // SAFETY: static class and a top-level popup owned and destroyed on this thread.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(spotlight::proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("Echo.Clipboard"),
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST,
                w!("Echo.Clipboard"),
                w!("Echo"),
                WS_POPUP,
                x,
                y,
                size.0,
                size.1,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let target = WindowTarget::new(gfx, hwnd, true)?;
        let (over, dragging) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let on = {
            let (over, dragging) = (over.clone(), dragging.clone());
            move |event| {
                let here = matches!(event, Over::At { .. }) && !dragging.get();
                if over.replace(here) != here {
                    uiloop::post(Event::WorkerReady);
                }
                here
            }
        };
        let drop = dropped
            .and_then(|d| drop::register(hwnd, d, Box::new(on)).map_err(|e| warn!("clipboard drop target: {e}")).ok());
        let mut popup = Popup {
            surface: None,
            target,
            hwnd,
            state,
            session: Session::new(),
            scale,
            dirty: true,
            ops: Vec::new(),
            drop,
            over,
            dragging,
            dragged: Vec::new(),
            came_back: false,
            asked: HashMap::new(),
            clicked: None,
            whole: None,
            pointer: None,
            seen: pointer_in(hwnd),
            trail: None,
            stops: None,
            let_go: None,
            pressing: false,
            picked: None,
            #[cfg(test)]
            pasted: Vec::new(),
            #[cfg(test)]
            done: Vec::new(),
            refreshed: Instant::now(),
            field: None,
            blur: BlurHide::new(TYPING_GRACE),
            born: Instant::now(),
            closed: false,
        };
        popup.paint(gfx, theme, Input::default())?;
        // SAFETY: our own window; a hotkey or a click grants the foreground, ECHO_TEST leaves it.
        unsafe {
            let test = std::env::var_os("ECHO_TEST").is_some();
            let _ = ShowWindow(hwnd, if test { SW_SHOWNOACTIVATE } else { SW_SHOW });
        }
        echo_platform::focus::take(hwnd);
        Ok(popup)
    }

    pub fn in_front(&self) -> bool {
        info::foreground() == self.hwnd.0 as usize as u64
    }

    /// Closes once another window has the focus for good; Win+Space and back is not that.
    pub(super) fn follow_focus(&mut self, front: Front, at: Duration) {
        let held = self.state.keep_open || self.dragging.get();
        self.closed |= self.blur.step(Now { allowed: true, front, minimized: false, held }, at);
    }

    /// When to look at the focus, the tooltip or the ages again.
    pub fn next_wake(&self) -> Option<Duration> {
        let now = self.born.elapsed();
        let tip = self.session.tooltip.next_deadline().map(|at| Duration::from_millis(at).saturating_sub(now));
        let ages = Some(MINUTE.saturating_sub(self.refreshed.elapsed()));
        let stops = self.stops.map(|at| at.saturating_duration_since(Instant::now()));
        let pull = self.state.text.is_pulled().then_some(FRAME);
        self.blur.wait(now).into_iter().chain(tip).chain(ages).chain(stops).chain(pull).min()
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.get()
    }

    /// The entries of the drag under way.
    pub fn dragged(&self) -> &[Place] {
        &self.dragged
    }

    /// Shows what the filter lets through, from the top.
    pub fn show(&mut self, filter: Filter, service: &Service) {
        self.state.filter = filter;
        self.start(service);
    }

    fn start(&mut self, service: &Service) {
        self.state.offset = 0.0;
        self.state.arrowed = false;
        self.state.selection = Default::default();
        self.refresh(service);
        self.reveal(service);
    }

    fn reveal(&mut self, service: &Service) {
        self.state.reveal();
        self.ask_pictures(service);
    }

    /// Opens on one entry.
    pub fn choose(&mut self, (which, id): Spot, service: &Service) {
        let key = service.lists().get(which).get(id).map(Entry::key);
        if let Some(key) = key {
            self.state.selection.only(key);
            self.refresh(service);
            self.reveal(service);
        }
    }

    /// Reads the lists again.
    pub fn refresh(&mut self, service: &Service) {
        self.state.refresh(&service.lists(), now_ms());
        self.refreshed = Instant::now();
        self.dirty = true;
        self.ask_pictures(service);
        // The lists have only the beginning of a long text.
        if let Some((e, place)) = self.state.current.as_ref().filter(|_| self.state.text.reader.is_partial()) {
            if self.whole != Some(e.key()) {
                self.whole = Some(e.key());
                spots(*place).take(1).for_each(|(which, id)| service.text(which, id));
            }
        } else {
            self.whole = None;
        }
    }

    /// Asks for the pictures in sight and forgets the large ones that are not.
    fn ask_pictures(&mut self, service: &Service) {
        let px = (self.state.large_w() * self.scale) as u32;
        let mut large = Vec::new();
        for row in &self.state.rows[self.state.in_sight()] {
            let Some(spot) = spots(row.place).next().filter(|_| matches!(row.kind, Kind::Image | Kind::Files)) else {
                continue;
            };
            if self.asked.insert(thumb_id(spot), 0).is_none() {
                service.thumb(spot.0, spot.1);
            }
            if self.state.grid() || self.state.selection.current == Some(row.key) {
                large.push(spot);
            }
        }
        // The chosen one is on the card wherever the list is scrolled.
        let current = self.state.current.as_ref().filter(|(e, _)| matches!(e.kind(), Kind::Image | Kind::Files));
        large.extend(current.and_then(|(_, place)| spots(*place).next()));
        let keep: Vec<_> = large.iter().map(|s| large_id(*s)).collect();
        let is_large = |id: &echo_ui::ImageId| id.0 & 2 != 0;
        self.state.images.retain(|id, _| !is_large(id) || keep.contains(id));
        self.asked.retain(|id, _| !is_large(id) || keep.contains(id));
        for spot in large {
            if self.asked.insert(large_id(spot), px) != Some(px) {
                service.large(spot.0, spot.1, px);
            }
        }
    }

    pub fn picture(&mut self, spot: Spot, large: bool, bmp: echo_platform::icons::IconBitmap) {
        let id = if large { large_id(spot) } else { thumb_id(spot) };
        // Scrolled past meanwhile.
        if !self.asked.contains_key(&id) {
            return;
        }
        self.state.images.insert(id, echo_gfx::Image::from_pbgra(bmp.width, bmp.height, bmp.bgra));
        // The recorded picture stays the same when only a bitmap came.
        self.ops.clear();
        self.dirty = true;
    }

    /// The data of a drag is ready. Nothing starts when the button was let go meanwhile.
    pub fn start_drag(&mut self, formats: drag_host::Formats) {
        if !drag_host::start(formats) {
            return self.release();
        }
        self.dragging.set(true);
    }

    /// Forgets the pressed button: OLE or nobody saw it come up.
    fn release(&mut self) {
        let away = Input::at(Point::new(-1000.0, -1000.0)).release(Button::Left);
        let _ = self.session.step(&away);
        self.pointer = None;
        self.pressing = false;
        self.dirty = true;
        if self.state.text.let_go() && !echo_platform::quiet::quiet() {
            // SAFETY: gives back what `capture` took.
            let _ = unsafe { ReleaseCapture() };
        }
    }

    fn drag_ended(&mut self, end: DragEnd, service: &Service, remove_after: bool) {
        self.dragging.set(false);
        self.release();
        // The way it went during the drag does not count.
        self.seen = pointer_in(self.hwnd);
        let shelved: Vec<u64> = std::mem::take(&mut self.dragged).iter().filter_map(|p| p.shelf).collect();
        let back = std::mem::take(&mut self.came_back);
        if end == DragEnd::Taken {
            if !back && remove_after {
                service.remove_dragged(Which::Shelf, shelved);
            }
            self.closed |= !self.state.keep_open;
        } else if !self.state.keep_open && !echo_platform::quiet::quiet() {
            // The other window may have taken the front while the drag was over it.
            echo_platform::focus::take(self.hwnd);
        }
    }

    /// Does something with the chosen entries.
    fn act(&mut self, act: Act, service: &Service, front: Option<isize>) {
        let places: Vec<Place> = self.state.chosen().iter().map(|r| r.place).collect();
        let Some((entry, _)) = self.state.current.clone().filter(|_| !places.is_empty()) else { return };
        match act {
            // Nothing to paste: the window stays and says why.
            Act::Paste if places.iter().all(|p| self.state.is_missing(*p)) => {}
            Act::Paste | Act::PastePlain => {
                // While our window is in front, Windows lets us hand the front over.
                if let Some(window) = front {
                    echo_platform::focus::give_back(window);
                }
                let from: Vec<Spot> = places.iter().filter_map(|p| spots(*p).next()).collect();
                #[cfg(test)]
                self.pasted.push(from.clone());
                service.deliver(from, act == Act::PastePlain, To::Paste(front));
                self.closed |= !self.state.keep_open;
            }
            Act::DragAll => {
                self.choose_all(service);
                self.state.status = Some(tr("Now drag any of the entries: all of them go along").into());
            }
            _ => self.state.status = act_on(act, &places, Some(&entry), service),
        }
    }

    fn choose_all(&mut self, service: &Service) {
        let shown = self.state.shown();
        if let (Some(first), Some(last)) = (shown.first(), shown.last()) {
            self.state.selection.only(*last);
            self.state.selection.extend(*first, &shown);
            self.refresh(service);
        }
    }

    /// The keyboard goes back to the search, so that typing always searches.
    fn focus_field(&mut self) {
        if let Some(field) = self.field {
            self.session.focus(field);
        }
    }

    /// A plain click pastes the row; with Ctrl or Shift held it chooses several.
    pub(super) fn click(&mut self, key: u64, mods: Mods, service: &Service, front: Option<isize>) {
        let before = self.clicked.take();
        if !mods.shift && !mods.ctrl {
            let at = self.pointer.unwrap_or_default();
            // SAFETY: plain query.
            let double = Duration::from_millis(unsafe { GetDoubleClickTime() }.into());
            if before.is_some_and(|(p, when)| p.dist(at) <= echo_ui::DRAG_THRESHOLD && when.elapsed() <= double) {
                return;
            }
            self.clicked = Some((at, Instant::now()));
            self.state.selection.only(key);
            self.focus_field();
            self.refresh(service);
            return self.act(Act::Paste, service, front);
        }
        if mods.shift {
            self.state.selection.extend(key, &self.state.shown());
        } else {
            self.state.selection.toggle(key);
        }
        // Once more on the only one lets go of it.
        self.picked = Some(self.state.selection.clone()).filter(|p| self.picked.as_ref() != Some(p));
        self.state.arrowed = true;
        self.focus_field();
        self.refresh(service);
    }

    /// The pointer moved, client pixels: the row under it is the chosen one, ready on the card.
    fn hover(&mut self, to: Point, service: &Service) {
        let moved = self.seen.replace(to) != Some(to);
        let at = Point::new(to.x / self.scale, to.y / self.scale);
        let to_card = self.heads_for_card(at);
        let card = self.state.lay().card;
        self.let_go = self.let_go.filter(|p| p.dist(at) < NEAR && !card.is_some_and(|c| c.contains(at)));
        if moved {
            self.stops = None;
        }
        if self.let_go.is_some() {
            return;
        }
        let state = &self.state;
        let busy = state.menu.is_some() || state.confirm || state.drop_over || self.dragging.get() || self.pressing;
        let several = state.selection.len() > 1 || self.picked.as_ref() == Some(&state.selection);
        // With Shift or Ctrl held it is on its way to the next row to add.
        if !moved || busy || several || held(0x10) || held(0x11) {
            return;
        }
        if to_card && self.row_at(at).is_some_and(|key| state.selection.current != Some(key)) {
            self.stops = Some(Instant::now() + STOPPED);
            return;
        }
        self.choose_at(at, service);
    }

    /// Whether the pointer is on its way to the card: the rows it crosses are not meant then.
    fn heads_for_card(&mut self, at: Point) -> bool {
        let from = *self.trail.get_or_insert(at);
        let far = from.dist(at);
        let (dx, dy) = (at.x - from.x, at.y - from.y);
        if far > TRAIL {
            let k = TRAIL / far;
            self.trail = Some(Point::new(at.x - dx * k, at.y - dy * k));
        }
        let Some(card) = self.state.lay().card.filter(|_| far >= TRAIL * 0.6 && dx > 0.0) else { return false };
        let y = at.y + dy / dx * (card.x - at.x).max(0.0);
        (card.y..card.bottom()).contains(&y)
    }

    fn row_at(&self, at: Point) -> Option<u64> {
        match self.session.frame().hit_test(at)?.action {
            Some(Msg::Row(key) | Msg::On(key, _)) => Some(key),
            _ => None,
        }
    }

    fn choose_at(&mut self, at: Point, service: &Service) {
        let Some(key) = self.row_at(at) else { return };
        if self.state.selection.current != Some(key) {
            self.state.selection.only(key);
            // Enter must not go to a row the Tab key is still on.
            self.focus_field();
            self.refresh(service);
        }
    }

    fn message(&mut self, msg: Msg, service: &Service, front: Option<isize>, out: &mut Vec<Effect>) {
        self.dirty = true;
        self.state.status = None;
        match msg {
            Msg::Filter(f) => self.show(f, service),
            Msg::Row(key) => {
                let mods = Mods { ctrl: held(0x11), shift: held(0x10), alt: false };
                self.click(key, mods, service, front);
            }
            Msg::On(key, act) => {
                let row = self.state.rows.iter().find(|r| r.key == key).cloned();
                let entry =
                    |r: &view::Row| spots(r.place).next().and_then(|(w, id)| service.lists().get(w).get(id).cloned());
                if let Some((row, entry)) = row.and_then(|r| entry(&r).map(|e| (r, e))) {
                    let entry = Entry { pinned: row.pinned, ..entry };
                    self.state.status = act_on(act, &[row.place], Some(&entry), service);
                }
            }
            Msg::Act(act) => self.act(act, service, front),
            Msg::AskClear => self.state.confirm = true,
            Msg::CancelClear => self.state.confirm = false,
            Msg::Clear => {
                self.state.confirm = false;
                service.clear(if self.state.clears_shelf() { Which::Shelf } else { Which::History });
            }
            Msg::KeepOpen => self.state.keep_open = !self.state.keep_open,
            Msg::Settings => {
                out.push(Effect::Settings);
                self.closed = true;
            }
            Msg::TurnOn => out.push(Effect::TurnOn),
            Msg::DeleteStored => service.wipe(Which::History),
            Msg::OpenLink(address) => self.open_link(&address),
            Msg::CopyText(text) => self.copy_text(&text),
            Msg::CopySelection => {
                let text = self.state.text.reader.selected().to_string();
                self.copy_text(&text);
            }
            Msg::SelectText => {
                self.state.text.reader.select_all();
                self.state.text.active = true;
            }
        }
    }

    /// Copies a piece of a text, as any program would: it becomes an entry of its own.
    fn copy_text(&mut self, text: &str) {
        #[cfg(test)]
        self.done.push(("copy", text.into()));
        match echo_platform::screen::set_clipboard_text(text) {
            Ok(()) => self.state.status = Some(tr("Copied").into()),
            Err(e) => warn!("clipboard text: {e}"),
        }
    }

    /// The window stays; it closes by itself when the browser takes the focus, unless it is kept open.
    pub(super) fn open_link(&mut self, address: &str) {
        if !links::openable(address) {
            return;
        }
        #[cfg(test)]
        self.done.push(("open", address.into()));
        if launcher::open(address, "", None, false).is_err() {
            self.state.status = Some(tr("Could not open it").into());
        }
    }

    /// The menu of the row at `at`, or of the current one when a key asked for it.
    fn open_menu(&mut self, at: Option<Point>, service: &Service) {
        self.stops = None;
        if let Some(at) = at.filter(|at| self.state.text.contains(*at) && !self.state.confirm) {
            self.state.text_menu = Some(self.state.text.link_at(at));
            self.state.menu = Some((at, MenuState::default()));
            self.dirty = true;
            return;
        }
        self.state.text_menu = None;
        let row = |key| Some(Msg::Row(key));
        let hit = match at {
            Some(at) => {
                self.state.menu = None;
                // What lies under the pointer without the menu.
                let hits = self.session.frame().hits.iter().rev();
                hits.filter(|h| h.contains(at)).find_map(|h| match h.action {
                    Some(Msg::Row(key)) => Some((key, at)),
                    _ => None,
                })
            }
            None => self.state.selection.current.and_then(|key| {
                let hit = self.session.frame().hits.iter().find(|h| h.action == row(key))?;
                Some((key, Point::new(hit.rect.x + 80.0, hit.rect.y + 40.0)))
            }),
        };
        self.dirty = true;
        let Some((key, at)) = hit.filter(|_| !self.state.confirm) else { return };
        if !self.state.selection.has(key) {
            self.state.selection.only(key);
            self.refresh(service);
        }
        let by_key = self.pointer.is_none_or(|p| p != at);
        self.state.menu = Some((at, MenuState { highlight: by_key.then_some(0), ..Default::default() }));
    }

    /// Ctrl+C is about the selected piece of the text, unless the search was used since and has
    /// a selection of its own.
    fn copies_text(&self) -> bool {
        let text = &self.state.text;
        !text.reader.selection().is_empty() && (text.active || self.state.query.selection().is_empty())
    }

    /// The button went up or down: a selection goes on outside the window too.
    fn capture(&mut self, was_held: bool) {
        let held = self.state.text.is_held();
        if held == was_held {
            return;
        }
        let outside = self.pointer.filter(|p| !self.state.lay().card.is_some_and(|c| c.contains(*p)));
        self.let_go = outside.filter(|_| !held);
        if echo_platform::quiet::quiet() {
            return;
        }
        // SAFETY: our own window on its thread.
        unsafe {
            if held {
                SetCapture(self.hwnd);
            } else {
                let _ = ReleaseCapture();
            }
        }
    }

    /// Keys that belong to the list wherever the focus is. `true` when the key was used.
    pub(super) fn key(&mut self, k: KeyPress, service: &Service, front: Option<isize>, out: &mut Vec<Effect>) -> bool {
        let ctrl = k.mods.ctrl && !k.mods.alt;
        let focus = self.session.interaction.focus();
        let on_row = focus.and_then(|f| {
            self.session.frame().hits.iter().find(|h| h.id == f).and_then(|h| match h.action {
                Some(Msg::Row(key)) => Some(key),
                _ => None,
            })
        });
        let at_list = focus.is_none() || focus == self.field || on_row.is_some();
        let act = match k.key {
            Key::Tab if ctrl => {
                self.message(Msg::Filter(self.state.filter.next(k.mods.shift)), service, front, out);
                return true;
            }
            Key::Escape if !self.state.text.reader.selection().is_empty() => {
                self.state.text.reader.clear();
                self.dirty = true;
                return true;
            }
            Key::Escape => {
                self.closed = true;
                return true;
            }
            Key::Char('C') if ctrl && self.copies_text() => {
                self.message(Msg::CopySelection, service, front, out);
                return true;
            }
            Key::Char('A') if ctrl && self.state.text.active => {
                self.message(Msg::SelectText, service, front, out);
                return true;
            }
            Key::Left | Key::Right if !at_list || ctrl || !self.state.grid() => return false,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Left | Key::Right => {
                if let Some(to) = self.state.step(k.key) {
                    let shown = self.state.shown();
                    if k.mods.shift {
                        self.state.selection.extend(shown[to], &shown);
                    } else {
                        self.state.selection.only(shown[to]);
                    }
                    self.state.arrowed = true;
                    self.state.status = None;
                    self.focus_field();
                    self.refresh(service);
                    self.reveal(service);
                }
                return true;
            }
            Key::Enter if at_list => {
                if let Some(key) = on_row {
                    self.state.selection.only(key);
                    self.refresh(service);
                }
                if ctrl {
                    Act::PastePlain
                } else {
                    Act::Paste
                }
            }
            Key::Delete if k.mods.shift && at_list => Act::Delete,
            Key::Char('P') if ctrl => Act::Pin,
            Key::Char('C') if ctrl && self.state.query.selection().is_empty() => Act::Copy,
            Key::Char('A') if ctrl && self.state.query.text().is_empty() => {
                self.choose_all(service);
                return true;
            }
            _ => return false,
        };
        self.message(Msg::Act(act), service, front, out);
        true
    }

    /// `front` is the window the user came from.
    pub fn update(
        &mut self,
        gfx: &Gfx,
        theme: &Theme,
        service: &Service,
        front: Option<isize>,
        remove_after: bool,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        if let Some(end) = self.dragging.get().then(drag_host::take_end).flatten() {
            self.drag_ended(end, service, remove_after);
        }
        if self.state.drop_over != self.over.get() {
            self.state.drop_over = self.over.get();
            self.dirty = true;
        }
        for event in spotlight::take_events(self.hwnd) {
            if self.closed {
                break;
            }
            match event {
                WindowEvent::Close => self.closed |= !self.state.keep_open && !self.dragging.get(),
                WindowEvent::Select(point) => {
                    let at = Point::new(point.x / self.scale, point.y / self.scale);
                    let hit = self.session.frame().hit_test(at).and_then(|h| h.action.clone());
                    if let Some(Msg::Row(key)) = hit {
                        self.state.selection.only(key);
                        self.state.arrowed = true;
                        self.refresh(service);
                    }
                }
                WindowEvent::Blur => {
                    self.blur.left();
                    if self.state.text.is_held() {
                        self.release();
                    }
                }
                // A selection has the mouse until the button goes up.
                WindowEvent::Leave if self.state.text.is_held() => {}
                WindowEvent::Leave => {
                    (self.trail, self.stops) = (None, None);
                    self.pointer = None;
                    self.pressing = false;
                    self.dirty = true;
                }
                WindowEvent::Menu(at) => {
                    let at = at.map(|p| Point::new(p.x / self.scale, p.y / self.scale));
                    self.pointer = at.or(self.pointer);
                    self.open_menu(at, service);
                    // The next key belongs to the menu.
                    self.input(gfx, theme, Input::default().with_pointer(self.pointer), service, front, &mut out);
                }
                WindowEvent::Input(mut input) => {
                    let (down, up) = (input.pressed(Button::Left), input.released(Button::Left));
                    self.pressing = down || self.pressing && !up;
                    if down {
                        input.mods = Mods { ctrl: held(0x11), shift: held(0x10), alt: false };
                        self.stops = None;
                    }
                    let was_held = self.state.text.is_held();
                    if let Some(p) = input.pointer.filter(|_| !down && !up) {
                        self.hover(p, service);
                    }
                    if let Some(p) = &mut input.pointer {
                        p.x /= self.scale;
                        p.y /= self.scale;
                        self.pointer = Some(*p);
                    } else {
                        input.pointer = self.pointer;
                    }
                    if !input.keys.is_empty() || input.wheel.y != 0.0 {
                        self.stops = None;
                    }
                    // Two clicks with a key or the wheel between them are not a double click.
                    self.clicked = self.clicked.take().filter(|_| input.keys.is_empty() && input.wheel.y == 0.0);
                    // A menu or a question has the keyboard and the wheel to itself.
                    if self.state.menu.is_some() || self.state.confirm {
                        self.input(gfx, theme, input, service, front, &mut out);
                        continue;
                    }
                    let composing = self.state.query.composition_cursor().is_some();
                    if let Some(k) = input.keys.first().copied().filter(|_| !composing) {
                        if self.key(k, service, front, &mut out) {
                            continue;
                        }
                    }
                    let on_text = self.pointer.is_some_and(|p| self.state.text.contains(p));
                    if input.wheel.y != 0.0 && on_text && self.state.text.wheel(input.wheel.y) {
                        self.dirty = true;
                    } else if input.wheel.y != 0.0 {
                        let to = self.state.offset - input.wheel.y * self.state.line_h().min(110.0);
                        self.state.offset = to.clamp(0.0, self.state.max_offset());
                        self.dirty = true;
                        self.ask_pictures(service);
                    }
                    self.input(gfx, theme, input, service, front, &mut out);
                    self.capture(was_held);
                }
            }
        }
        if self.stops.is_some_and(|at| at <= Instant::now()) {
            self.stops = None;
            if let Some(at) = self.pointer {
                self.choose_at(at, service);
            }
        }
        self.dirty |= self.state.text.is_pulled();
        let id = info::foreground();
        let front = match () {
            () if self.in_front() => Front::Here,
            () if info::is_language_picker(id) => Front::Picker,
            () if id == 0 => Front::Ours,
            () => Front::Other,
        };
        self.follow_focus(front, self.born.elapsed());
        if self.refreshed.elapsed() >= MINUTE {
            self.refresh(service);
        }
        let now = self.born.elapsed().as_millis() as u64;
        self.dirty |= self.session.tooltip.next_deadline().is_some_and(|at| at <= now);
        if !self.closed && (self.dirty || self.surface.as_ref().is_some_and(|s| s.is_stale(gfx))) {
            let still = Input::default().with_pointer(self.pointer);
            self.input(gfx, theme, still, service, None, &mut out);
        }
        out
    }

    fn input(
        &mut self,
        gfx: &Gfx,
        theme: &Theme,
        input: Input,
        service: &Service,
        front: Option<isize>,
        out: &mut Vec<Effect>,
    ) {
        let before = self.state.query.text().to_owned();
        let events = match self.paint(gfx, theme, input) {
            Ok(events) => events,
            Err(e) => return warn!("clipboard input: {e}"),
        };
        if before != self.state.query.text() {
            self.clicked = None;
            // A new search starts at its first hit.
            self.start(service);
        }
        if let Some(msg) = self.state.picked.take() {
            self.message(msg, service, front, out);
        }
        for event in events {
            match event {
                echo_ui::Event::Click { action: Some(msg), .. } => self.message(msg, service, front, out),
                echo_ui::Event::DragStart { id, .. } if !self.dragging.get() => {
                    let action = self.session.frame().hits.iter().find(|h| h.id == id).and_then(|h| h.action.clone());
                    let Some(Msg::Row(key)) = action else { continue };
                    let with = self.state.selection.has(key);
                    let rows = self.state.rows.iter().filter(|r| {
                        if with {
                            self.state.selection.has(r.key)
                        } else {
                            r.key == key
                        }
                    });
                    self.dragged = rows.map(|r| r.place).collect();
                    let from = self.dragged.iter().filter_map(|p| spots(*p).next()).collect();
                    service.deliver(from, false, To::Drag);
                }
                _ => {}
            }
        }
    }

    #[cfg(test)]
    pub fn window(&self) -> HWND {
        self.hwnd
    }

    #[cfg(test)]
    pub fn focus(&mut self, id: WidgetId) {
        self.session.focus(id);
    }

    #[cfg(test)]
    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub(super) fn tree(&self) -> echo_ui::A11yTree {
        let current = self.state.selection.current.filter(|_| self.state.arrowed);
        let row = current.and_then(|id| self.session.frame().hits.iter().find(|h| h.action == Some(Msg::Row(id))));
        let focus = row.map(|h| h.id).or(self.session.interaction.focus());
        echo_ui::A11yTree::build(self.session.frame(), focus, tr("Clipboard and shelf"))
    }

    fn paint(&mut self, gfx: &Gfx, theme: &Theme, input: Input) -> Result<Vec<echo_ui::Event<Msg>>> {
        self.dirty = false;
        let theme = &view::theme(theme);
        let input = input.at_time(self.born.elapsed().as_millis() as u64);
        let events = self.session.step(&input);
        let mut canvas = MeasuredCanvas::new(gfx);
        let Point { x: w, y: h } = self.state.size;
        let bounds = Rect::new(0.0, 0.0, w, h);
        let mut field = echo_ui::FieldResponse::default();
        let had_menu = self.state.menu.is_some();
        self.session.paint(&mut canvas, theme, self.scale, &input, &events, bounds, |ui| {
            view::backdrop(ui, bounds);
            field = view::view(ui, &mut self.state);
        });
        self.dirty |= had_menu && self.state.menu.is_none();
        if let (Some((_, text)), Some(at)) = (self.session.tooltip.visible(), input.pointer) {
            paint_tooltip(&mut canvas, theme, at, (w, h), text);
        }
        self.field = field.response.id;
        let text = &self.state.text;
        let over = input.pointer.filter(|p| text.is_held() || text.contains(*p));
        let cursor = over.map(|p| self.session.frame().hit_test(p).map_or(Cursor::IBeam, |h| h.cursor));
        spotlight::set_cursor(self.hwnd, cursor.unwrap_or_default());
        if let Some(text) = field.copied.filter(|_| std::env::var_os("ECHO_TEST").is_none()) {
            let _ = echo_platform::screen::set_clipboard_text(&text);
        }
        self.place_ime(field.caret_rect);
        let how = crate::shell::uia::Behaviour { select_rows: true, ..Default::default() };
        crate::shell::uia::publish_tree(self.hwnd, self.tree(), self.scale, how);
        let size = echo_gfx::metrics::surface_px(w, h, self.scale);
        let fresh = self.surface.as_ref().is_some_and(|s| s.size_px() == size && !s.is_stale(gfx));
        let recorded = canvas.rec.ops;
        if fresh && recorded == self.ops {
            return Ok(events);
        }
        self.ops = recorded;
        if !fresh {
            self.surface = Some(Surface::new(gfx, w, h, self.scale)?);
        }
        let Some(surface) = &mut self.surface else { return Ok(events) };
        let (images, ops) = (self.state.images.clone(), self.ops.clone());
        surface.paint(gfx, move |p| {
            p.clear();
            let mut c = PainterCanvas::new(p).with_images(&images);
            replay(&ops, &mut c);
            c.error.map_or(Ok(()), Err)
        })?;
        if !fresh {
            let children = self.target.root().Children()?;
            children.RemoveAll()?;
            let visual = gfx.compositor().CreateSpriteVisual()?;
            visual.SetBrush(&surface.brush(gfx)?)?;
            visual.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
            children.InsertAtTop(&visual)?;
        }
        Ok(events)
    }

    fn place_ime(&self, caret: Rect) {
        let form = CANDIDATEFORM {
            dwStyle: CFS_CANDIDATEPOS,
            ptCurrentPos: POINT { x: (caret.x * self.scale) as i32, y: (caret.bottom() * self.scale) as i32 },
            ..Default::default()
        };
        // SAFETY: client pixels of our own window; the borrowed context is released here.
        unsafe {
            let context = ImmGetContext(self.hwnd);
            if !context.0.is_null() {
                let _ = ImmSetCandidateWindow(context, &form);
                let _ = ImmReleaseContext(self.hwnd, context);
            }
        }
    }
}

impl Drop for Popup {
    fn drop(&mut self) {
        // The target must go before its window.
        self.drop = None;
        self.state.images = HashMap::new();
        // SAFETY: our own window, on its thread.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        let _ = spotlight::take_events(self.hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_popup_stays_whole_on_the_screen_next_to_its_button() {
        let work = PxRect::new(0, 0, 1920, 1032);
        let size = (760, 560);
        assert_eq!(place(work, size, 8, None), (580, 157));
        // A button on the bar at the bottom, near the right end.
        let button = PxRect::new(1880, 1040, 1910, 1076);
        assert_eq!(place(work, size, 8, Some((button, Dock::Bottom))), (1160, 472));
        let top = PxRect::new(900, 4, 940, 40);
        assert_eq!(place(PxRect::new(0, 44, 1920, 1080), size, 8, Some((top, Dock::Top))), (540, 48));
        let left = PxRect::new(4, 500, 40, 540);
        assert_eq!(place(PxRect::new(44, 0, 1920, 1080), size, 8, Some((left, Dock::Left))), (48, 240));
        // A screen smaller than the popup: its top left corner is what counts.
        assert_eq!(place(PxRect::new(0, 0, 700, 500), size, 8, None), (0, 0));
    }
}
