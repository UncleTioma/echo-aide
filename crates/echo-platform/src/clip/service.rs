//! Keeps both lists: one worker thread owns the files, the UI reads the lists and sends jobs.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use echo_core::clip::{self, card, Body, Entry, FileRef, Kind, List, New, Place, HISTORY, SHELF};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

use super::formats::{content, Content, Payload, Rich, Source};
use super::listen::{now_ms, Copied, Listener};
use super::paste::{self, Desktop, Outcome};
use super::store::{Crypt, Loaded, Part, Store};
use crate::icons::{wic, IconBitmap};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Which {
    History,
    Shelf,
}

/// An entry of one of the lists.
pub type Spot = (Which, u64);

/// Every copy of one thing, the history's first.
pub fn spots(place: Place) -> impl Iterator<Item = Spot> {
    let history = place.history.map(|id| (Which::History, id));
    history.into_iter().chain(place.shelf.map(|id| (Which::Shelf, id)))
}

/// Longest side of the picture in a row.
const THUMB_PX: u32 = 160;
/// How long files made for a drag stay: some programs read them after the drop.
const DRAG_KEEP: Duration = Duration::from_secs(600);
/// How long a damaged list lies aside, milliseconds.
const ASIDE_KEEP: i64 = 7 * 24 * 3_600_000;
/// Between attempts to read a list that another program keeps locked; doubled each time.
const LOCKED_AGAIN: Duration = Duration::from_secs(10);
const LOCKED_AGAIN_MAX: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Lists {
    pub history: List,
    pub shelf: List,
    pub on: bool,
    pub keep: i64,
}

impl Lists {
    pub fn get(&self, which: Which) -> &List {
        match which {
            Which::History => &self.history,
            Which::Shelf => &self.shelf,
        }
    }

    pub fn get_mut(&mut self, which: Which) -> &mut List {
        match which {
            Which::History => &mut self.history,
            Which::Shelf => &mut self.shelf,
        }
    }
}

/// Where chosen entries go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum To {
    Clipboard,
    Paste(Option<isize>),
    Drag,
    /// As files.
    Files(Use),
}

/// What becomes of files asked for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Use {
    Open,
    /// In the program that edits pictures.
    Edit,
    /// To the chat.
    Attach,
}

enum Job {
    Settings { on: bool, keep: i64 },
    Copied(Box<Copied>),
    Dropped { data: Box<dyn Source + Send>, files: Vec<FileRef>, source: String },
    Shelve(Vec<u64>),
    Pin(Place, bool),
    Remove { which: Which, ids: Vec<u64>, files_later: bool },
    Clear(Which),
    Wipe(Which),
    Expire,
    Thumb(Which, u64),
    Large(Which, u64, u32),
    Text(Which, u64),
    Deliver { spots: Vec<Spot>, plain: bool, to: To },
}

pub enum Reply {
    /// Entries came, went or changed.
    Changed,
    Thumb(Which, u64, IconBitmap),
    Large(Which, u64, IconBitmap),
    /// All of a text of which the lists have the beginning.
    Text(Which, u64, String),
    Delivered(Outcome),
    Drag(Vec<(u16, Vec<u8>)>),
    Files(Vec<PathBuf>, Use),
    /// Entries whose files are not there, and how large the files of the others are.
    Checked {
        missing: Vec<Spot>,
        sizes: Vec<(Spot, u64)>,
    },
    /// None of the files of what was asked for are there.
    Gone,
    ShelfFull,
    /// The shelf's list was damaged and lies aside.
    ShelfDamaged,
    /// The shelf's list cannot be read for now.
    ShelfLocked,
    TooManyPins,
    /// Dropped data that is too large to copy or that its program did not deliver.
    DropFailed,
    /// Something new in the history. `edited`: it took the place of its earlier version.
    Copied {
        id: u64,
        screenshot: bool,
        edited: bool,
    },
    /// Something was put on the shelf.
    Shelved(u64),
}

type Shared = Arc<Mutex<Lists>>;

fn lock(lists: &Shared) -> MutexGuard<'_, Lists> {
    lists.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sends an answer to the UI thread and wakes it.
#[derive(Clone)]
struct Answers {
    tx: Sender<Reply>,
    wake: fn(),
}

impl Answers {
    fn send(&self, reply: Reply) {
        let _ = self.tx.send(reply);
        (self.wake)();
    }
}

/// A list on disk that cannot be read yet: nothing is saved over it.
struct Locked {
    again: Instant,
    wait: Duration,
    /// What the user wanted deleted meanwhile; `true` is with the pinned ones.
    clear: Option<bool>,
}

struct Worker {
    lists: Shared,
    history: Store,
    shelf: Store,
    /// Of the history and of the shelf.
    locked: [Option<Locked>; 2],
    /// When something set aside is due to go, Unix milliseconds.
    aside: [Option<i64>; 2],
    drag_dir: PathBuf,
    answers: Answers,
    /// Files made for a drag, and folders of entries removed by one, oldest first.
    later: VecDeque<(Instant, PathBuf)>,
    /// Files the clipboard points at now.
    on_clipboard: Option<PathBuf>,
    made: u64,
}

fn local(ms: i64) -> (i32, u32, u32, u32, u32, u32) {
    // 1601 to 1970 in 100 ns steps.
    let ticks = (ms.max(0) as u64) * 10_000 + 116_444_736_000_000_000;
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: plain conversions between structs of this frame.
    unsafe {
        let _ = FileTimeToSystemTime(&time, &mut utc);
        if SystemTimeToTzSpecificLocalTime(None, &utc, &mut here).is_err() {
            here = utc;
        }
    }
    let n = u32::from;
    (i32::from(here.wYear), n(here.wMonth), n(here.wDay), n(here.wHour), n(here.wMinute), n(here.wSecond))
}

/// Hour and minute here, and whether it is the same day as `now`.
pub fn local_clock(ms: i64, now: i64) -> ((u32, u32, u32, u32), bool) {
    let (y, mo, d, h, mi, _) = local(ms);
    let (ny, nmo, nd, ..) = local(now);
    ((mo, d, h, mi), (y, mo, d) == (ny, nmo, nd))
}

fn picture_file(path: &str) -> bool {
    let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // A network path could hold this thread for a long time.
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "tif" | "tiff" | "ico")
        && !path.starts_with(r"\\")
}

struct Prepared {
    new: New,
    parts: Vec<(Part, Vec<u8>)>,
}

fn prepare(content: Content, source: String, at: i64) -> Prepared {
    let mut parts = Vec::new();
    let mut rich_too = false;
    let (body, hash) = match content {
        Content::Text { text, rich } => {
            let hash = clip::hash_of("text", text.as_bytes());
            let head = clip::head(&text);
            let more = head.len() < text.len();
            let body = Body::Text { text: head.to_string(), more };
            if more {
                parts.push((Part::Data, text.into_bytes()));
            }
            if !rich.is_empty() {
                rich_too = true;
                parts.push((Part::Rich, rich.to_bytes()));
            }
            (body, hash)
        }
        Content::Image { png, width, height, hash } => {
            let thumb = wic::decode_bytes(&png, THUMB_PX).ok();
            let thumb = thumb.and_then(|t| echo_gfx::encode_png(t.width, t.height, &t.bgra).ok());
            parts.push((Part::Data, png));
            parts.extend(thumb.map(|t| (Part::Thumb, t)));
            (Body::Image { width, height }, hash)
        }
        Content::Files(files) => {
            let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
            let hash = clip::hash_of("files", paths.join("\n").to_lowercase().as_bytes());
            (Body::Files(files), hash)
        }
    };
    let mut bytes: u64 = parts.iter().map(|(_, b)| b.len() as u64).sum();
    match &body {
        Body::Text { text, .. } => bytes += text.len() as u64,
        Body::Files(files) => {
            let owned = files.iter().filter(|f| f.owned);
            bytes += owned.filter_map(|f| std::fs::metadata(&f.path).ok()).map(|m| m.len()).sum::<u64>();
        }
        Body::Image { .. } => {}
    }
    Prepared { new: New { body, hash, at, source, bytes, rich: rich_too }, parts }
}

impl Worker {
    fn new(dir: &Path, crypt: Arc<dyn Crypt>, lists: Shared, answers: Answers) -> Worker {
        let drag_dir = dir.join("drag-tmp");
        // Left by the last run.
        let _ = std::fs::remove_dir_all(&drag_dir);
        let mut worker = Worker {
            history: Store::new(dir.join("clipboard"), crypt.clone()).expiring(),
            shelf: Store::new(dir.join("shelf"), crypt),
            locked: [None, None],
            aside: [None, None],
            lists,
            drag_dir,
            answers,
            later: VecDeque::new(),
            on_clipboard: None,
            made: 0,
        };
        for which in [Which::History, Which::Shelf] {
            let list = match worker.store(which).load() {
                Loaded::Ready(list) => list,
                Loaded::Damaged => {
                    if which == Which::Shelf {
                        worker.answers.send(Reply::ShelfDamaged);
                    }
                    List::default()
                }
                Loaded::Locked => {
                    crate::warn!("{which:?}: the list cannot be read now");
                    let again = Instant::now() + LOCKED_AGAIN;
                    worker.locked[which as usize] = Some(Locked { again, wait: LOCKED_AGAIN, clear: None });
                    if which == Which::Shelf {
                        worker.answers.send(Reply::ShelfLocked);
                    }
                    List::starting_at(now_ms() as u64)
                }
            };
            crate::info!("{which:?}: {} entries", list.entries.len());
            *lock(&worker.lists).get_mut(which) = list;
        }
        worker.answers.send(Reply::Changed);
        worker
    }

    /// Tries a locked list again. True when it is (or was) readable.
    fn unlock(&mut self, which: Which) -> bool {
        let Some(mut held) = self.locked[which as usize].take() else { return true };
        let mut list = match self.store(which).load() {
            Loaded::Ready(list) => list,
            Loaded::Damaged => {
                if which == Which::Shelf {
                    self.answers.send(Reply::ShelfDamaged);
                }
                List::default()
            }
            Loaded::Locked => {
                held.wait = (held.wait * 2).min(LOCKED_AGAIN_MAX);
                held.again = Instant::now() + held.wait;
                self.locked[which as usize] = Some(held);
                return false;
            }
        };
        let mut gone = match held.clear {
            Some(true) => std::mem::take(&mut list.entries),
            Some(false) => list.clear(&self.kept(which)),
            None => Vec::new(),
        };
        {
            let mut lists = lock(&self.lists);
            let newer = std::mem::take(lists.get_mut(which));
            gone.extend(list.absorb(newer, if which == Which::Shelf { &SHELF } else { &HISTORY }));
            *lists.get_mut(which) = list;
        }
        for entry in &gone {
            self.store(which).remove(entry);
        }
        self.save(which);
        self.expire();
        true
    }

    /// What "Clear" leaves in the history: it lies on the shelf too.
    fn kept(&self, which: Which) -> Vec<u128> {
        match which {
            Which::History => lock(&self.lists).shelf.entries.iter().map(|e| e.hash).collect(),
            Which::Shelf => Vec::new(),
        }
    }

    /// The user wants it gone: also what cannot be read now, as soon as it can.
    fn clear_later(&mut self, which: Which, all: bool) {
        self.store(which).drop_aside();
        if !self.unlock(which) {
            if let Some(held) = &mut self.locked[which as usize] {
                held.clear = Some(all || held.clear == Some(true));
            }
        }
    }

    fn store(&self, which: Which) -> &Store {
        match which {
            Which::History => &self.history,
            Which::Shelf => &self.shelf,
        }
    }

    fn save(&self, which: Which) {
        if self.locked[which as usize].is_some() {
            return self.answers.send(Reply::Changed);
        }
        let (plain, empty) = {
            let lists = lock(&self.lists);
            let list = lists.get(which);
            (list.to_bytes(), list.entries.is_empty())
        };
        // An empty shelf is saved as one: without its list the files beside it would count as lost.
        if empty && which == Which::History {
            self.store(which).forget();
        } else {
            self.store(which).save_bytes(&plain);
        }
        self.answers.send(Reply::Changed);
    }

    /// Takes entries off a list and their files off the disk.
    fn drop_entries(&mut self, which: Which, take: impl FnOnce(&mut List) -> Vec<Entry>, files_later: bool) -> bool {
        let gone = take(lock(&self.lists).get_mut(which));
        for entry in &gone {
            if files_later && self.keep_files_for_now(entry) {
                continue;
            }
            self.store(which).remove(entry);
        }
        if !gone.is_empty() {
            self.save(which);
        }
        !gone.is_empty()
    }

    /// The program that took the drag may still be reading our copies.
    fn keep_files_for_now(&mut self, entry: &Entry) -> bool {
        let Body::Files(files) = &entry.body else { return false };
        let Some(folder) = files.iter().find(|f| f.owned).and_then(|f| Path::new(&f.path).parent()) else {
            return false;
        };
        self.later.push_back((Instant::now(), folder.to_path_buf()));
        true
    }

    fn write_parts(&self, which: Which, id: u64, parts: &[(Part, Vec<u8>)]) -> bool {
        let store = self.store(which);
        let done = parts.iter().all(|(part, bytes)| store.put(id, *part, bytes));
        if !done {
            for (part, _) in parts {
                store.remove_part(id, *part);
            }
            crate::warn!("clipboard entry not saved");
        }
        done
    }

    /// Adds, or brings the same content to the top. The id, unless there was no room.
    fn add(&mut self, which: Which, prepared: Prepared) -> Option<u64> {
        let Prepared { new, parts } = prepared;
        let old = lock(&self.lists).get(which).by_hash(new.hash);
        if let Some(id) = old {
            self.store(which).remove_part(id, Part::Rich);
            let rich = parts.iter().filter(|(p, _)| matches!(p, Part::Rich)).cloned().collect::<Vec<_>>();
            let rich = !rich.is_empty() && self.write_parts(which, id, &rich);
            {
                let mut lists = lock(&self.lists);
                let list = lists.get_mut(which);
                list.bump(id, new.at, &new.source);
                if let Some(e) = list.entries.first_mut() {
                    e.rich = rich;
                }
            }
            self.save(which);
            return Some(id);
        }
        let id = {
            let mut lists = lock(&self.lists);
            let list = lists.get_mut(which);
            if which == Which::Shelf && list.room(new.bytes, &SHELF).is_err() {
                return None;
            }
            list.reserve_id()
        };
        if !self.write_parts(which, id, &parts) {
            return None;
        }
        let gone = match which {
            Which::History => lock(&self.lists).history.add(id, new, &HISTORY),
            Which::Shelf => {
                let _ = lock(&self.lists).shelf.put(id, new, &SHELF);
                Vec::new()
            }
        };
        for entry in &gone {
            self.store(which).remove(entry);
        }
        self.save(which);
        Some(id)
    }

    /// The newest entry, when `new` is that screenshot drawn upon in its editor.
    fn earlier_version(&self, new: &Prepared, key_at: i64) -> Option<u64> {
        let Body::Image { width, height } = new.new.body else { return None };
        let old = lock(&self.lists).history.entries.first().cloned()?;
        if old.hash == new.new.hash || !card::may_be_edited(&old, (width, height), &new.new.source, new.new.at, key_at)
        {
            return None;
        }
        let pixels = |png: &[u8]| wic::decode_bytes(png, THUMB_PX).ok().map(|b| b.bgra);
        let now = new.parts.iter().find(|(p, _)| matches!(p, Part::Thumb)).and_then(|(_, png)| pixels(png))?;
        let before = pixels(&self.history.get(old.id, Part::Thumb)?)?;
        card::alike(&before, &now).then_some(old.id)
    }

    fn shelve(&mut self, prepared: Prepared) {
        match self.add(Which::Shelf, prepared) {
            Some(id) => self.answers.send(Reply::Shelved(id)),
            None => self.answers.send(Reply::ShelfFull),
        }
    }

    /// What is pinned in the history is pinned on the shelf too.
    fn pin_copy(&self, hash: u128, on: bool) {
        let id = lock(&self.lists).shelf.by_hash(hash).filter(|_| on);
        if let Some(id) = id {
            lock(&self.lists).shelf.pin(id, true, &SHELF);
            self.save(Which::Shelf);
        }
    }

    fn full_text(&self, which: Which, entry: &Entry) -> Option<String> {
        match &entry.body {
            Body::Text { more: true, .. } => String::from_utf8(self.store(which).get(entry.id, Part::Data)?).ok(),
            Body::Text { text, .. } => Some(text.clone()),
            _ => None,
        }
    }

    /// The entry as it was copied, for the other list.
    fn content_of(&self, which: Which, entry: &Entry) -> Option<Content> {
        Some(match &entry.body {
            Body::Text { .. } => {
                let rich = entry.rich.then(|| self.store(which).get(entry.id, Part::Rich)).flatten();
                let rich = rich.and_then(|r| Rich::from_bytes(&r)).unwrap_or_default();
                Content::Text { text: self.full_text(which, entry)?, rich }
            }
            Body::Image { width, height } => Content::Image {
                png: self.store(which).get(entry.id, Part::Data)?,
                width: *width,
                height: *height,
                hash: entry.hash,
            },
            Body::Files(files) => Content::Files(files.clone()),
        })
    }

    fn entries(&self, spots: &[Spot]) -> Vec<(Which, Entry)> {
        let lists = lock(&self.lists);
        spots.iter().filter_map(|(which, id)| Some((*which, lists.get(*which).get(*id)?.clone()))).collect()
    }

    /// A new folder for files that another program is about to read.
    fn folder(&mut self) -> Option<PathBuf> {
        self.made += 1;
        let dir = self.drag_dir.join(self.made.to_string());
        std::fs::create_dir_all(&dir).ok()?;
        Some(dir)
    }

    /// Pictures and texts written out, files by their own paths; missing files are left out.
    fn as_files(&mut self, entries: &[(Which, Entry)], dir: &mut Option<PathBuf>) -> Vec<String> {
        let mut out = Vec::new();
        for (which, entry) in entries {
            if let Body::Files(files) = &entry.body {
                out.extend(files.iter().map(|f| f.path.clone()).filter(|p| Path::new(p).exists()));
                continue;
            }
            let bytes = match self.content_of(*which, entry) {
                Some(Content::Image { png, .. }) => png,
                // Notepad and others tell UTF-8 by the mark.
                Some(Content::Text { text, .. }) => ["\u{feff}", &text].concat().into_bytes(),
                _ => continue,
            };
            if dir.is_none() {
                *dir = self.folder();
            }
            let Some(dir) = dir else { continue };
            let name = entry.file_name(local(entry.at));
            let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, "txt"));
            let free = (1..).map(|n| if n == 1 { name.clone() } else { format!("{stem} ({n}).{ext}") });
            let Some(path) = free.map(|n| dir.join(n)).find(|p| !p.exists()) else { continue };
            if std::fs::write(&path, bytes).is_ok() {
                out.push(path.to_string_lossy().into());
            }
        }
        out
    }

    fn payload(&mut self, entries: &[(Which, Entry)], plain: bool, to: To, dir: &mut Option<PathBuf>) -> Payload {
        // Our own drop spots take back what is not on the shelf yet.
        let from = if entries.iter().all(|(which, _)| *which == Which::Shelf) { b's' } else { b'h' };
        let mut out = Payload { from, ..Default::default() };
        let texts = entries.iter().all(|(_, e)| matches!(e.body, Body::Text { .. }));
        match entries {
            [(which, one)] if texts => {
                if let Some(Content::Text { text, rich }) = self.content_of(*which, one) {
                    out.text = Some(text);
                    out.rich = if plain { Rich::default() } else { rich };
                }
            }
            [(_, Entry { body: Body::Files(files), .. })] if plain => {
                out.text = Some(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>().join("\r\n"));
            }
            [(which, one)] if one.kind() == Kind::Image => {
                if let Some(Content::Image { png, .. }) = self.content_of(*which, one) {
                    out.png = Some(png);
                }
                if to == To::Drag {
                    out.files = self.as_files(entries, dir);
                }
            }
            many if texts => {
                let texts: Vec<String> = many.iter().filter_map(|(which, e)| self.full_text(*which, e)).collect();
                out.text = Some(texts.join("\r\n"));
            }
            many => out.files = self.as_files(many, dir),
        }
        out
    }

    fn deliver(&mut self, spots: &[Spot], plain: bool, to: To) {
        let entries = self.entries(spots);
        if entries.is_empty() {
            return self.answers.send(Reply::Gone);
        }
        let mut dir = None;
        if let To::Files(for_what) = to {
            let paths: Vec<PathBuf> = self.as_files(&entries, &mut dir).into_iter().map(Into::into).collect();
            // The program or the chat holds on to the file for as long as it likes: it goes at the
            // next start.
            return self.answers.send(if paths.is_empty() { Reply::Gone } else { Reply::Files(paths, for_what) });
        }
        let payload = self.payload(&entries, plain, to, &mut dir);
        if payload.text.is_none() && payload.png.is_none() && payload.files.is_empty() {
            return self.answers.send(Reply::Gone);
        }
        let formats = payload.formats();
        match to {
            To::Drag => {
                self.later.extend(dir.map(|d| (Instant::now(), d)));
                self.answers.send(Reply::Drag(formats));
            }
            _ => {
                if let Some(old) = std::mem::replace(&mut self.on_clipboard, dir) {
                    let _ = std::fs::remove_dir_all(old);
                }
                let answers = self.answers.clone();
                let run = move || {
                    let outcome = match to {
                        To::Paste(target) => paste::paste(&Desktop, target, &formats),
                        _ if paste::Desk::write(&Desktop, &formats) => Outcome::Copied,
                        _ => Outcome::Busy,
                    };
                    answers.send(Reply::Delivered(outcome));
                };
                // Waits for the window to come to the front.
                let _ = std::thread::Builder::new().name("echo-paste".into()).spawn(run);
            }
        }
    }

    fn picture(&self, which: Which, id: u64, px: u32, large: bool) -> Option<IconBitmap> {
        let (_, entry) = self.entries(&[(which, id)]).pop()?;
        match &entry.body {
            Body::Image { .. } if large => wic::decode_bytes(&self.store(which).get(id, Part::Data)?, px).ok(),
            Body::Image { .. } => wic::decode_bytes(&self.store(which).get(id, Part::Thumb)?, px).ok(),
            Body::Files(files) => match files.as_slice() {
                [one] if picture_file(&one.path) => {
                    let small = std::fs::metadata(&one.path).is_ok_and(|m| m.len() <= clip::MAX_PNG_BYTES as u64);
                    small.then(|| wic::decode_file(Path::new(&one.path), px).ok()).flatten()
                }
                _ => None,
            },
            Body::Text { .. } => None,
        }
    }

    fn handle(&mut self, job: Job) {
        match job {
            Job::Settings { on, keep } => {
                {
                    let mut lists = lock(&self.lists);
                    (lists.on, lists.keep) = (on, keep);
                }
                self.expire();
                // An open window shows the other lists now, even when nothing expired.
                self.answers.send(Reply::Changed);
            }
            Job::Copied(copied) => {
                if !lock(&self.lists).on {
                    return;
                }
                let Copied { content, source, exe, at, key_at } = *copied;
                let screenshot = card::is_screenshot(&exe, (key_at > 0).then(|| at - key_at));
                let prepared = prepare(content, source, at);
                let older =
                    card::is_screenshot_program(&exe).then(|| self.earlier_version(&prepared, key_at)).flatten();
                if let Some(id) = self.add(Which::History, prepared) {
                    let older = older.filter(|o| *o != id);
                    if let Some(older) = older {
                        self.drop_entries(Which::History, |l| l.remove(&[older]), false);
                    }
                    self.answers.send(Reply::Copied { id, screenshot, edited: older.is_some() });
                }
            }
            Job::Dropped { data, files, source } => {
                let content = if files.is_empty() { content(data.as_ref()) } else { Some(Content::Files(files)) };
                match content {
                    Some(c) => {
                        let owned = match &c {
                            Content::Files(f) => f.iter().filter(|f| f.owned).map(|f| f.path.clone()).collect(),
                            _ => Vec::new(),
                        };
                        let before = lock(&self.lists).shelf.entries.len();
                        self.shelve(prepare(c, source, now_ms()));
                        // Copies of a drop that found no room.
                        if lock(&self.lists).shelf.entries.len() == before {
                            for folder in owned.iter().filter_map(|p| Path::new(p).parent()) {
                                self.remove_unused(folder);
                            }
                        }
                    }
                    None => self.answers.send(Reply::DropFailed),
                }
            }
            Job::Shelve(ids) => {
                for id in ids {
                    let Some((_, entry)) = self.entries(&[(Which::History, id)]).pop() else { continue };
                    let there = lock(&self.lists).shelf.by_hash(entry.hash);
                    if let Some(there) = there {
                        self.answers.send(Reply::Shelved(there));
                    } else if let Some(c) = self.content_of(Which::History, &entry) {
                        // It keeps its time, and so its place among the others.
                        self.shelve(prepare(c, entry.source.clone(), entry.at));
                        self.pin_copy(entry.hash, entry.pinned);
                    }
                }
            }
            Job::Pin(place, on) => {
                let done = spots(place).all(|(which, id)| {
                    let limits = if which == Which::Shelf { &SHELF } else { &HISTORY };
                    let done = lock(&self.lists).get_mut(which).pin(id, on, limits);
                    if done {
                        self.save(which);
                    }
                    done
                });
                if !done {
                    self.answers.send(Reply::TooManyPins);
                }
            }
            Job::Remove { which, ids, files_later } => {
                self.drop_entries(which, |l| l.remove(&ids), files_later);
            }
            Job::Clear(which) => {
                self.clear_later(which, false);
                let kept = self.kept(which);
                self.drop_entries(which, |l| l.clear(&kept), false);
            }
            Job::Wipe(which) => {
                self.clear_later(which, true);
                self.drop_entries(which, |l| std::mem::take(&mut l.entries), false);
                if self.locked[which as usize].is_none() {
                    self.store(which).wipe();
                }
            }
            Job::Expire => self.expire(),
            Job::Thumb(which, id) => {
                if let Some(bmp) = self.picture(which, id, THUMB_PX, false) {
                    self.answers.send(Reply::Thumb(which, id, bmp));
                }
            }
            Job::Large(which, id, px) => {
                if let Some(bmp) = self.picture(which, id, px, true) {
                    self.answers.send(Reply::Large(which, id, bmp));
                }
            }
            Job::Text(which, id) => {
                let entry = lock(&self.lists).get(which).get(id).cloned();
                if let Some(text) = entry.and_then(|e| self.full_text(which, &e)) {
                    self.answers.send(Reply::Text(which, id, text));
                }
            }
            Job::Deliver { spots, plain, to } => self.deliver(&spots, plain, to),
        }
    }

    fn remove_unused(&self, folder: &Path) {
        if folder.parent() == Some(&self.shelf.files_dir()) {
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    fn expire(&mut self) {
        let (now, keep) = (now_ms(), lock(&self.lists).keep);
        self.drop_entries(Which::History, |l| l.expire(now, keep), false);
        self.aside = [self.history.expire_aside(now, keep.min(ASIDE_KEEP)), self.shelf.expire_aside(now, ASIDE_KEEP)];
    }

    /// Removes what a drag left once nobody should need it any more.
    fn clean(&mut self) {
        while self.later.front().is_some_and(|(at, _)| at.elapsed() >= DRAG_KEEP) {
            if let Some((_, folder)) = self.later.pop_front() {
                let _ = std::fs::remove_dir_all(folder);
            }
        }
    }

    /// How long to sleep: until something expires, or for good.
    fn next(&self) -> Option<Duration> {
        let expiry = {
            let lists = lock(&self.lists);
            let due = lists.history.next_expiry(lists.keep).into_iter().chain(self.aside.into_iter().flatten()).min();
            due.map(|at| Duration::from_millis((at - now_ms()).max(0) as u64 + 20))
        };
        let locked = self.locked.iter().flatten().map(|l| l.again.saturating_duration_since(Instant::now())).min();
        let files = self.later.front().map(|(at, _)| (*at + DRAG_KEEP).saturating_duration_since(Instant::now()));
        expiry.into_iter().chain(files).chain(locked).min()
    }

    fn run(mut self, jobs: Receiver<Job>) {
        loop {
            let job = match self.next() {
                Some(wait) => jobs.recv_timeout(wait),
                None => jobs.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match job {
                Ok(job) => self.handle(job),
                Err(RecvTimeoutError::Timeout) => {
                    self.clean();
                    self.expire();
                    for which in [Which::History, Which::Shelf] {
                        if self.locked[which as usize].as_ref().is_some_and(|l| l.again <= Instant::now()) {
                            self.unlock(which);
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

/// The app's end. Dropping it ends the worker.
pub struct Service {
    lists: Shared,
    jobs: Sender<Job>,
    pub replies: Receiver<Reply>,
    listener: Option<Listener>,
    on: bool,
    files_dir: PathBuf,
}

/// For threads that bring dropped data.
#[derive(Clone)]
pub struct Dropped {
    jobs: Sender<Job>,
    answers: Answers,
    /// Where copies of files that exist only during the drag go.
    pub files_dir: PathBuf,
}

impl Dropped {
    pub fn put(&self, data: Box<dyn Source + Send>, files: Vec<FileRef>, source: String) {
        let _ = self.jobs.send(Job::Dropped { data, files, source });
    }

    pub fn failed(&self) {
        self.answers.send(Reply::DropFailed);
    }
}

/// Whether an earlier run left anything to load, expire or delete.
pub fn has_data(dir: &Path) -> bool {
    let ours = |name: &str| {
        ["clipboard", "shelf", "drag-tmp"].iter().any(|d| name == *d || name.starts_with(&format!("{d}-old-")))
    };
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|f| f.file_name().to_str().is_some_and(ours))
}

impl Service {
    /// `wake` runs on other threads after every answer.
    pub fn start(dir: &Path, crypt: Arc<dyn Crypt>, wake: fn()) -> (Service, Dropped) {
        let (jobs, rx) = mpsc::channel();
        let (tx, replies) = mpsc::channel();
        let lists: Shared = Arc::new(Mutex::new(Lists { keep: clip::keep_ms(""), ..Lists::default() }));
        let answers = Answers { tx, wake };
        let files_dir = dir.join("shelf").join("files");
        let dropped = Dropped { jobs: jobs.clone(), answers: answers.clone(), files_dir: files_dir.clone() };
        let (dir, shared) = (dir.to_path_buf(), lists.clone());
        let run = move || Worker::new(&dir, crypt, shared, answers).run(rx);
        if let Err(e) = std::thread::Builder::new().name("echo-clip".into()).spawn(run) {
            crate::warn!("clipboard worker: {e}");
        }
        (Service { lists, jobs, replies, listener: None, on: false, files_dir }, dropped)
    }

    pub fn lists(&self) -> MutexGuard<'_, Lists> {
        lock(&self.lists)
    }

    pub fn files_dir(&self) -> &Path {
        &self.files_dir
    }

    fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }

    /// Starts or stops listening and sets how long entries live.
    pub fn configure(&mut self, on: bool, keep: i64) {
        self.send(Job::Settings { on, keep });
        if on && !self.on {
            let jobs = self.jobs.clone();
            self.listener = Listener::start(Box::new(move |copied| {
                let _ = jobs.send(Job::Copied(Box::new(copied)));
            }));
        } else if !on {
            self.listener = None;
        }
        self.on = on;
    }

    pub fn shelve(&self, ids: Vec<u64>) {
        self.send(Job::Shelve(ids));
    }
    pub fn pin(&self, place: Place, on: bool) {
        self.send(Job::Pin(place, on));
    }
    pub fn remove(&self, which: Which, ids: Vec<u64>) {
        self.send(Job::Remove { which, ids, files_later: false });
    }
    /// After a drag: our copies of the files live on for a while.
    pub fn remove_dragged(&self, which: Which, ids: Vec<u64>) {
        self.send(Job::Remove { which, ids, files_later: true });
    }
    /// Pinned entries stay, and those of the history that lie on the shelf.
    pub fn clear(&self, which: Which) {
        self.send(Job::Clear(which));
    }
    /// Everything goes.
    pub fn wipe(&self, which: Which) {
        self.send(Job::Wipe(which));
    }
    /// The clock changed or the computer woke up.
    pub fn check_expiry(&self) {
        self.send(Job::Expire);
    }
    pub fn thumb(&self, which: Which, id: u64) {
        self.send(Job::Thumb(which, id));
    }
    pub fn large(&self, which: Which, id: u64, px: u32) {
        self.send(Job::Large(which, id, px));
    }
    /// Asks for a whole text.
    pub fn text(&self, which: Which, id: u64) {
        self.send(Job::Text(which, id));
    }
    pub fn deliver(&self, spots: Vec<Spot>, plain: bool, to: To) {
        self.send(Job::Deliver { spots, plain, to });
    }

    /// Looks for the files of all entries on a thread of its own: an absent network drive takes
    /// its time.
    pub fn check_files(&self, answers: &Dropped) {
        let mut asked: Vec<(Spot, Vec<String>)> = Vec::new();
        {
            let lists = self.lists();
            for which in [Which::History, Which::Shelf] {
                for e in &lists.get(which).entries {
                    if let Body::Files(files) = &e.body {
                        asked.push(((which, e.id), files.iter().map(|f| f.path.clone()).collect()));
                    }
                }
            }
        }
        let answers = answers.answers.clone();
        if asked.is_empty() {
            return;
        }
        let run = move || {
            let (mut missing, mut sizes) = (Vec::new(), Vec::new());
            for (spot, paths) in asked {
                let found: Option<Vec<_>> = paths.iter().map(|p| std::fs::metadata(p).ok()).collect();
                match found {
                    None => missing.push(spot),
                    Some(all) if all.iter().all(|m| m.is_file()) => {
                        sizes.push((spot, all.iter().map(|m| m.len()).sum()))
                    }
                    Some(_) => {}
                }
            }
            answers.send(Reply::Checked { missing, sizes });
        };
        let _ = std::thread::Builder::new().name("echo-clip-files".into()).spawn(run);
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{temp, FakeCrypt};
    use super::*;
    use std::fs;

    struct Bench {
        worker: Worker,
        replies: Receiver<Reply>,
        dir: PathBuf,
    }

    fn bench_in(dir: PathBuf) -> Bench {
        let (tx, replies) = mpsc::channel();
        let lists: Shared = Arc::new(Mutex::new(Lists { on: true, keep: 1_000_000, ..Default::default() }));
        let worker = Worker::new(&dir, Arc::new(FakeCrypt), lists, Answers { tx, wake: || {} });
        Bench { worker, replies, dir }
    }

    fn bench(name: &str) -> Bench {
        bench_in(temp(name))
    }

    impl Bench {
        fn copy(&mut self, content: Content, at: i64) {
            let copied = Copied { content, source: "Notepad".into(), exe: "notepad".into(), at, key_at: 0 };
            self.worker.handle(Job::Copied(Box::new(copied)));
        }
        fn text(&mut self, text: &str) {
            self.copy(Content::Text { text: text.into(), rich: Rich::default() }, now_ms());
        }
        fn ids(&self, which: Which) -> Vec<u64> {
            lock(&self.worker.lists).get(which).entries.iter().map(|e| e.id).collect()
        }
        fn on_disk(&self) -> Vec<u8> {
            fn walk(dir: &Path, out: &mut Vec<u8>) {
                for f in fs::read_dir(dir).into_iter().flatten().flatten() {
                    if f.path().is_dir() {
                        walk(&f.path(), out);
                    } else {
                        out.extend(fs::read(f.path()).unwrap_or_default());
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.dir, &mut out);
            out
        }
        fn payload(&mut self, which: Which, ids: &[u64], plain: bool, to: To) -> (Payload, Option<PathBuf>) {
            let spots: Vec<Spot> = ids.iter().map(|id| (which, *id)).collect();
            let entries = self.worker.entries(&spots);
            let mut dir = None;
            (self.worker.payload(&entries, plain, to, &mut dir), dir)
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_locked_shelf_takes_new_things_and_loses_nothing() {
        let mut b = bench("locked");
        b.worker.shelve(prepare(png(), String::new(), 1));
        let text = |t: &str| prepare(Content::Text { text: t.into(), rich: Rich::default() }, String::new(), 2);
        b.worker.shelve(text("old"));
        let index = b.dir.join("shelf").join("index.bin");
        let before = fs::read(&index).unwrap();

        let held = super::super::store::tests::hold(&index);
        let mut again = bench_in(b.dir.clone());
        assert!(again.replies.try_iter().any(|r| matches!(r, Reply::ShelfLocked)));
        assert!(again.ids(Which::Shelf).is_empty());
        again.worker.shelve(prepare(png(), String::new(), 3));
        again.worker.shelve(text(&"new ".repeat(9000)));
        assert!(again.worker.next().is_some_and(|w| w <= LOCKED_AGAIN), "it is tried again");
        assert!(!again.worker.unlock(Which::Shelf));
        drop(held);
        assert_eq!(fs::read(&index).unwrap(), before, "nothing is saved over it");

        assert!(again.worker.unlock(Which::Shelf));
        let ids = again.ids(Which::Shelf);
        assert_eq!((ids.len(), ids[1], ids[2]), (3, 1, 2), "new on top, the same picture is one entry");
        let (long, _) = again.payload(Which::Shelf, &ids[..1], false, To::Clipboard);
        assert_eq!(long.text.unwrap(), "new ".repeat(9000));
        let last = bench_in(b.dir.clone());
        assert_eq!(last.ids(Which::Shelf), ids);
    }

    #[test]
    fn what_was_cleared_while_locked_goes_once_it_can() {
        let mut b = bench("locked-clear");
        b.text("a");
        b.text("b");
        let pinned = b.ids(Which::History)[0];
        b.worker.handle(Job::Pin(Place { history: Some(pinned), shelf: None }, true));
        let index = b.dir.join("clipboard").join("index.bin");
        let held = super::super::store::tests::hold(&index);
        let mut again = bench_in(b.dir.clone());
        again.worker.handle(Job::Clear(Which::History));
        drop(held);
        assert!(again.worker.unlock(Which::History));
        assert_eq!(again.ids(Which::History), [pinned]);
        let held = super::super::store::tests::hold(&index);
        let mut last = bench_in(b.dir.clone());
        last.worker.handle(Job::Wipe(Which::History));
        drop(held);
        assert!(last.worker.unlock(Which::History));
        assert!(last.ids(Which::History).is_empty() && last.on_disk().is_empty());
    }

    #[test]
    fn a_damaged_shelf_is_told_once_and_goes_with_clear_all() {
        let mut b = bench("damaged-shelf");
        b.worker.shelve(prepare(png(), String::new(), 1));
        fs::write(b.dir.join("shelf").join("index.bin"), "junk").unwrap();
        let damaged = |b: &Bench| b.replies.try_iter().filter(|r| matches!(r, Reply::ShelfDamaged)).count();
        let mut again = bench_in(b.dir.clone());
        assert_eq!(damaged(&again), 1);
        let later = bench_in(b.dir.clone());
        assert_eq!(damaged(&later), 0);
        again.worker.handle(Job::Expire);
        assert!(again.worker.next().is_some_and(|w| w > Duration::from_secs(6 * 24 * 3600)));
        assert!(has_data(&b.dir) && !again.on_disk().is_empty());
        again.worker.handle(Job::Clear(Which::Shelf));
        assert!(!fs::read_dir(&b.dir).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains("-old-")));
    }

    fn png() -> Content {
        let png = echo_gfx::encode_png(2, 2, &[9, 9, 9, 255].repeat(4)).unwrap();
        Content::Image { hash: clip::hash_of("image", &png), png, width: 2, height: 2 }
    }

    #[test]
    fn copies_are_kept_encrypted_and_come_back_after_a_restart() {
        let mut b = bench("restart");
        b.text("секретний рядок");
        b.text(&"довгий ".repeat(5000));
        b.copy(png(), now_ms());
        b.text("секретний рядок");
        assert_eq!(b.ids(Which::History).len(), 3);
        let raw = b.on_disk();
        assert!(!raw.windows(8).any(|w| w == &"секретний".as_bytes()[..8] || w == b"\x89PNG\r\n\x1a\n"));

        let mut again = bench_in(b.dir.clone());
        assert_eq!(again.ids(Which::History), b.ids(Which::History));
        let ids = again.ids(Which::History);
        let (long, _) = again.payload(Which::History, &ids[2..], false, To::Clipboard);
        assert_eq!(long.text.unwrap(), "довгий ".repeat(5000));
        assert!(again.worker.picture(Which::History, ids[1], 100, false).is_some());
        assert!(again.worker.picture(Which::History, ids[1], 100, true).is_some());
    }

    #[test]
    fn removed_and_expired_entries_leave_the_disk() {
        let mut b = bench("expire");
        b.copy(png(), now_ms() - 2_000_000);
        // The old one is still on the list until the clock is looked at.
        assert_eq!(b.worker.next(), Some(Duration::from_millis(20)));
        b.worker.handle(Job::Expire);
        assert!(b.ids(Which::History).is_empty() && b.on_disk().is_empty());
        b.text("a");
        b.text("b");
        let ids = b.ids(Which::History);
        b.worker.handle(Job::Pin(Place { history: Some(ids[1]), shelf: None }, true));
        b.worker.handle(Job::Clear(Which::History));
        assert_eq!(b.ids(Which::History), [ids[1]]);
        assert_eq!(b.worker.next(), None);
        b.worker.handle(Job::Wipe(Which::History));
        assert!(!b.dir.join("clipboard").exists());
        // Off: what was read a moment before is not kept.
        lock(&b.worker.lists).on = false;
        b.text("late");
        assert!(b.ids(Which::History).is_empty());
    }

    #[test]
    fn formatting_goes_along_unless_plain_text_is_asked_for() {
        let mut b = bench("rich");
        let rich = Rich { html: b"<b>x</b>".to_vec(), rtf: Vec::new() };
        b.copy(Content::Text { text: "x".into(), rich: rich.clone() }, now_ms());
        let id = b.ids(Which::History);
        assert!(b.payload(Which::History, &id, false, To::Clipboard).0.rich == rich);
        assert!(b.payload(Which::History, &id, true, To::Clipboard).0.rich.is_empty());
        // The same words copied again from a plain editor.
        b.text("x");
        assert!(b.payload(Which::History, &id, false, To::Clipboard).0.rich.is_empty());
    }

    #[test]
    fn a_stroke_in_the_screenshot_editor_replaces_the_picture() {
        let mut b = bench("edited");
        let shot = |b: &mut Bench, ink: usize, key_at: i64| {
            let mut px = [200u8, 180, 160, 255].repeat(64 * 64);
            px[..ink * 4].fill(255);
            let png = echo_gfx::encode_png(64, 64, &px).unwrap();
            let content = Content::Image { hash: clip::hash_of("image", &png), png, width: 64, height: 64 };
            let (source, exe) = ("Snipping Tool".to_string(), "snippingtool".to_string());
            b.worker.handle(Job::Copied(Box::new(Copied { content, source, exe, at: now_ms(), key_at })));
            b.replies.try_iter().find_map(|r| match r {
                Reply::Copied { id, screenshot: true, edited } => Some((id, edited)),
                _ => None,
            })
        };
        let first = shot(&mut b, 0, 0).unwrap();
        assert!(!first.1);
        let second = shot(&mut b, 300, 0).unwrap();
        assert!(second.1 && b.ids(Which::History) == [second.0], "one entry, the newest version");
        // The same one reported twice is the same entry.
        assert_eq!(shot(&mut b, 300, 0), Some((second.0, false)));
        // Another picture, or a new press of the key: both stay.
        assert!(!shot(&mut b, 64 * 64, 0).unwrap().1);
        assert!(!shot(&mut b, 64 * 64 - 9, i64::MAX).unwrap().1);
        assert_eq!(b.ids(Which::History).len(), 3);
    }

    #[test]
    fn several_entries_go_out_together() {
        let mut b = bench("many");
        fs::create_dir_all(&b.dir).unwrap();
        let file = b.dir.join("user.txt");
        fs::write(&file, "x").unwrap();
        let path = file.to_string_lossy().into_owned();
        let one = |p: &str| FileRef { path: p.into(), dir: false, owned: false };
        b.text("two");
        b.text("one");
        let texts = b.ids(Which::History);
        assert_eq!(b.payload(Which::History, &texts, false, To::Drag).0.text.unwrap(), "one\r\ntwo");
        b.copy(png(), now_ms());
        b.copy(Content::Files(vec![one(&path), one(r"C:\немає.txt")]), now_ms());
        let ids = b.ids(Which::History);
        let (all, dir) = b.payload(Which::History, &ids, false, To::Drag);
        assert_eq!((all.files.len(), all.files[0].as_str()), (4, path.as_str()));
        assert!(all.files[1].ends_with(".png") && all.files[2].ends_with(".txt"));
        assert!(all.files.iter().all(|f| Path::new(f).exists()) && dir.is_some());
        // A single picture is a file and a picture at once.
        let (picture, _) = b.payload(Which::History, &ids[1..2], false, To::Drag);
        assert!(picture.png.is_some() && picture.files.len() == 1);
        let (plain, _) = b.payload(Which::History, &ids[..1], true, To::Clipboard);
        assert!(plain.files.is_empty() && plain.text.unwrap().starts_with(&path));
        // Pictures written out for a drag do not survive a restart.
        drop(bench_in(b.dir.clone()));
        assert!(!dir.unwrap().exists());
    }

    #[test]
    fn the_shelf_takes_from_the_history_and_never_touches_the_users_files() {
        let mut b = bench("shelf");
        fs::create_dir_all(&b.dir).unwrap();
        let theirs = b.dir.join("report.docx");
        fs::write(&theirs, "x").unwrap();
        let folder = b.worker.shelf.files_dir().join("drop-1");
        fs::create_dir_all(&folder).unwrap();
        let ours = folder.join("mail.msg");
        fs::write(&ours, "1234").unwrap();
        let file = |p: &Path, owned| FileRef { path: p.to_string_lossy().into(), dir: false, owned };
        b.copy(Content::Files(vec![file(&theirs, false)]), now_ms());
        let id = b.ids(Which::History);
        b.worker.handle(Job::Shelve(id));
        let nothing = || Box::new(super::super::formats::tests::Fake::default());
        b.worker.handle(Job::Dropped { data: nothing(), files: vec![file(&ours, true)], source: String::new() });
        b.worker.handle(Job::Dropped { data: nothing(), files: vec![], source: String::new() });
        assert_eq!(b.replies.try_iter().filter(|r| matches!(r, Reply::Shelved(_))).count(), 2);
        let ids = b.ids(Which::Shelf);
        assert_eq!(lock(&b.worker.lists).shelf.entries[0].bytes, 4);

        // Dragged out with "remove after dragging": the copy may still be read for a while.
        b.worker.handle(Job::Remove { which: Which::Shelf, ids, files_later: true });
        assert!(b.ids(Which::Shelf).is_empty() && ours.exists() && theirs.exists());
        assert!(b.worker.next().unwrap() <= DRAG_KEEP);
        b.worker.later[0].0 = Instant::now().checked_sub(DRAG_KEEP).unwrap();
        b.worker.clean();
        assert!(!folder.exists() && theirs.exists());
    }

    #[test]
    fn what_is_on_the_shelf_stays_whatever_happens_to_the_history() {
        let mut b = bench("shelf-stays");
        let hashes =
            |b: &Bench, which| lock(&b.worker.lists).get(which).entries.iter().map(|e| e.hash).collect::<Vec<_>>();
        b.copy(png(), 1_000);
        b.text("other");
        let picture = b.ids(Which::History)[1];
        b.worker.handle(Job::Shelve(vec![picture]));
        let on_shelf = hashes(&b, Which::Shelf);
        assert_eq!(lock(&b.worker.lists).shelf.entries[0].at, 1_000, "it keeps its place in the list");
        // Again: nothing new, and the user is told that it is there.
        b.worker.handle(Job::Shelve(vec![picture]));
        assert_eq!(b.replies.try_iter().filter(|r| matches!(r, Reply::Shelved(1))).count(), 2);

        b.worker.handle(Job::Clear(Which::History));
        assert_eq!(b.ids(Which::History), [picture], "cleared but for what is on the shelf");
        b.worker.handle(Job::Expire);
        assert!(b.ids(Which::History).is_empty());
        for i in 0..205 {
            b.text(&format!("t{i}"));
        }
        assert_eq!(b.ids(Which::History).len(), 200);
        b.worker.handle(Job::Wipe(Which::History));
        assert_eq!(hashes(&b, Which::Shelf), on_shelf);
        let mut again = bench_in(b.dir.clone());
        assert_eq!(hashes(&again, Which::Shelf), on_shelf);
        let ids = again.ids(Which::Shelf);
        assert!(again.payload(Which::Shelf, &ids, false, To::Clipboard).0.png.is_some(), "with its picture");
    }

    #[test]
    fn taken_off_the_shelf_it_is_still_in_the_history() {
        let mut b = bench("shelf-off");
        b.text("note");
        let id = b.ids(Which::History)[0];
        b.worker.handle(Job::Pin(Place { history: Some(id), shelf: None }, true));
        b.worker.handle(Job::Shelve(vec![id]));
        let shelf = b.ids(Which::Shelf);
        assert!(lock(&b.worker.lists).shelf.entries[0].pinned, "pinned there too");
        b.worker.handle(Job::Pin(Place { history: Some(id), shelf: Some(shelf[0]) }, false));
        assert!(!lock(&b.worker.lists).shelf.entries[0].pinned && !lock(&b.worker.lists).history.entries[0].pinned);
        b.worker.handle(Job::Remove { which: Which::Shelf, ids: shelf, files_later: false });
        assert!(b.ids(Which::Shelf).is_empty());
        assert_eq!(b.ids(Which::History), [id]);
        assert_eq!(b.payload(Which::History, &[id], false, To::Clipboard).0.text.unwrap(), "note");
    }

    #[test]
    fn entries_of_both_lists_go_out_together() {
        let mut b = bench("mixed");
        b.text("copied");
        b.worker.handle(Job::Dropped {
            data: Box::new(super::super::formats::tests::Fake::text("dropped")),
            files: vec![],
            source: String::new(),
        });
        let mixed = [(Which::Shelf, 1), (Which::History, 1)];
        let entries = b.worker.entries(&mixed);
        let payload = b.worker.payload(&entries, false, To::Drag, &mut None);
        assert_eq!((payload.text.as_deref(), payload.from), (Some("dropped\r\ncopied"), b'h'));
    }

    /// Written by the builds before the lists were shown as one.
    #[test]
    fn lists_of_earlier_builds_open_as_they_are() {
        let dir = temp("earlier");
        let entry = |id: u64, text: &str, pinned| {
            format!(
                r#"{{"id":{id},"body":{{"Text":{{"text":"{text}","more":false}}}},"hash":{id}77,"at":{id}000,"source":"Editor","pinned":{pinned},"bytes":4,"rich":false}}"#
            )
        };
        let list = |entries: &str| format!(r#"{{"version":1,"next_id":9,"entries":[{entries}]}}"#);
        for (name, json) in [
            ("clipboard", list(&[entry(2, "new", false), entry(1, "kept", true)].join(","))),
            ("shelf", list(&entry(1, "kept", false))),
        ] {
            Store::new(dir.join(name), Arc::new(FakeCrypt)).save_bytes(json.as_bytes());
        }
        let b = bench_in(dir);
        assert_eq!((b.ids(Which::History), b.ids(Which::Shelf)), (vec![2, 1], vec![1]));
        let lists = lock(&b.worker.lists);
        let items = clip::merged::merge(Some(&lists.history), &lists.shelf);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].place, Place { history: Some(1), shelf: Some(1) });
        assert!(items[0].pinned && items[0].entry.title() == "kept");
    }

    #[test]
    fn a_full_shelf_says_so() {
        let mut b = bench("full");
        for i in 0..101 {
            let fake = super::super::formats::tests::Fake::text(&format!("t{i}"));
            b.worker.handle(Job::Dropped { data: Box::new(fake), files: vec![], source: String::new() });
        }
        assert_eq!(b.ids(Which::Shelf).len(), 100);
        assert!(b.replies.try_iter().any(|r| matches!(r, Reply::ShelfFull)));
    }

    #[test]
    fn the_service_answers_from_its_thread() {
        let dir = temp("service");
        let (service, dropped) = Service::start(&dir, Arc::new(FakeCrypt), || {});
        dropped.put(Box::new(super::super::formats::tests::Fake::text("#ff8800")), Vec::new(), String::new());
        let shelved = loop {
            match service.replies.recv_timeout(Duration::from_secs(20)).unwrap() {
                Reply::Shelved(id) => break id,
                _ => continue,
            }
        };
        assert_eq!(service.lists().shelf.get(shelved).unwrap().kind(), Kind::Color(0xff8800));
        assert!(has_data(&dir));
        service.wipe(Which::Shelf);
        drop((service, dropped));
        let _ = fs::remove_dir_all(dir);
    }
}
