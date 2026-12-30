//! The history and the shelf as the one list the window shows. On disk they stay apart: what the
//! limits, the expiry and "Clear" do to the history never reaches the shelf.

use std::cmp::Reverse;
use std::collections::HashMap;

use super::{Entry, Filter, List};

/// Where one thing lies: the id it has in the history, on the shelf, or in both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub history: Option<u64>,
    pub shelf: Option<u64>,
}

#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub entry: &'a Entry,
    pub place: Place,
    /// The later of the two when it lies in both.
    pub at: i64,
    pub pinned: bool,
}

impl Item<'_> {
    /// The entry as the window shows it.
    pub fn whole(&self) -> Entry {
        Entry { at: self.at, pinned: self.pinned, ..self.entry.clone() }
    }
}

/// Pinned ones first, then the newest; the same content is one item. `history` is `None` while it is off.
pub fn merge<'a>(history: Option<&'a List>, shelf: &'a List) -> Vec<Item<'a>> {
    let item = |entry: &'a Entry, place| Item { entry, place, at: entry.at, pinned: entry.pinned };
    let copied = history.into_iter().flat_map(|l| &l.entries);
    let mut items: Vec<Item> = copied.map(|e| item(e, Place { history: Some(e.id), shelf: None })).collect();
    let known: HashMap<u128, usize> = items.iter().enumerate().map(|(i, item)| (item.entry.hash, i)).collect();
    for e in &shelf.entries {
        match known.get(&e.hash) {
            Some(&i) => {
                let both = &mut items[i];
                both.place.shelf = Some(e.id);
                both.at = both.at.max(e.at);
                both.pinned |= e.pinned;
            }
            None => items.push(item(e, Place { history: None, shelf: Some(e.id) })),
        }
    }
    items.sort_by_key(|i| (!i.pinned, Reverse(i.at)));
    items
}

/// Keeps what fits the filter and every word of `query`.
pub fn search(items: &mut Vec<Item>, query: &str, filter: Filter) {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    items.retain(|i| filter.takes(i.entry.kind(), i.place.shelf.is_some()) && i.entry.matches(&words));
}
