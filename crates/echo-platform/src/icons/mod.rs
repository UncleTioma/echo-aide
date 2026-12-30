//! Application icons as premultiplied BGRA: extracted straight from exe/ico/lnk files and AppX
//! package assets, cached on disk and in a bounded LRU. Blocking: call from a worker thread.

pub mod app;
pub mod appx;
pub mod bitmap;
pub mod cache;
pub mod extract;
pub mod lnk;
pub mod shell;
pub mod wic;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Default size of the in-memory cache.
pub const DEFAULT_MEMORY_BYTES: usize = 3 * 1024 * 1024;

/// Pixels, row by row from the top, 4 bytes each: blue, green, red, alpha (premultiplied).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Where an icon comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconSource {
    /// Icon `index` of an exe, dll or ico file.
    File { path: PathBuf, index: i32 },
    /// A shortcut: its icon location, else its AUMID logo, else its target.
    Lnk(PathBuf),
    /// A packaged app `Family!AppId`.
    Aumid(String),
}

impl IconSource {
    /// The source for a launch target or exe path as stored in pins.
    pub fn from_target(target: &str) -> IconSource {
        if let Some(aumid) = target.strip_prefix("shell:AppsFolder\\") {
            return IconSource::Aumid(aumid.to_string());
        }
        if target.to_lowercase().ends_with(".lnk") {
            return IconSource::Lnk(PathBuf::from(target));
        }
        IconSource::File { path: PathBuf::from(target), index: 0 }
    }
}

pub struct IconService {
    dir: PathBuf,
    memory: Mutex<cache::Lru>,
}

impl IconService {
    /// Disk cache in `<data_dir>\icons`.
    pub fn new(data_dir: &Path, memory_bytes: usize) -> IconService {
        IconService { dir: data_dir.join("icons"), memory: Mutex::new(cache::Lru::new(memory_bytes)) }
    }

    pub fn memory_bytes(&self) -> usize {
        self.memory.lock().map_or(0, |m| m.bytes())
    }

    /// Trims the disk cache (call once in a while, off the UI thread).
    pub fn prune_disk(&self, max_bytes: u64) {
        cache::prune(&self.dir, max_bytes);
    }

    /// The icon at about `px` pixels for a `dark` or light bar; `None` when the source has none
    /// (the caller then falls back to [`bitmap::window_icon`]).
    pub fn get(&self, source: &IconSource, px: u32, dark: bool) -> Option<Arc<IconBitmap>> {
        match source {
            IconSource::File { path, index } => {
                self.cached(path, &format!("file|{index}|{px}"), || extract::from_file(path, *index, px))
            }
            IconSource::Aumid(aumid) => {
                let logo = extract::aumid_logo(aumid, px, dark)?;
                self.picture(&logo, px)
            }
            IconSource::Lnk(path) => self.link_icon(&lnk::read(path)?, px, dark, &|_| true),
        }
    }

    /// The icon of a shortcut already read; `may_read` can keep it off a file.
    pub(crate) fn link_icon(
        &self,
        info: &lnk::LnkInfo,
        px: u32,
        dark: bool,
        may_read: &dyn Fn(&Path) -> bool,
    ) -> Option<Arc<IconBitmap>> {
        let file = |p: &str, index| {
            let path = lnk::icon_file(p, |f| f.is_file())?;
            may_read(&path).then(|| self.get(&IconSource::File { path, index }, px, dark))?
        };
        file(&info.icon_path, info.icon_index)
            .or_else(|| {
                // A packaged app's exe may carry no icon; its logo is the right one anyway.
                if info.aumid.is_empty() {
                    return None;
                }
                self.get(&IconSource::Aumid(info.aumid.clone()), px, dark)
            })
            .or_else(|| file(&info.target, 0))
    }

    /// A picture file scaled down to `px`.
    pub(crate) fn picture(&self, path: &Path, px: u32) -> Option<Arc<IconBitmap>> {
        self.cached(path, &format!("img|{px}"), || extract::from_image(path, px))
    }

    fn cached(&self, path: &Path, variant: &str, make: impl FnOnce() -> Option<IconBitmap>) -> Option<Arc<IconBitmap>> {
        let (len, modified) = cache::stamp(path)?;
        let key = cache::hash(&format!("{variant}|{}|{len}|{modified}", path.to_string_lossy().to_lowercase()));
        if let Some(b) = self.memory.lock().ok().and_then(|mut m| m.get(key)) {
            return Some(b);
        }
        let b = match cache::read(&self.dir, key) {
            Some(b) => b,
            None => {
                let b = make()?;
                cache::write(&self.dir, key, &b);
                b
            }
        };
        let b = Arc::new(b);
        if let Ok(mut m) = self.memory.lock() {
            m.put(key, b.clone());
        }
        Some(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_from_target() {
        assert_eq!(IconSource::from_target(r"shell:AppsFolder\A_b!C"), IconSource::Aumid("A_b!C".into()));
        assert_eq!(IconSource::from_target(r"C:\x\y.LNK"), IconSource::Lnk(r"C:\x\y.LNK".into()));
        assert_eq!(IconSource::from_target(r"C:\a.exe"), IconSource::File { path: r"C:\a.exe".into(), index: 0 });
    }

    #[test]
    fn extracts_from_a_system_exe_and_reuses_the_cache() {
        let dir = std::env::temp_dir().join(format!("echo-icon-svc-test-{}", std::process::id()));
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let src = IconSource::File { path: Path::new(&windir).join("explorer.exe"), index: 0 };
        let svc = IconService::new(&dir, DEFAULT_MEMORY_BYTES);
        let a = svc.get(&src, 48, true).expect("explorer has an icon");
        assert_eq!((a.width, a.height), (48, 48));
        assert!(a.bgra.as_chunks::<4>().0.iter().any(|p| p[3] == 255), "something is opaque");
        assert!(a.bgra.as_chunks::<4>().0.iter().any(|p| p[3] == 0), "background is transparent");
        assert!(
            a.bgra.as_chunks::<4>().0.iter().all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]),
            "premultiplied"
        );
        assert!(Arc::ptr_eq(&a, &svc.get(&src, 48, true).unwrap()));
        // A second service reads the same pixels back from disk.
        assert_eq!(*IconService::new(&dir, DEFAULT_MEMORY_BYTES).get(&src, 48, true).unwrap(), *a);
        let _ = std::fs::remove_dir_all(dir);
    }
}
