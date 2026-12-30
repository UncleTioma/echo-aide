//! File name index: one string arena, a small directory table and 12-byte entries.
//!
//! Memory (400k files): names ~ 25 B each + 12 B per entry + 8 B per directory, no per-entry
//! allocations, so a snapshot is three boxed slices. The index is immutable once built; a rescan
//! builds a new one and the holder swaps it ([`IndexSlot`]).

mod codec;
mod rules;
mod slot;

use std::cmp::Ordering;

pub use codec::{load_from_path, read_index, save_to_path, write_index, CacheError};
pub use rules::{
    is_ignored_dir, is_path_excluded, scan_delay, CACHE_INTERVAL, IDLE_UNLOAD, MAX_DEPTH, QUERY_LIMIT, STARTUP_DELAY,
};
pub use slot::IndexSlot;

const NO_PARENT: u32 = u32::MAX;
const DIR_FLAG: u32 = 1 << 31;
/// Names longer than this are skipped (paths cannot be longer on Windows anyway).
const MAX_NAME: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    name_off: u32,
    /// Bit 31: is a directory; rest: id of the containing directory.
    dir_flags: u32,
    /// Seconds since 1970 (clamped to u32).
    mtime: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dir {
    parent: u32,
    name_off: u32,
}

/// Handle of a directory inside one builder/index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirId(u32);

/// Immutable snapshot.
#[derive(Debug)]
pub struct Index {
    arena: Box<str>,
    dirs: Box<[Dir]>,
    entries: Box<[Entry]>,
    scanned_at: u64,
}

/// A query result: entry position plus match rank (0 prefix, 1 word start, 2 substring, 3 all words).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub entry: u32,
    pub rank: u8,
}

pub struct IndexBuilder {
    arena: String,
    dirs: Vec<Dir>,
    entries: Vec<Entry>,
}

impl Default for IndexBuilder {
    fn default() -> Self {
        Self::new()
    }
}

fn mtime32(secs: i64) -> u32 {
    secs.clamp(0, u32::MAX as i64) as u32
}

impl IndexBuilder {
    pub fn new() -> Self {
        Self { arena: String::new(), dirs: Vec::new(), entries: Vec::new() }
    }

    /// Reserve for roughly `entries` files; avoids doubling spikes while scanning.
    pub fn with_capacity(entries: usize, name_bytes: usize) -> Self {
        Self { arena: String::with_capacity(name_bytes), dirs: Vec::new(), entries: Vec::with_capacity(entries) }
    }

    fn intern(&mut self, name: &str) -> Option<u32> {
        if name.is_empty()
            || name.len() > MAX_NAME
            || name.contains('\0')
            || self.arena.len() >= (u32::MAX as usize) - MAX_NAME - 1
        {
            return None;
        }
        let off = self.arena.len() as u32;
        self.arena.push_str(name);
        self.arena.push('\0');
        Some(off)
    }

    /// A scan root; `path` is its full path (`C:\Users\me`). Roots are not entries.
    pub fn add_root(&mut self, path: &str) -> Option<DirId> {
        let name_off = self.intern(path)?;
        self.dirs.push(Dir { parent: NO_PARENT, name_off });
        Some(DirId(self.dirs.len() as u32 - 1))
    }

    /// A sub-directory: becomes an entry and a possible parent.
    pub fn add_dir(&mut self, parent: DirId, name: &str, mtime_secs: i64) -> Option<DirId> {
        let name_off = self.intern(name)?;
        self.entries.push(Entry { name_off, dir_flags: parent.0 | DIR_FLAG, mtime: mtime32(mtime_secs) });
        self.dirs.push(Dir { parent: parent.0, name_off });
        Some(DirId(self.dirs.len() as u32 - 1))
    }

    pub fn add_file(&mut self, parent: DirId, name: &str, mtime_secs: i64) -> bool {
        let Some(name_off) = self.intern(name) else { return false };
        self.entries.push(Entry { name_off, dir_flags: parent.0, mtime: mtime32(mtime_secs) });
        true
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Sort newest first (ties: name, then directory) and freeze into exactly-sized storage.
    pub fn finish(self, scanned_at: u64) -> Index {
        let Self { mut arena, dirs, mut entries } = self;
        let a = arena.as_str();
        entries.sort_unstable_by(|x, y| {
            y.mtime
                .cmp(&x.mtime)
                .then_with(|| name_at(a, x.name_off).cmp(name_at(a, y.name_off)))
                .then_with(|| (x.dir_flags & !DIR_FLAG).cmp(&(y.dir_flags & !DIR_FLAG)))
                .then_with(|| x.name_off.cmp(&y.name_off))
        });
        arena.shrink_to_fit();
        Index {
            arena: arena.into_boxed_str(),
            dirs: dirs.into_boxed_slice(),
            entries: entries.into_boxed_slice(),
            scanned_at,
        }
    }
}

fn name_at(arena: &str, off: u32) -> &str {
    let tail = &arena[off as usize..];
    match tail.find('\0') {
        Some(e) => &tail[..e],
        None => tail,
    }
}

impl Index {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn dir_count(&self) -> usize {
        self.dirs.len()
    }

    /// Unix seconds of the scan that produced this index.
    pub fn scanned_at(&self) -> u64 {
        self.scanned_at
    }

    /// Bytes held by the three tables (what the 15 MB budget is about).
    pub fn heap_bytes(&self) -> usize {
        self.arena.len() + std::mem::size_of_val(&*self.dirs) + std::mem::size_of_val(&*self.entries)
    }

    pub fn name(&self, entry: u32) -> &str {
        name_at(&self.arena, self.entries[entry as usize].name_off)
    }

    pub fn is_dir(&self, entry: u32) -> bool {
        self.entries[entry as usize].dir_flags & DIR_FLAG != 0
    }

    pub fn mtime(&self, entry: u32) -> u32 {
        self.entries[entry as usize].mtime
    }

    /// Full path, built from the directory chain (only done for the few results shown).
    pub fn path(&self, entry: u32) -> String {
        let e = self.entries[entry as usize];
        let mut parts: Vec<&str> = vec![name_at(&self.arena, e.name_off)];
        let mut d = e.dir_flags & !DIR_FLAG;
        while d != NO_PARENT {
            let dir = self.dirs[d as usize];
            parts.push(name_at(&self.arena, dir.name_off));
            d = dir.parent;
        }
        parts.reverse();
        parts.join("\\")
    }

    /// Best matches for any of `queries` (the typed text plus variants such as a transliteration;
    /// an entry counts with its best rank). Order: rank, then newest first, at most `limit`.
    pub fn search(&self, queries: &[&str], limit: usize) -> Vec<Hit> {
        let prepared: Vec<Query> = queries.iter().filter_map(|q| Query::new(q)).collect();
        if prepared.is_empty() || limit == 0 {
            return Vec::new();
        }
        let mut groups: [Vec<Hit>; 4] = Default::default();
        let mut buf = String::new();
        for (i, e) in self.entries.iter().enumerate() {
            let name = name_at(&self.arena, e.name_off);
            let mut best = u8::MAX;
            for q in &prepared {
                if let Some(r) = q.rank(name, &mut buf) {
                    best = best.min(r);
                    if best == 0 {
                        break;
                    }
                }
            }
            if best != u8::MAX && groups[best as usize].len() < limit {
                groups[best as usize].push(Hit { entry: i as u32, rank: best });
            }
            if groups[0].len() == limit {
                break;
            }
        }
        let mut out = Vec::with_capacity(limit);
        for g in groups {
            let room = limit - out.len();
            out.extend(g.into_iter().take(room));
        }
        out
    }
}

/// A lowercased query ready to be matched case-insensitively against names.
struct Query {
    text: String,
    words: Vec<String>,
    ascii: bool,
}

impl Query {
    fn new(raw: &str) -> Option<Self> {
        let text = raw.trim().to_lowercase();
        if text.is_empty() {
            return None;
        }
        let words: Vec<String> = text
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| "-_.,;:!?()[]{}'\"/\\".contains(c)).to_string())
            .filter(|w| !w.is_empty())
            .collect();
        let ascii = text.is_ascii();
        Some(Self { text, words, ascii })
    }

    fn rank(&self, name: &str, buf: &mut String) -> Option<u8> {
        if name.is_ascii() {
            // A lowercased ASCII name is ASCII: a non-ASCII query or word cannot be in it.
            let name = name.as_bytes();
            if self.ascii {
                if let Some(r) = rank_ascii(name, self.text.as_bytes()) {
                    return Some(r);
                }
            }
            let all = self.words.len() > 1 && self.words.iter().all(|w| rank_ascii(name, w.as_bytes()).is_some());
            return all.then_some(3);
        }
        buf.clear();
        buf.extend(name.chars().flat_map(char::to_lowercase));
        // Several words: all of them somewhere in the name (Go live-search rule).
        rank_lower(buf, &self.text)
            .or_else(|| (self.words.len() > 1 && self.words.iter().all(|w| buf.contains(w.as_str()))).then_some(3))
    }
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

fn rank_lower(name: &str, q: &str) -> Option<u8> {
    let mut best = None;
    let mut from = 0;
    while let Some(p) = name[from..].find(q) {
        let i = from + p;
        if i == 0 {
            return Some(0);
        }
        if !name[..i].chars().next_back().is_some_and(is_word_char) {
            return Some(1);
        }
        best = Some(2);
        from = i + name[i..].chars().next().map_or(1, char::len_utf8);
    }
    best
}

fn rank_ascii(name: &[u8], q: &[u8]) -> Option<u8> {
    if q.len() > name.len() {
        return None;
    }
    let first = q[0];
    let mut best = None;
    for i in 0..=name.len() - q.len() {
        if name[i].to_ascii_lowercase() != first {
            continue;
        }
        if name[i + 1..i + q.len()].iter().zip(&q[1..]).all(|(a, b)| a.to_ascii_lowercase() == *b) {
            if i == 0 {
                return Some(0);
            }
            if !name[i - 1].is_ascii_alphanumeric() {
                return Some(1);
            }
            best = Some(2);
        }
    }
    best
}

impl PartialOrd for Hit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Hit {
    fn cmp(&self, other: &Self) -> Ordering {
        self.rank.cmp(&other.rank).then(self.entry.cmp(&other.entry))
    }
}

#[cfg(test)]
mod tests;
