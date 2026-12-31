//! Clipboard history and the shelf in the app: the service behind them and the window that shows both.

pub mod choice;
mod drag_host;
pub mod flight;
pub mod pill;
pub mod popup;
pub mod render;
mod text;
pub mod view;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use echo_core::{
    clip::{
        card::{Arrival, Cards, Facts, Show, What},
        intro, keep_ms, Filter, Kind,
    },
    i18n::tr,
    screen_side::{Dock, Rect},
    settings::Settings,
};
use echo_gfx::{windows::Win32::Foundation::HWND, Gfx};
use echo_platform::{
    clip::{
        drag::DragEnd,
        drop::{self, Over, PinDrop, ShelfTarget},
        listen::now_ms,
        paste::{self, Outcome},
        service::{has_data, Dropped, To, Use},
        store::Dpapi,
        Reply, Service, Spot, Which,
    },
    launcher, monitors, uiloop, warn,
};
use echo_ui::Theme;

use pill::{BarCard, CardMsg};
pub use popup::Effect;
use popup::Popup;
use view::State;

use super::view::BarData;

pub struct Clip {
    dir: PathBuf,
    /// Started when the history is on, when there is something kept, or at the first use.
    service: Option<(Service, Dropped)>,
    popup: Option<Popup>,
    /// The window a paste goes to.
    front: Option<isize>,
    /// Windows of Echo that are being typed into: a paste may go there as well.
    pub fields: Vec<isize>,
    on: bool,
    keep: i64,
    remove_after: bool,
    /// For the first time the window opens.
    hint: Option<String>,
    copied: bool,
    effects: Vec<Effect>,
    released: bool,
    show: Show,
    /// When the card on the pill comes and goes; `BarData` has what it shows.
    cards: Cards,
    waiting: Option<Arrived>,
    redraw: bool,
    /// It flies as soon as its picture is there.
    to_fly: bool,
    /// Pictures of the card get ids from here, each its own.
    next_image: u32,
    /// The pointer has rested on the card since; `None` once its preview was opened.
    hover: Option<Duration>,
    hovered: bool,
    /// The card is being dragged into another program.
    card_drag: Option<(Which, u64)>,
    /// That drag ended on our own bar.
    card_back: bool,
}

/// Something new, on its way to the pill.
#[derive(Clone, Copy)]
struct Arrived {
    which: Which,
    id: u64,
    screenshot: bool,
    edited: bool,
}

/// How long the pointer rests on the pill before the preview opens.
const PREVIEW_AFTER: Duration = Duration::from_millis(350);
/// Above every other picture of the bar.
const IMAGES: u32 = 0xC000_0000;

/// What the user hears when a paste did not happen by itself.
fn outcome_text(outcome: Outcome) -> Option<&'static str> {
    match outcome {
        Outcome::Pasted | Outcome::Copied => None,
        Outcome::Elevated => Some(tr("This program runs as administrator. It is on the clipboard: press Ctrl+V")),
        Outcome::NotInFront => Some(tr("It is on the clipboard: press Ctrl+V where you need it")),
        Outcome::Busy => Some(tr("Another program is using the clipboard. Try again")),
    }
}

impl Clip {
    pub fn new(dir: &Path, settings: &Settings) -> Clip {
        let mut clip = Clip {
            dir: dir.to_path_buf(),
            service: None,
            popup: None,
            front: None,
            fields: Vec::new(),
            on: false,
            keep: 0,
            remove_after: false,
            hint: None,
            copied: false,
            effects: Vec::new(),
            released: false,
            show: Show::All,
            cards: Cards::default(),
            waiting: None,
            redraw: false,
            to_fly: false,
            next_image: IMAGES,
            hover: None,
            hovered: false,
            card_drag: None,
            card_back: false,
        };
        clip.apply(settings);
        clip
    }

    fn service(&mut self) -> &mut (Service, Dropped) {
        let (on, keep, dir) = (self.on, self.keep, &self.dir);
        self.service.get_or_insert_with(|| {
            let wake = || uiloop::post(uiloop::Event::WorkerReady);
            let (mut service, dropped) = Service::start(dir, Arc::new(Dpapi), wake);
            service.configure(on, keep);
            (service, dropped)
        })
    }

    pub fn apply(&mut self, settings: &Settings) {
        let (on, keep) = (settings.clipboard_history_enabled, keep_ms(&settings.clipboard_history_keep));
        self.show = if on { Show::parse(&settings.clipboard_pill) } else { Show::Off };
        self.remove_after = settings.shelf_remove_after_drag;
        self.hint = intro::hints(settings).then(|| view::hint_text(&settings.clipboard_history_keep));
        if (on, keep) != (self.on, self.keep) {
            (self.on, self.keep) = (on, keep);
            if let Some((service, _)) = &mut self.service {
                service.configure(on, keep);
            }
            if let Some((popup, (service, _))) = self.popup.as_mut().zip(self.service.as_ref()) {
                // The worker switches a moment later and says so.
                popup.refresh(service);
            }
        }
        if self.service.is_none() && (on || has_data(&self.dir)) {
            self.service();
        }
    }

    /// Something was copied into the history since the start.
    pub fn copied(&self) -> bool {
        self.copied
    }

    pub fn is_open(&self) -> bool {
        self.popup.is_some()
    }

    /// Other colours or language: the popup is drawn from scratch the next time.
    pub fn close(&mut self) {
        self.released |= self.popup.take().is_some();
    }

    /// Closes it as the user does: the window they came from has the keyboard again.
    fn leave(&mut self) {
        if let (Some(front), true) = (self.front, self.popup.as_ref().is_some_and(Popup::in_front)) {
            echo_platform::focus::give_back(front);
        }
        self.close();
    }

    /// A press on the bar, which takes no focus and so would not close the popup.
    pub fn bar_pressed(&mut self) {
        if self.popup.as_ref().is_some_and(|p| !p.state.keep_open && !p.is_dragging()) {
            self.leave();
        }
    }

    /// The front window changed.
    pub fn front_changed(&mut self) {
        self.front = paste::paste_target(&self.fields).or(self.front);
    }

    /// The clock was set or the computer woke up.
    pub fn check_expiry(&self) {
        if let Some((service, _)) = &self.service {
            service.check_expiry();
        }
    }

    pub fn shelf_count(&self) -> usize {
        self.service.as_ref().map_or(0, |(s, _)| s.lists().shelf.entries.len())
    }

    /// Opens the window on everything, or on the shelf's things. Asked for again it closes: Win+V
    /// whatever is shown, the shelf's button only when the shelf is.
    pub fn toggle(&mut self, gfx: &Gfx, theme: &Theme, shelf: bool, anchor: Option<(Rect, Dock)>) {
        if let Some(popup) = &mut self.popup {
            match &self.service {
                Some((service, _)) if shelf && popup.state.filter != Filter::Shelf => {
                    popup.show(Filter::Shelf, service)
                }
                _ => self.leave(),
            }
            return;
        }
        self.front_changed();
        let at = anchor.map(|(r, _)| ((r.left + r.right) / 2, (r.top + r.bottom) / 2));
        let Some(monitor) = monitor(at) else { return };
        let on = self.on;
        let hint = self.hint.clone().filter(|_| !shelf);
        let hinted = hint.is_some();
        let (service, dropped) = self.service();
        let filter = if shelf { Filter::Shelf } else { Filter::All };
        let mut state = State { filter, hint, ..Default::default() };
        // The first picture of the window is already the right one.
        state.refresh(&service.lists(), now_ms());
        state.on = on;
        match Popup::open(gfx, theme, &monitor, anchor, state, Some(dropped.clone())) {
            Ok(mut popup) => {
                service.check_expiry();
                service.check_files(dropped);
                popup.show(filter, service);
                self.popup = Some(popup);
                if hinted {
                    self.hint = None;
                    self.effects.push(Effect::Hinted);
                }
            }
            Err(e) => warn!("clipboard popup: {e}"),
        }
    }

    /// Lets a window of the bar take drops on its pill and its shelf button.
    pub fn bar_drop(&mut self, window: isize) -> Option<BarDrop> {
        let dropped = self.service().1.clone();
        let state = Rc::new(DropState::default());
        let on = state.clone();
        let on_pin = state.clone();
        drop::register_bar(
            HWND(window as *mut _),
            dropped,
            Box::new(move |over| on.hear(over)),
            Box::new(move |pin| on_pin.hear_pin(pin)),
        )
        .map_err(|e| warn!("bar drop target: {e}"))
        .ok()
        .map(|target| BarDrop { _target: target, state })
    }

    /// Uses only the already filtered history; never starts the service or reads the clipboard.
    pub fn hub_notes(&self) -> Vec<String> {
        self.service.as_ref().map_or_else(Vec::new, |(service, _)| {
            let lists = service.lists();
            echo_core::hub::clipboard_notes(&lists.history.entries)
        })
    }

    /// What the bar shows; `over` is a drag above it.
    pub fn bar(&self, over: Option<bool>) -> BarClip {
        let open = self.popup.as_ref().map(|p| p.state.filter == Filter::Shelf);
        BarClip { shelf: self.shelf_count(), open, over }
    }

    /// Entries of the history were dropped on the bar.
    pub fn shelve_dragged(&mut self) {
        if let Some((which, id)) = self.card_drag {
            self.card_back = true;
            if let (Which::History, Some((service, _))) = (which, &self.service) {
                service.shelve(vec![id]);
            }
            return;
        }
        let Some(popup) = &mut self.popup else { return };
        popup.came_back = true;
        let ids = popup.dragged().iter().filter(|p| p.shelf.is_none()).filter_map(|p| p.history).collect();
        if let Some((service, _)) = &self.service {
            service.shelve(ids);
        }
    }

    /// Everything stored goes; the settings page asks first.
    pub fn wipe_history(&mut self) {
        self.service().0.wipe(Which::History);
    }

    fn say(&mut self, text: &str) {
        match &mut self.popup {
            Some(popup) => {
                popup.state.status = Some(text.into());
                popup.dirty = true;
            }
            None => self.effects.push(Effect::Notice(text.into())),
        }
    }

    fn reply(&mut self, reply: Reply) {
        let service = self.service.as_ref().map(|(s, _)| s);
        if let (Some(_), Some((service, dropped)), Reply::Copied { .. } | Reply::Shelved(_)) =
            (&self.popup, &self.service, &reply)
        {
            service.check_files(dropped);
        }
        match (reply, &mut self.popup) {
            (Reply::Changed, Some(popup)) => {
                if let Some(service) = service {
                    popup.refresh(service);
                }
            }
            (Reply::Thumb(which, id, bmp), Some(popup)) => popup.picture((which, id), false, bmp),
            (Reply::Large(which, id, bmp), Some(popup)) => popup.picture((which, id), true, bmp),
            (Reply::Checked { missing, sizes }, Some(popup)) => {
                popup.state.missing = missing.into_iter().collect();
                popup.state.sizes = sizes.into_iter().collect();
                popup.dirty = true;
            }
            (Reply::Text(which, id, text), Some(popup)) => {
                let key = service.and_then(|s| s.lists().get(which).get(id).map(echo_core::clip::Entry::key));
                popup.dirty |= key.is_some_and(|key| popup.state.text.reader.complete(key, text));
            }
            (Reply::Drag(formats), Some(popup)) if self.card_drag.is_none() => popup.start_drag(formats),
            (Reply::Drag(formats), _) => {
                self.card_drag = self.card_drag.filter(|_| drag_host::start(formats));
            }
            (Reply::Copied { id, screenshot, edited }, _) => {
                self.copied = true;
                self.waiting = Some(Arrived { which: Which::History, id, screenshot, edited });
            }
            (Reply::Shelved(id), None) => {
                self.waiting = Some(Arrived { which: Which::Shelf, id, screenshot: false, edited: false });
            }
            (Reply::Files(paths, Use::Attach), _) => {
                self.close();
                self.effects.push(Effect::Attach(self.keep_files(paths)));
            }
            (Reply::Files(paths, for_what), _) => {
                // What is drawn on a picture must outlive the next start.
                let paths = if for_what == Use::Edit { self.keep_files(paths) } else { paths };
                for path in paths {
                    let path = path.to_string_lossy();
                    let opened = match for_what {
                        Use::Edit => launcher::edit(&path),
                        _ => launcher::open(&path, "", None, false),
                    };
                    if opened.is_err() {
                        self.say(tr("Could not open it"));
                    }
                }
            }
            (Reply::Delivered(Outcome::Copied), Some(_)) => self.say(tr("Copied")),
            (Reply::Delivered(outcome), _) => {
                if let Some(text) = outcome_text(outcome) {
                    self.say(text);
                }
            }
            (Reply::Gone, _) => {
                self.card_drag = None;
                self.say(tr("The file was moved or deleted"));
            }
            (Reply::ShelfFull, _) => self.say(tr("The shelf is full. Remove something first")),
            (Reply::ShelfDamaged, _) => self
                .say(tr("The shelf was damaged and starts empty. The old one is kept for 7 days in the Echo folder")),
            (Reply::ShelfLocked, _) => self.say(tr("The shelf cannot be read right now. Echo will try again")),
            (Reply::TooManyPins, _) => self.say(tr("Too many pinned entries. Unpin something first")),
            (Reply::DropFailed, _) => self.say(tr("This could not be put on the shelf")),
            (Reply::Shelved(_), Some(popup)) if popup.state.filter != Filter::Shelf => self.say(tr("On the shelf")),
            _ => {}
        }
    }

    /// Pictures and texts made for the chat or an editor move to where the chat keeps screenshots:
    /// the chat refers to its files for as long as the talk is kept.
    fn keep_files(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        let made = self.dir.join("drag-tmp");
        let own = self.dir.join("shelf");
        let keep = |path: PathBuf| {
            if !path.starts_with(&made) && !path.starts_with(&own) {
                return path;
            }
            let folder = self.dir.join("captures");
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let to = folder.join(format!("{}-{name}", now_ms()));
            let done = std::fs::create_dir_all(&folder).and_then(|()| std::fs::copy(&path, &to));
            done.map_or(path, |_| to)
        };
        paths.into_iter().map(keep).collect()
    }

    pub fn update(&mut self, gfx: &Gfx, theme: &Theme, data: &mut BarData) -> Vec<Effect> {
        if WIPE.swap(false, Ordering::Relaxed) {
            self.wipe_history();
        }
        let replies: Vec<Reply> =
            self.service.as_ref().map(|(s, _)| s.replies.try_iter().collect()).unwrap_or_default();
        for reply in replies {
            match &reply {
                Reply::Thumb(which, id, bmp) => self.card_picture(*which, *id, false, bmp, data),
                Reply::Large(which, id, bmp) => self.card_picture(*which, *id, true, bmp, data),
                _ => {}
            }
            self.reply(reply);
        }
        if let Some((popup, (service, _))) = self.popup.as_mut().zip(self.service.as_ref()) {
            self.effects.extend(popup.update(gfx, theme, service, self.front, self.remove_after));
            if popup.closed && !popup.is_dragging() {
                // The settings take the keyboard themselves.
                if self.effects.contains(&Effect::Settings) {
                    self.close()
                } else {
                    self.leave()
                }
            }
        }
        std::mem::take(&mut self.effects)
    }

    /// True once after the popup went.
    pub fn take_released(&mut self) -> bool {
        std::mem::take(&mut self.released)
    }
}

/// The part about the card on the pill.
impl Clip {
    /// Pictures of the card come from the worker while the popup, which has its own, is closed or open.
    fn card_picture(
        &mut self,
        which: Which,
        id: u64,
        large: bool,
        bmp: &echo_platform::icons::IconBitmap,
        data: &mut BarData,
    ) {
        let Some(card) = data.clip_card.as_mut().filter(|c| (c.which, c.entry.id) == (which, id)) else { return };
        self.next_image = self.next_image.wrapping_add(1).max(IMAGES);
        self.redraw = true;
        let image = echo_gfx::Image::from_pbgra(bmp.width, bmp.height, bmp.bgra.clone());
        let place = if large { &mut card.large } else { &mut card.thumb };
        let key = echo_ui::ImageId(self.next_image);
        data.images.insert(key, image.clone());
        if let Some((old, _)) = place.replace((key, image)) {
            data.images.remove(&old);
        }
    }

    /// Takes the card off the pill.
    pub fn end_card(&mut self, data: &mut BarData) -> bool {
        self.cards.end();
        self.hover = None;
        let Some(card) = data.clip_card.take() else { return false };
        for (id, _) in card.thumb.iter().chain(&card.large) {
            data.images.remove(id);
        }
        true
    }

    fn arrive(&mut self, new: Arrived, facts: Facts, now: Duration, data: &mut BarData) -> Arrival {
        let Some((service, _)) = &self.service else { return Arrival::Nothing };
        let Some(entry) = service.lists().get(new.which).get(new.id).cloned() else { return Arrival::Nothing };
        let what = What::of(entry.kind(), new.screenshot);
        let arrival = self.cards.arrive(
            new.which == Which::Shelf,
            new.id,
            what,
            new.edited,
            Facts { show: self.show, ..facts },
            now,
        );
        if arrival != Arrival::Nothing {
            if matches!(entry.kind(), Kind::Image | Kind::Files) {
                service.thumb(new.which, new.id);
                service.large(new.which, new.id, 480);
            }
            let cards = std::mem::take(&mut self.cards);
            self.end_card(data);
            self.cards = cards;
            data.clip_card = Some(BarCard::new(new.which, entry, what));
        }
        arrival
    }

    /// `Some` when the bar has something new to draw; what to fly, if anything, is in `data`.
    pub fn sync_card(&mut self, facts: Facts, on_card: bool, now: Duration, data: &mut BarData) -> CardNews {
        let mut news = CardNews::default();
        if facts.taken && data.clip_card.is_some() && self.card_drag.is_none() {
            news.changed = self.end_card(data);
        }
        if let Some(new) = self.waiting.take() {
            // The thumbnail comes a moment later; a picture waits for it.
            let arrival = self.arrive(new, facts, now, data);
            news.changed |= arrival != Arrival::Nothing;
            self.to_fly = arrival == Arrival::Fly;
        }
        if on_card != self.hovered {
            self.hovered = on_card;
            self.hover = on_card.then_some(now);
        }
        self.cards.hold(on_card || self.card_drag.is_some(), now);
        if self.cards.expire(now) {
            news.changed |= self.end_card(data);
        }
        if let Some(card) = data.clip_card.as_mut().filter(|c| !c.landed) {
            card.landed = self.cards.shown(now).is_some();
            news.changed |= card.landed;
        }
        news.changed |= std::mem::take(&mut self.redraw);
        let ready = data.clip_card.as_ref().is_some_and(|c| c.entry.kind() != Kind::Image || c.thumb.is_some());
        news.fly = self.to_fly && ready;
        self.to_fly &= !ready && data.clip_card.is_some();
        news.preview = self.hover.is_some_and(|at| now >= at + PREVIEW_AFTER) && self.card_drag.is_none();
        if news.preview {
            self.hover = None;
        }
        news
    }

    pub fn next_wake(&self, now: Duration) -> Option<Duration> {
        let hover = self.hover.map(|at| at + PREVIEW_AFTER);
        let card = [self.cards.next(now), hover].into_iter().flatten().min().map(|at| at.saturating_sub(now));
        let blur = self.popup.as_ref().and_then(Popup::next_wake);
        Some(card.into_iter().chain(blur).min()? + Duration::from_millis(5))
    }

    /// A click, a drag or a button of the card. True when the card is done with.
    pub fn card_message(&mut self, msg: CardMsg, data: &BarData) -> bool {
        let (Some(card), Some((service, _))) = (&data.clip_card, &self.service) else { return false };
        let which = card.which;
        match msg {
            CardMsg::Open => {}
            CardMsg::Drag => {
                self.card_drag = Some((which, card.entry.id));
                service.deliver(vec![(which, card.entry.id)], false, To::Drag);
                return false;
            }
            CardMsg::Act(act) => {
                if let Some(text) = popup::act_on(act, &[card.place()], Some(&card.entry), service) {
                    self.effects.push(Effect::Notice(text));
                }
            }
        }
        true
    }

    /// Opens the popup on the entry of the card.
    pub fn choose(&mut self, spot: Spot) {
        if let (Some(popup), Some((service, _))) = (&mut self.popup, &self.service) {
            popup.choose(spot, service);
        }
    }

    /// True once after the drag of the card ended.
    pub fn take_card_drag(&mut self) -> bool {
        let Some((which, id)) = self.card_drag else { return false };
        let Some(end) = drag_host::take_end() else { return false };
        self.card_drag = None;
        let back = std::mem::take(&mut self.card_back);
        if let (DragEnd::Taken, Which::Shelf, false, Some((service, _))) = (end, which, back, &self.service) {
            if self.remove_after {
                service.remove_dragged(which, vec![id]);
            }
        }
        true
    }
}

/// What changed about the card in this turn.
#[derive(Clone, Copy, Debug, Default)]
pub struct CardNews {
    pub changed: bool,
    pub fly: bool,
    /// The pointer rested on it long enough.
    pub preview: bool,
}

/// The monitor of a point, or of the window in front.
fn monitor(at: Option<(i32, i32)>) -> Option<monitors::Monitor> {
    let all = monitors::enumerate();
    let handle = monitors::handle_at(at);
    all.iter().find(|m| m.handle == handle).or_else(|| all.iter().find(|m| m.primary)).copied()
}

/// What the bar draws of the clipboard and the shelf.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarClip {
    /// How many entries lie on the shelf.
    pub shelf: usize,
    /// The window is open; it shows the shelf's things.
    pub open: Option<bool>,
    /// Something that the shelf takes is dragged over the bar; right on a place for it.
    pub over: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinDropFiles {
    pub x: i32,
    pub y: i32,
    pub files: Vec<PathBuf>,
}

#[derive(Default)]
struct DropState {
    spots: RefCell<Vec<Rect>>,
    pin_area: RefCell<Option<(Rect, Vec<Rect>)>>,
    pin_enter: RefCell<Option<Vec<PathBuf>>>,
    pin_over: Cell<Option<(i32, i32)>>,
    pin_left: Cell<bool>,
    pin_drop: RefCell<Option<PinDropFiles>>,
    over: Cell<Option<bool>>,
    own: Cell<bool>,
}

impl DropState {
    /// Runs on the UI thread, inside the drag of another program.
    fn hear(&self, over: Over) -> bool {
        let on_spot = |x: i32, y: i32| {
            self.spots.borrow().iter().any(|r| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y))
        };
        let (now, own) = match over {
            Over::At { x, y } => (Some(on_spot(x, y)), false),
            Over::Leave => (None, false),
            Over::Dropped { own, .. } => (None, own),
        };
        self.own.set(self.own.get() | own);
        if self.over.replace(now) != now || own {
            uiloop::post(uiloop::Event::WorkerReady);
        }
        now == Some(true)
    }

    fn hear_pin(&self, event: PinDrop) -> bool {
        let contains = |r: &Rect, x: i32, y: i32| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y);
        match event {
            PinDrop::Enter(files) => {
                if files.is_empty() {
                    return false;
                }
                *self.pin_enter.borrow_mut() = Some(files);
                self.pin_left.set(false);
                uiloop::post(uiloop::Event::WorkerReady);
                true
            }
            PinDrop::At { x, y } => {
                let ok =
                    self.pin_area.borrow().as_ref().is_some_and(|(bar, blocked)| {
                        contains(bar, x, y) && !blocked.iter().any(|r| contains(r, x, y))
                    });
                let next = ok.then_some((x, y));
                if self.pin_over.replace(next) != next {
                    uiloop::post(uiloop::Event::WorkerReady);
                }
                ok
            }
            PinDrop::Leave => {
                *self.pin_enter.borrow_mut() = None;
                self.pin_over.set(None);
                self.pin_left.set(true);
                uiloop::post(uiloop::Event::WorkerReady);
                false
            }
            PinDrop::Drop { x, y, files } => {
                *self.pin_enter.borrow_mut() = None;
                self.pin_over.set(None);
                if files.is_empty() {
                    self.pin_left.set(true);
                    uiloop::post(uiloop::Event::WorkerReady);
                    return false;
                }
                *self.pin_drop.borrow_mut() = Some(PinDropFiles { x, y, files });
                uiloop::post(uiloop::Event::WorkerReady);
                true
            }
        }
    }
}

/// The drop target of one bar.
pub struct BarDrop {
    _target: ShelfTarget,
    state: Rc<DropState>,
}

impl BarDrop {
    /// Where drops are taken, in screen pixels.
    pub fn set_spots(&self, spots: Vec<Rect>) {
        *self.state.spots.borrow_mut() = spots;
    }

    pub fn set_pin_area(&self, area: Option<(Rect, Vec<Rect>)>) {
        *self.state.pin_area.borrow_mut() = area;
    }

    pub fn over(&self) -> Option<bool> {
        self.state.over.get()
    }

    /// True once after something of our own popup was dropped here.
    pub fn take_own(&self) -> bool {
        self.state.own.take()
    }

    pub fn take_pin_enter(&self) -> Option<Vec<PathBuf>> {
        self.state.pin_enter.borrow_mut().take()
    }

    pub fn pin_over(&self) -> Option<(i32, i32)> {
        self.state.pin_over.get()
    }

    pub fn take_pin_left(&self) -> bool {
        self.state.pin_left.take()
    }

    pub fn take_pin_drop(&self) -> Option<PinDropFiles> {
        self.state.pin_drop.borrow_mut().take()
    }
}

static WIPE: AtomicBool = AtomicBool::new(false);

/// The settings page asked to delete the history.
pub fn request_wipe() {
    WIPE.store(true, Ordering::Relaxed);
    uiloop::post(uiloop::Event::WorkerReady);
}

/// Copies `text`; a secret one stays out of every clipboard history.
pub fn copy_text(text: &str, secret: bool) -> Result<(), echo_platform::screen::ScreenError> {
    if secret {
        echo_platform::screen::set_private_text(text)
    } else {
        echo_platform::screen::set_clipboard_text(text)
    }
}

#[cfg(test)]
mod tests;
