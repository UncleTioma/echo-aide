//! File index walker and service.
//!
//! Freshness is by periodic full rescan *on use*, not `ReadDirectoryChangesW`: watching the whole
//! profile and data drives would wake Echo on every temp file and still needs a full rescan after a
//! buffer overflow. Here nothing runs while nobody searches: a search on a stale cache starts one
//! background walk, and after 10 idle minutes the snapshot is dropped: the thread that searches
//! waits for its requests with [`next_request`].

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use echo_core::file_index::{
    is_ignored_dir, is_path_excluded, load_from_path, save_to_path, DirId, Index, IndexBuilder, IndexSlot,
    CACHE_INTERVAL, IDLE_UNLOAD, MAX_DEPTH, QUERY_LIMIT,
};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Videos,
};

use super::sys::{env_path, is_fixed_drive, known_folder, wide};

const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_REPARSE: u32 = 0x400;
/// FILETIME of 1970-01-01 (100 ns units since 1601).
const EPOCH_DIFF: u64 = 116_444_736_000_000_000;

/// Profile folders (following OneDrive redirection), OneDrive and every fixed drive but C:.
pub fn default_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        let key = p.to_string_lossy().to_lowercase();
        if p.is_dir() && !roots.iter().any(|r: &PathBuf| r.to_string_lossy().to_lowercase() == key) {
            roots.push(p);
        }
    };
    for id in [
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Pictures,
        &FOLDERID_Videos,
        &FOLDERID_Music,
    ] {
        if let Some(p) = known_folder(id) {
            add(p);
        }
    }
    if let Some(home) = env_path("USERPROFILE") {
        for d in ["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music", "OneDrive"] {
            add(home.join(d));
        }
    }
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(dir) = env_path(var) {
            add(dir);
        }
    }
    for letter in b'D'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        if is_fixed_drive(&drive) {
            add(PathBuf::from(drive));
        }
    }
    roots
}

/// Junctions and symlinks are never followed (loops, escape to network shares); cloud
/// placeholders (OneDrive) are ordinary entries.
fn is_skipped_reparse(path: &Path, attributes: u32) -> bool {
    if attributes & ATTR_REPARSE == 0 {
        return false;
    }
    let w = wide(&path.to_string_lossy());
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `w` is NUL-terminated; the find handle is closed right away.
    let tag = unsafe {
        match FindFirstFileW(PCWSTR(w.as_ptr()), &mut data) {
            Ok(h) => {
                let _ = FindClose(h);
                data.dwReserved0
            }
            Err(_) => return true,
        }
    };
    let cloud = tag & 0xffff_0fff == 0x9000_001a;
    !cloud && tag & 0x2000_0000 != 0
}

fn unix_secs(filetime: u64) -> i64 {
    (filetime.saturating_sub(EPOCH_DIFF) / 10_000_000) as i64
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

struct Walk<'a> {
    builder: IndexBuilder,
    exclusions: &'a [String],
    /// Roots still to come (lower case), and those the walk has already been through. Only roots
    /// can be met twice, since junctions are not followed, so no other path is remembered.
    roots: std::collections::HashSet<String>,
    seen: std::collections::HashSet<String>,
    cancel: &'a AtomicBool,
}

impl Walk<'_> {
    /// False for a root that was walked already; a root met for the first time is remembered.
    fn first_visit(&mut self, path: &Path) -> bool {
        if self.roots.is_empty() {
            return true;
        }
        let key = path.to_string_lossy().to_lowercase();
        !self.roots.contains(&key) || self.seen.insert(key)
    }

    fn dir(&mut self, path: &Path, id: DirId, depth: u32) {
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        let Ok(read) = std::fs::read_dir(path) else { return }; // access denied is normal
        for child in read.flatten() {
            let name_os = child.file_name();
            let Some(name) = name_os.to_str() else { continue };
            // FindNextFile data: no extra system call per entry.
            let Ok(meta) = child.metadata() else { continue };
            let attrs = meta.file_attributes();
            let is_dir = attrs & ATTR_DIRECTORY != 0;
            if is_dir && is_ignored_dir(name) {
                continue;
            }
            let full = child.path();
            if !self.exclusions.is_empty() && is_path_excluded(&full.to_string_lossy(), self.exclusions) {
                continue;
            }
            if is_skipped_reparse(&full, attrs) {
                continue;
            }
            let mtime = unix_secs(meta.last_write_time());
            if !is_dir {
                self.builder.add_file(id, name, mtime);
            } else if let Some(sub) = self.builder.add_dir(id, name, mtime) {
                if depth < MAX_DEPTH && self.first_visit(&full) {
                    self.dir(&full, sub, depth + 1);
                }
            }
        }
    }
}

/// Walk `roots` into a new index. A root already reached through an earlier (shorter) root is
/// skipped, so nothing is listed twice. `None` when cancelled.
pub fn scan(roots: &[PathBuf], exclusions: &[String], cancel: &AtomicBool) -> Option<Index> {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let mut walk = Walk {
        builder: IndexBuilder::new(),
        exclusions,
        roots: roots.iter().map(|r| norm(r)).collect(),
        seen: Default::default(),
        cancel,
    };
    let mut ordered: Vec<&PathBuf> = roots.iter().collect();
    ordered.sort_by_key(|p| norm(p).len());
    for root in ordered {
        let key = norm(root);
        let text = root.to_string_lossy();
        if walk.seen.contains(&key) || is_path_excluded(&text, exclusions) {
            continue;
        }
        if root.file_name().and_then(|n| n.to_str()).is_some_and(is_ignored_dir) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(root) else { continue };
        if is_skipped_reparse(root, meta.file_attributes()) {
            continue;
        }
        walk.seen.insert(key);
        // "D:\" keeps no trailing separator: paths are joined with one.
        if let Some(id) = walk.builder.add_root(text.trim_end_matches('\\')) {
            walk.dir(root, id, 0);
        }
    }
    (!cancel.load(Ordering::Relaxed)).then(|| walk.builder.finish(now_secs()))
}

#[derive(Clone, Debug)]
pub struct FileHit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub modified_secs: u32,
    pub rank: u8,
}

/// Materialise the best hits of a snapshot (paths are only built for these).
pub fn hits(index: &Index, queries: &[&str], limit: usize) -> Vec<FileHit> {
    index
        .search(queries, limit)
        .into_iter()
        .map(|h| FileHit {
            path: index.path(h.entry),
            name: index.name(h.entry).to_string(),
            is_dir: index.is_dir(h.entry),
            modified_secs: index.mtime(h.entry),
            rank: h.rank,
        })
        .collect()
}

struct Shared {
    cache: PathBuf,
    roots: Vec<PathBuf>,
    exclusions: Vec<String>,
    started: Instant,
    cancel: AtomicBool,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    slot: IndexSlot,
    scanning: bool,
    worker: Option<JoinHandle<()>>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        // A panicked scan thread must not take the search down with it.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Lazy, self-refreshing file index. Cheap to create: nothing is read until the first search.
pub struct FileIndexService {
    shared: Arc<Shared>,
}

impl FileIndexService {
    pub fn new(cache: PathBuf, roots: Vec<PathBuf>, exclusions: Vec<String>) -> Self {
        Self {
            shared: Arc::new(Shared {
                cache,
                roots,
                exclusions,
                started: Instant::now(),
                cancel: AtomicBool::new(false),
                state: Mutex::default(),
            }),
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.shared.state().slot.is_loaded()
    }

    pub fn is_scanning(&self) -> bool {
        self.shared.state().scanning
    }

    /// The snapshot to search. Loads the cache after an unload; starts a background rescan when
    /// there is no cache or it is older than [`CACHE_INTERVAL`]. `None` while there is nothing
    /// to search yet (the caller shows other results meanwhile).
    pub fn snapshot(&self) -> Option<Arc<Index>> {
        let now = self.shared.started.elapsed();
        let mut state = self.shared.state();
        if !state.slot.is_loaded() {
            if let Ok(index) = load_from_path(&self.shared.cache) {
                state.slot.set(index, now);
            }
        }
        let snapshot = state.slot.get(now);
        let stale =
            snapshot.as_ref().is_none_or(|i| now_secs().saturating_sub(i.scanned_at()) >= CACHE_INTERVAL.as_secs());
        if stale && !state.scanning {
            self.start_scan(&mut state);
        }
        snapshot
    }

    pub fn search(&self, queries: &[&str]) -> Option<Vec<FileHit>> {
        let index = self.snapshot()?;
        let mut found = hits(&index, queries, QUERY_LIMIT);
        // A cache written before an exclusion was added still lists those files.
        found.retain(|h| !is_path_excluded(&h.path, &self.shared.exclusions));
        Some(found)
    }

    /// Drop the snapshot if nothing searched for [`IDLE_UNLOAD`]. Returns when to call again
    /// (`None`: nothing loaded or about to be, no timer needed).
    pub fn maintain(&self) -> Option<Duration> {
        self.maintain_after(IDLE_UNLOAD)
    }

    fn maintain_after(&self, idle: Duration) -> Option<Duration> {
        let now = self.shared.started.elapsed();
        let mut state = self.shared.state();
        state.slot.unload_if_idle(now, idle);
        // A first scan publishes while its searcher waits, so the timer has to run already.
        state.slot.unload_in(now, idle).or(state.scanning.then_some(idle))
    }

    /// Forget the snapshot now; the next search loads the cache again. A running scan goes on
    /// and still saves its result.
    pub fn unload(&self) {
        self.shared.state().slot.unload_if_idle(self.shared.started.elapsed(), Duration::ZERO);
    }

    /// Block until a running background scan ends (probe and tests).
    pub fn wait(&self) {
        let worker = self.shared.state().worker.take();
        if let Some(w) = worker {
            let _ = w.join();
        }
    }

    fn start_scan(&self, state: &mut State) {
        state.scanning = true;
        // A scan started with nothing loaded (first run) publishes its result; a refresh only
        // replaces a snapshot that is still there, so an unloaded index stays unloaded.
        let first = !state.slot.is_loaded();
        let shared = self.shared.clone();
        let spawned = std::thread::Builder::new().name("echo-file-index".into()).spawn(move || {
            // SAFETY: changes the priority of the current thread only.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
            }
            if let Some(index) = scan(&shared.roots, &shared.exclusions, &shared.cancel) {
                let _ = save_to_path(&shared.cache, &index);
                let now = shared.started.elapsed();
                let mut state = shared.state();
                if state.slot.is_loaded() {
                    state.slot.replace(index);
                } else if first {
                    state.slot.set(index, now);
                }
            }
            shared.state().scanning = false;
            crate::uiloop::post(crate::uiloop::Event::FileIndexReady);
            // SAFETY: as above.
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
        });
        match spawned {
            Ok(w) => state.worker = Some(w),
            Err(_) => state.scanning = false,
        }
    }
}

/// The next request of a searching thread; `None` when the sender is gone. While a snapshot is
/// loaded it wakes once, after [`IDLE_UNLOAD`] without a search, to drop it (and as often while a
/// scan that may load one is running); else it just waits.
pub fn next_request<T>(requests: &Receiver<T>, service: Option<&FileIndexService>) -> Option<T> {
    next_request_after(requests, service, IDLE_UNLOAD)
}

fn next_request_after<T>(requests: &Receiver<T>, service: Option<&FileIndexService>, idle: Duration) -> Option<T> {
    loop {
        let Some(wait) = service.and_then(|s| s.maintain_after(idle)) else { return requests.recv().ok() };
        match requests.recv_timeout(wait) {
            Ok(request) => return Some(request),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

impl Drop for FileIndexService {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
        self.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("echo-walk-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for f in ["Documents/report.txt", "Documents/sub/photo.png", "node_modules/x/skip.js", "Secret/hidden.txt"] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"x").unwrap();
        }
        d
    }

    fn names(i: &Index, q: &str) -> Vec<String> {
        hits(i, &[q], 50).into_iter().map(|h| h.name).collect()
    }

    #[test]
    fn walk_skips_ignored_and_excluded_and_dedupes_roots() {
        let d = tree("walk");
        let ex = vec![d.join("Secret").to_string_lossy().into_owned()];
        let roots = [d.join("Documents"), d.clone()];
        let i = scan(&roots, &ex, &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&i, "report"), ["report.txt"]);
        assert!(names(&i, "skip").is_empty() && names(&i, "hidden").is_empty());
        let hit = &hits(&i, &["photo"], 1)[0];
        assert_eq!(Path::new(&hit.path), d.join(r"Documents\sub\photo.png"));
        assert!(hit.modified_secs > 1_600_000_000);
        assert!(scan(&roots, &ex, &AtomicBool::new(true)).is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_nested_root_is_listed_once() {
        let d = tree("nested");
        let roots = [d.join(r"Documents\sub"), d.clone(), d.join("Documents")];
        let i = scan(&roots, &[], &AtomicBool::new(false)).unwrap();
        assert_eq!(names(&i, "photo"), ["photo.png"]);
        assert_eq!(names(&i, "report"), ["report.txt"]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_waiting_searcher_drops_the_idle_snapshot_and_unload_keeps_the_cache() {
        let d = tree("idle");
        let cache = d.with_extension("bin");
        let svc = FileIndexService::new(cache.clone(), vec![d.clone()], Vec::new());
        assert!(svc.search(&["report"]).is_none());
        svc.wait();
        assert!(svc.is_loaded());
        let (tx, rx) = std::sync::mpsc::channel::<u8>();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            tx.send(7).unwrap();
        });
        assert_eq!(next_request_after(&rx, Some(&svc), Duration::from_millis(50)), Some(7));
        assert!(!svc.is_loaded(), "dropped while waiting");
        assert!(svc.maintain().is_none(), "nothing loaded: no timer");
        sender.join().unwrap();
        assert_eq!(next_request_after(&rx, Some(&svc), Duration::from_millis(50)), None);
        assert_eq!(svc.search(&["photo"]).unwrap().len(), 1);
        svc.unload();
        assert!(!svc.is_loaded() && !svc.is_scanning());
        assert_eq!(svc.search(&["photo"]).unwrap().len(), 1);
        drop(svc);
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_file(cache);
    }

    #[test]
    fn a_first_scan_published_to_a_waiting_searcher_is_dropped_when_idle() {
        let d = tree("late");
        let svc = FileIndexService::new(d.with_extension("bin"), vec![d.clone()], Vec::new());
        // The first scan is still running when the popup closes and the searcher goes to wait.
        svc.shared.state().scanning = true;
        svc.unload();
        let (tx, rx) = std::sync::mpsc::channel::<u8>();
        std::thread::scope(|scope| {
            let publisher = scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(200));
                let index = scan(&svc.shared.roots, &[], &AtomicBool::new(false)).unwrap();
                {
                    let mut state = svc.shared.state();
                    state.slot.set(index, svc.shared.started.elapsed());
                    state.scanning = false;
                }
                let deadline = Instant::now() + Duration::from_secs(30);
                while svc.is_loaded() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let dropped = !svc.is_loaded();
                tx.send(7).unwrap();
                dropped
            });
            assert_eq!(next_request_after(&rx, Some(&svc), Duration::from_millis(50)), Some(7));
            assert!(publisher.join().unwrap(), "published while waiting and never dropped");
        });
        assert!(svc.maintain().is_none(), "nothing loaded or scanning: no timer");
        drop(svc);
        let _ = std::fs::remove_dir_all(d);
    }

    /// The cache does not hold the exclusions it was made with: it loads, and the first rescan of
    /// an old one finds what was left out.
    #[test]
    fn a_cache_made_with_an_exclusion_heals_without_it() {
        let d = tree("unexcluded");
        let cache = d.with_extension("bin");
        // As a scan without Documents left it, an hour ago.
        let mut old = IndexBuilder::new();
        let root = old.add_root(&d.to_string_lossy()).unwrap();
        old.add_file(root, "report.txt", 0);
        save_to_path(&cache, &old.finish(now_secs() - 3600)).unwrap();
        let svc = FileIndexService::new(cache.clone(), vec![d.clone()], Vec::new());
        assert!(svc.search(&["photo"]).expect("the old cache loads").is_empty());
        svc.wait();
        assert_eq!(svc.search(&["photo"]).unwrap().len(), 1);
        drop(svc);
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_file(cache);
    }

    #[test]
    fn service_scans_then_loads_from_cache_without_rescan() {
        let d = tree("service");
        let cache = d.with_extension("bin");
        let svc = FileIndexService::new(cache.clone(), vec![d.clone()], Vec::new());
        assert!(svc.search(&["report"]).is_none()); // nothing yet: starts the scan
        svc.wait();
        assert_eq!(svc.search(&["report"]).unwrap()[0].name, "report.txt");
        assert!(svc.maintain().is_some());
        drop(svc);
        // a second run finds the fresh cache and does not scan
        let svc = FileIndexService::new(cache.clone(), vec![d.clone()], Vec::new());
        assert_eq!(svc.search(&["photo"]).unwrap().len(), 1);
        assert!(!svc.is_scanning());
        drop(svc);
        // an exclusion added after the cache was written applies at once
        let secret = vec![d.join("Documents").to_string_lossy().into_owned()];
        let svc = FileIndexService::new(cache.clone(), vec![d.clone()], secret);
        assert!(svc.search(&["photo"]).unwrap().is_empty());
        drop(svc);
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_file(cache);
    }
}
