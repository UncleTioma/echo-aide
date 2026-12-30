//! One list of entries, newest first, with its limits.

use serde::{Deserialize, Serialize};

use super::{Body, Entry};

const VERSION: u32 = 1;

pub struct Limits {
    pub entries: usize,
    pub bytes: u64,
    /// Pinned entries never make room, so there may only be this many.
    pub pinned: usize,
}

pub const HISTORY: Limits = Limits { entries: 200, bytes: 256 * 1024 * 1024, pinned: 50 };
/// The shelf refuses instead of dropping something, so its pins need no limit of their own.
pub const SHELF: Limits = Limits { entries: 100, bytes: 1024 * 1024 * 1024, pinned: 100 };

/// The shelf has no room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

/// What was just copied or dropped, before it has an id.
#[derive(Clone)]
pub struct New {
    pub body: Body,
    pub hash: u128,
    pub at: i64,
    pub source: String,
    pub bytes: u64,
    pub rich: bool,
}

#[derive(Default)]
pub struct List {
    pub entries: Vec<Entry>,
    next_id: u64,
}

#[derive(Deserialize)]
struct Saved {
    version: u32,
    next_id: u64,
    entries: Vec<Entry>,
}

#[derive(Serialize)]
struct Saving<'a> {
    version: u32,
    next_id: u64,
    entries: &'a [Entry],
}

impl List {
    pub fn to_bytes(&self) -> Vec<u8> {
        let saving = Saving { version: VERSION, next_id: self.next_id, entries: &self.entries };
        serde_json::to_vec(&saving).unwrap_or_default()
    }

    /// `None` for anything that is not a whole, current file: half of a history is worth nothing.
    pub fn from_bytes(bytes: &[u8]) -> Option<List> {
        let saved: Saved = serde_json::from_slice(bytes).ok()?;
        let next_id = saved.entries.iter().map(|e| e.id + 1).max().unwrap_or(1).max(saved.next_id);
        (saved.version == VERSION).then_some(List { entries: saved.entries, next_id })
    }

    /// An empty one whose ids do not meet those of a list that cannot be read yet.
    pub fn starting_at(id: u64) -> List {
        List { entries: Vec::new(), next_id: id }
    }

    /// Puts what was added to `newer` meanwhile on top. Entries that are not needed come back.
    pub fn absorb(&mut self, newer: List, limits: &Limits) -> Vec<Entry> {
        self.next_id = self.next_id.max(newer.next_id);
        let mut gone = Vec::new();
        for entry in newer.entries.into_iter().rev() {
            if let Some(id) = self.by_hash(entry.hash) {
                self.bump(id, entry.at, &entry.source);
                gone.push(entry);
            } else {
                self.entries.insert(0, entry);
            }
        }
        gone.extend(self.make_room(limits));
        gone
    }

    pub fn get(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn by_hash(&self, hash: u128) -> Option<u64> {
        self.entries.iter().find(|e| e.hash == hash).map(|e| e.id)
    }

    pub fn bytes(&self) -> u64 {
        self.entries.iter().map(|e| e.bytes).sum()
    }

    pub fn reserve_id(&mut self) -> u64 {
        self.next_id = self.next_id.max(1);
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    /// The same content again: the old entry comes to the top.
    pub fn bump(&mut self, id: u64, at: i64, source: &str) {
        if let Some(i) = self.entries.iter().position(|e| e.id == id) {
            let mut e = self.entries.remove(i);
            e.at = at;
            if !source.is_empty() {
                e.source = source.into();
            }
            self.entries.insert(0, e);
        }
    }

    fn push(&mut self, id: u64, new: New) {
        let New { body, hash, at, source, bytes, rich } = new;
        self.entries.insert(0, Entry { id, body, hash, at, source, pinned: false, bytes, rich });
    }

    /// Adds to the history; what had to make room comes back so its files can go too.
    pub fn add(&mut self, id: u64, new: New, limits: &Limits) -> Vec<Entry> {
        self.push(id, new);
        self.make_room(limits)
    }

    fn make_room(&mut self, limits: &Limits) -> Vec<Entry> {
        let mut gone = Vec::new();
        while self.entries.len() > limits.entries || self.bytes() > limits.bytes {
            // Never the one just added.
            let Some(i) = self.entries.iter().rposition(|e| !e.pinned).filter(|i| *i > 0) else { break };
            gone.push(self.entries.remove(i));
        }
        gone
    }

    /// Room for one more on the shelf?
    pub fn room(&self, bytes: u64, limits: &Limits) -> Result<(), Full> {
        let fits = self.entries.len() < limits.entries && self.bytes().saturating_add(bytes) <= limits.bytes;
        fits.then_some(()).ok_or(Full)
    }

    /// Puts on the shelf, or says that it is full.
    pub fn put(&mut self, id: u64, new: New, limits: &Limits) -> Result<(), Full> {
        self.room(new.bytes, limits)?;
        self.push(id, new);
        Ok(())
    }

    /// `false` when there are too many pinned ones already.
    pub fn pin(&mut self, id: u64, on: bool, limits: &Limits) -> bool {
        let pinned = self.entries.iter().filter(|e| e.pinned);
        let (count, bytes) = pinned.fold((0, 0), |(n, b), e| (n + 1, b + e.bytes));
        let Some(e) = self.entries.iter_mut().find(|e| e.id == id) else { return true };
        // Half of the space stays for new entries.
        if on && !e.pinned && (count >= limits.pinned || bytes + e.bytes > limits.bytes / 2 && count > 0) {
            return false;
        }
        e.pinned = on;
        true
    }

    fn drain(&mut self, goes: impl Fn(&Entry) -> bool) -> Vec<Entry> {
        let (gone, stay) = std::mem::take(&mut self.entries).into_iter().partition(goes);
        self.entries = stay;
        gone
    }

    pub fn remove(&mut self, ids: &[u64]) -> Vec<Entry> {
        self.drain(|e| ids.contains(&e.id))
    }

    /// "Clear" keeps what is pinned and what lies in the other list, `kept`, as well.
    pub fn clear(&mut self, kept: &[u128]) -> Vec<Entry> {
        self.drain(|e| !e.pinned && !kept.contains(&e.hash))
    }

    /// Entries older than `keep` milliseconds, pinned ones excepted. A clock set back does not
    /// make anything live longer than `keep` from now.
    pub fn expire(&mut self, now: i64, keep: i64) -> Vec<Entry> {
        for e in &mut self.entries {
            e.at = e.at.min(now);
        }
        self.drain(|e| !e.pinned && now - e.at >= keep)
    }

    /// When the next entry expires, Unix milliseconds.
    pub fn next_expiry(&self, keep: i64) -> Option<i64> {
        self.entries.iter().filter(|e| !e.pinned).map(|e| e.at + keep).min()
    }
}
