//! Icon caches: a small bounded LRU in memory and raw bitmaps on disk under `<data dir>\icons`.
//! The key contains size and modification time, so a changed program misses naturally.

use super::IconBitmap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8; 4] = b"EIC1";
const MAX_SIDE: u32 = 1024;

/// FNV-1a, stable across builds (names cache files).
pub fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Size and modification time of a file, part of the key; `None` when it is gone.
pub fn stamp(path: &Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(path).ok()?;
    let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    Some((m.len(), t))
}

fn file_of(dir: &Path, key: u64) -> PathBuf {
    dir.join(format!("{key:016x}.eic"))
}

pub fn read(dir: &Path, key: u64) -> Option<IconBitmap> {
    decode(&std::fs::read(file_of(dir, key)).ok()?)
}

fn decode(data: &[u8]) -> Option<IconBitmap> {
    if data.len() < 12 || &data[..4] != MAGIC {
        return None;
    }
    let width = u32::from_le_bytes(data[4..8].try_into().ok()?);
    let height = u32::from_le_bytes(data[8..12].try_into().ok()?);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let bgra = data[12..].to_vec();
    (bgra.len() == (width * height * 4) as usize).then_some(IconBitmap { width, height, bgra })
}

/// Best effort: a failed write only means the icon is extracted again next time.
pub fn write(dir: &Path, key: u64, b: &IconBitmap) {
    let mut data = Vec::with_capacity(12 + b.bgra.len());
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&b.width.to_le_bytes());
    data.extend_from_slice(&b.height.to_le_bytes());
    data.extend_from_slice(&b.bgra);
    let tmp = dir.join(format!("{key:016x}.{}.tmp", std::process::id()));
    let ok = std::fs::create_dir_all(dir).is_ok()
        && std::fs::write(&tmp, &data).is_ok()
        && std::fs::rename(&tmp, file_of(dir, key)).is_ok();
    if !ok {
        let _ = std::fs::remove_file(tmp);
    }
}

/// Deletes the oldest cache files until the directory holds at most `max_bytes`.
pub fn prune(dir: &Path, max_bytes: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "eic" || x == "tmp"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= len;
        }
    }
}

/// Least-recently-used map bounded by the bytes of the bitmaps it holds.
pub struct Lru {
    budget: usize,
    bytes: usize,
    tick: u64,
    map: HashMap<u64, (Arc<IconBitmap>, u64)>,
}

impl Lru {
    pub fn new(budget: usize) -> Lru {
        Lru { budget, bytes: 0, tick: 0, map: HashMap::new() }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn get(&mut self, key: u64) -> Option<Arc<IconBitmap>> {
        self.tick += 1;
        let e = self.map.get_mut(&key)?;
        e.1 = self.tick;
        Some(e.0.clone())
    }

    pub fn put(&mut self, key: u64, b: Arc<IconBitmap>) {
        let size = b.bgra.len();
        if size > self.budget {
            return;
        }
        self.tick += 1;
        if let Some(old) = self.map.insert(key, (b, self.tick)) {
            self.bytes -= old.0.bgra.len();
        }
        self.bytes += size;
        while self.bytes > self.budget {
            let Some(oldest) = self.map.iter().min_by_key(|(_, v)| v.1).map(|(k, _)| *k) else { break };
            if let Some(v) = self.map.remove(&oldest) {
                self.bytes -= v.0.bgra.len();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp(side: u32, v: u8) -> IconBitmap {
        IconBitmap { width: side, height: side, bgra: vec![v; (side * side * 4) as usize] }
    }

    #[test]
    fn lru_evicts_least_recently_used_within_budget() {
        let mut l = Lru::new(3 * 64);
        for k in 1..=3 {
            l.put(k, Arc::new(bmp(4, k as u8)));
        }
        assert!(l.get(1).is_some());
        l.put(4, Arc::new(bmp(4, 4)));
        assert!(l.get(2).is_none(), "2 was the oldest");
        assert!(l.get(1).is_some() && l.get(3).is_some() && l.get(4).is_some());
        assert_eq!(l.bytes(), 3 * 64);
        l.put(4, Arc::new(bmp(4, 9)));
        assert_eq!(l.bytes(), 3 * 64);
        l.put(5, Arc::new(bmp(32, 1)));
        assert!(l.get(5).is_none(), "larger than the whole budget");
    }

    #[test]
    fn disk_round_trip_and_damage() {
        let dir = std::env::temp_dir().join(format!("echo-icon-cache-test-{}", std::process::id()));
        write(&dir, 7, &bmp(8, 3));
        assert_eq!(read(&dir, 7), Some(bmp(8, 3)));
        assert_eq!(read(&dir, 8), None);
        std::fs::write(dir.join(format!("{:016x}.eic", 9u64)), b"EIC1\x08\0\0\0\x08\0\0\0short").unwrap();
        assert_eq!(read(&dir, 9), None);
        prune(&dir, 0);
        assert_eq!(read(&dir, 7), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hash_is_stable() {
        assert_eq!(hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash("a"), 0xaf63_dc4c_8601_ec8c);
    }
}
