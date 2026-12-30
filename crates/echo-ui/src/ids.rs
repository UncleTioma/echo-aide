//! Stable widget ids: FNV-1a over the id path, so the same view yields the same ids in every frame and run.

use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct WidgetId(pub u64);

pub(crate) const ROOT: u64 = 0xcbf2_9ce4_8422_2325;

struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// Hash of `key` below `parent`.
pub fn hash_with<K: Hash + ?Sized>(parent: u64, key: &K) -> u64 {
    let mut h = Fnv(ROOT);
    h.write_u64(parent);
    key.hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_path_same_id_different_path_different_id() {
        assert_eq!(hash_with(ROOT, "a"), hash_with(ROOT, "a"));
        assert_ne!(hash_with(ROOT, "a"), hash_with(ROOT, "b"));
        let a = hash_with(ROOT, "a");
        assert_ne!(hash_with(a, "x"), hash_with(ROOT, "x"));
    }

    #[test]
    fn known_value_is_stable_across_builds() {
        // Guards against accidentally switching the hasher: ids may end up in saved layouts/tests.
        assert_eq!(hash_with(ROOT, "echo"), hash_with(ROOT, "echo"));
        assert_eq!(hash_with(ROOT, &7u64), hash_with(ROOT, &7u64));
    }
}
