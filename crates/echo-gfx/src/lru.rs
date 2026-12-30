//! Tiny bounded LRU map. Caches here hold tens to hundreds of entries, so eviction
//! scans for the oldest tick instead of keeping a linked list.
use std::collections::HashMap;
use std::hash::Hash;

pub(crate) struct Lru<K, V> {
    cap: usize,
    tick: u64,
    map: HashMap<K, (u64, V)>,
}

impl<K: Hash + Eq + Clone, V> Lru<K, V> {
    pub fn new(cap: usize) -> Self {
        Lru { cap: cap.max(1), tick: 0, map: HashMap::new() }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn get(&mut self, k: &K) -> Option<&V> {
        self.tick += 1;
        let t = self.tick;
        self.map.get_mut(k).map(|e| {
            e.0 = t;
            &e.1
        })
    }

    pub fn insert(&mut self, k: K, v: V) {
        self.tick += 1;
        if !self.map.contains_key(&k) && self.map.len() >= self.cap {
            if let Some(old) = self.map.iter().min_by_key(|(_, e)| e.0).map(|(k, _)| k.clone()) {
                self.map.remove(&old);
            }
        }
        self.map.insert(k, (self.tick, v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used() {
        let mut l = Lru::new(2);
        l.insert("a", 1);
        l.insert("b", 2);
        assert_eq!(l.get(&"a"), Some(&1)); // a is now newer than b
        l.insert("c", 3);
        assert_eq!(l.len(), 2);
        assert!(l.get(&"b").is_none());
        assert_eq!(l.get(&"a"), Some(&1));
        assert_eq!(l.get(&"c"), Some(&3));
    }

    #[test]
    fn overwrite_does_not_evict() {
        let mut l = Lru::new(2);
        l.insert(1, "x");
        l.insert(2, "y");
        l.insert(1, "z");
        assert_eq!(l.len(), 2);
        assert_eq!(l.get(&2), Some(&"y"));
        assert_eq!(l.get(&1), Some(&"z"));
    }

    #[test]
    fn never_grows_past_cap() {
        let mut l = Lru::new(8);
        for i in 0..1000 {
            l.insert(i, i);
        }
        assert_eq!(l.len(), 8);
    }
}
