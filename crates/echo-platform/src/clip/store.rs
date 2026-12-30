//! Entries on disk, encrypted for the current Windows user. One index with everything a list needs,
//! and beside it per entry: `<id>.bin` (picture or long text), `<id>.rich`, `<id>.thumb`.

use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use echo_core::clip::{Body, Entry, List};
use windows::core::w;
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::warn;

pub trait Crypt: Send + Sync {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>>;
    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>>;
}

/// Windows' own encryption with the user's logon key.
pub struct Dpapi;

fn blob(bytes: &[u8]) -> Option<CRYPT_INTEGER_BLOB> {
    Some(CRYPT_INTEGER_BLOB { cbData: u32::try_from(bytes.len()).ok()?, pbData: bytes.as_ptr().cast_mut() })
}

fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    // SAFETY: a successful DPAPI call gives `cbData` bytes from LocalAlloc, freed here once.
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        bytes
    }
}

impl Crypt for Dpapi {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: input and output blobs are valid for the call, which does not write to the input.
        unsafe { CryptProtectData(&blob(plain)?, w!("Echo"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .ok()?;
        Some(take(out))
    }

    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        let mut out = CRYPT_INTEGER_BLOB::default();
        // SAFETY: as above.
        unsafe { CryptUnprotectData(&blob(sealed)?, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out) }
            .ok()?;
        Some(take(out))
    }
}

#[derive(Clone, Copy)]
pub enum Part {
    /// The original picture or the whole of a long text.
    Data,
    Rich,
    Thumb,
}

impl Part {
    fn ext(self) -> &'static str {
        match self {
            Part::Data => "bin",
            Part::Rich => "rich",
            Part::Thumb => "thumb",
        }
    }
}

/// Waits between attempts, milliseconds: a scanner lets go of a file in a moment, and right after
/// logon the keys of DPAPI may take a little longer.
#[cfg(not(test))]
const READ_AGAIN: &[u64] = &[50, 200, 500];
#[cfg(not(test))]
const OPEN_AGAIN: &[u64] = &[200, 500, 1000, 2000, 4000];
#[cfg(test)]
const READ_AGAIN: &[u64] = &[1, 1];
#[cfg(test)]
const OPEN_AGAIN: &[u64] = &[1, 1];

/// What was found at the start.
pub enum Loaded {
    Ready(List),
    /// The list was damaged and lies aside now.
    Damaged,
    /// The list is there but cannot be read now. Nothing on the disk may change.
    Locked,
}

pub struct Store {
    dir: PathBuf,
    crypt: Arc<dyn Crypt>,
    /// Milliseconds. What was made since belongs to this run: a drop may be copying into it.
    since: i64,
    /// What is kept here lives for a limited time, so a damaged list is worth no more than that.
    expiring: bool,
}

/// `f` once, and again after each wait while it gives nothing.
fn again<T>(waits: &[u64], mut f: impl FnMut() -> Option<T>) -> Option<T> {
    waits.iter().map(Some).chain([None]).find_map(|wait| {
        let got = f();
        if let (None, Some(ms)) = (&got, wait) {
            std::thread::sleep(Duration::from_millis(*ms));
        }
        got
    })
}

impl Store {
    pub fn new(dir: PathBuf, crypt: Arc<dyn Crypt>) -> Store {
        Store { dir, crypt, since: super::listen::now_ms(), expiring: false }
    }

    pub fn expiring(self) -> Store {
        Store { expiring: true, ..self }
    }

    fn index(&self) -> PathBuf {
        self.dir.join("index.bin")
    }

    fn part(&self, id: u64, part: Part) -> PathBuf {
        self.dir.join(format!("{id}.{}", part.ext()))
    }

    /// Echo's own copies of dropped files, one folder per drop.
    pub fn files_dir(&self) -> PathBuf {
        self.dir.join("files")
    }

    /// The saved list. Only a file that is not there means that nothing is.
    pub fn load(&self) -> Loaded {
        let read = again(READ_AGAIN, || match fs::read(self.index()) {
            Ok(sealed) => Some(Some(sealed)),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(None),
            Err(_) => None,
        });
        let sealed = match read {
            None => return Loaded::Locked,
            Some(Some(sealed)) => sealed,
            // Dropped pictures and copies of dropped files may be the only ones there are.
            Some(None) if !self.expiring && self.has_leftovers() => {
                warn!("shelf list missing, its files are set aside");
                return if self.set_aside() { Loaded::Damaged } else { Loaded::Locked };
            }
            Some(None) => {
                self.sweep(&List::default());
                return Loaded::Ready(List::default());
            }
        };
        let plain = again(OPEN_AGAIN, || self.crypt.open(&sealed));
        let Some(list) = plain.and_then(|plain| List::from_bytes(&plain)) else {
            warn!("clipboard list unreadable, set aside");
            return if self.set_aside() { Loaded::Damaged } else { Loaded::Locked };
        };
        self.sweep(&list);
        Loaded::Ready(list)
    }

    /// Folders of drops are called `<ms>-<n>`, and ids start at the time while the list is locked.
    fn is_new(&self, path: &Path) -> bool {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        name.split(['-', '.']).next().and_then(|ms| ms.parse::<i64>().ok()).is_some_and(|ms| ms >= self.since)
    }

    /// Echo's copies of dropped files and the parts of entries.
    fn copies(&self) -> Vec<PathBuf> {
        fs::read_dir(self.files_dir()).into_iter().flatten().flatten().map(|f| f.path()).collect()
    }

    fn parts(&self) -> Vec<PathBuf> {
        let files = fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|f| f.path());
        files.filter(|p| p.is_file() && p.file_stem().is_some_and(|s| s != "index")).collect()
    }

    fn has_leftovers(&self) -> bool {
        self.copies().iter().chain(&self.parts()).any(|p| !self.is_new(p))
    }

    /// Lists set aside, each with the time its days are counted from: `<name>-old-<ms>`.
    fn asides(&self) -> Vec<(i64, PathBuf)> {
        let (Some(parent), Some(name)) = (self.dir.parent(), self.dir.file_name()) else { return Vec::new() };
        let start = format!("{}-old-", name.to_string_lossy());
        let found = fs::read_dir(parent).into_iter().flatten().flatten().filter_map(|f| {
            let at = f.file_name().to_str()?.strip_prefix(&start)?.parse().ok()?;
            Some((at, f.path()))
        });
        found.collect()
    }

    /// Moves the whole folder out of the way; one such is kept. False when something holds it.
    fn set_aside(&self) -> bool {
        let before = self.asides();
        // What was copied can only be as new as the last save of its list.
        let saved = fs::metadata(self.index()).and_then(|m| m.modified()).ok().filter(|_| self.expiring);
        let saved = saved.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
        let mut at = saved.unwrap_or_else(super::listen::now_ms);
        while before.iter().any(|(old, _)| *old == at) {
            at += 1;
        }
        let mut name = self.dir.file_name().unwrap_or_default().to_os_string();
        name.push(format!("-old-{at}"));
        let to = self.dir.with_file_name(name);
        let ours: Vec<PathBuf> = self.copies().into_iter().chain(self.parts()).filter(|f| self.is_new(f)).collect();
        if again(READ_AGAIN, || fs::rename(&self.dir, &to).ok()).is_none() {
            return false;
        }
        for path in ours {
            let (Ok(inside), Some(parent)) = (path.strip_prefix(&self.dir), path.parent()) else { continue };
            let _ = fs::create_dir_all(parent);
            let _ = fs::rename(to.join(inside), &path);
        }
        for (_, old) in before {
            let _ = fs::remove_dir_all(old);
        }
        true
    }

    /// Deletes what was set aside `keep` milliseconds after its time. When the next is due.
    pub fn expire_aside(&self, now: i64, keep: i64) -> Option<i64> {
        let mut next = None;
        for (at, folder) in self.asides() {
            if at + keep > now || fs::remove_dir_all(&folder).is_err() && folder.exists() {
                // One that cannot be deleted now is tried again in a while.
                let due = (at + keep).max(now + 60_000);
                next = Some(next.map_or(due, |n: i64| n.min(due)));
            }
        }
        next
    }

    pub fn drop_aside(&self) {
        for (_, folder) in self.asides() {
            let _ = fs::remove_dir_all(folder);
        }
    }

    fn sweep(&self, list: &List) {
        let ids: HashSet<String> = list.entries.iter().map(|e| e.id.to_string()).collect();
        for path in self.parts() {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            if !ids.contains(stem) && !self.is_new(&path) {
                let _ = fs::remove_file(&path);
            }
        }
        let used: HashSet<PathBuf> = list.entries.iter().flat_map(|e| self.own_folders(e)).collect();
        for dir in self.copies() {
            if !used.contains(&dir) && !self.is_new(&dir) {
                let _ = fs::remove_dir_all(dir);
            }
        }
    }

    pub fn save(&self, list: &List) -> bool {
        self.save_bytes(&list.to_bytes())
    }

    pub fn save_bytes(&self, plain: &[u8]) -> bool {
        let saved = self.write(&self.index(), plain);
        if !saved {
            warn!("clipboard list not saved");
        }
        saved
    }

    fn write(&self, path: &Path, plain: &[u8]) -> bool {
        let Some(sealed) = self.crypt.seal(plain) else { return false };
        let temp = path.with_extension("tmp");
        // On the disk before the name changes, or a power cut leaves an empty file under it.
        let written = || fs::File::create(&temp).and_then(|mut f| f.write_all(&sealed).and_then(|()| f.sync_all()));
        let done = fs::create_dir_all(&self.dir).is_ok()
            && written().is_ok()
            && again(READ_AGAIN, || fs::rename(&temp, path).ok()).is_some();
        if !done {
            let _ = fs::remove_file(&temp);
        }
        done
    }

    pub fn put(&self, id: u64, part: Part, plain: &[u8]) -> bool {
        self.write(&self.part(id, part), plain)
    }

    pub fn get(&self, id: u64, part: Part) -> Option<Vec<u8>> {
        self.crypt.open(&fs::read(self.part(id, part)).ok()?)
    }

    pub fn remove_part(&self, id: u64, part: Part) {
        let _ = fs::remove_file(self.part(id, part));
    }

    /// Folders under [`Self::files_dir`] that hold this entry's own copies. A path elsewhere is
    /// the user's file, whatever the entry says.
    fn own_folders(&self, entry: &Entry) -> Vec<PathBuf> {
        let Body::Files(files) = &entry.body else { return Vec::new() };
        let root = self.files_dir();
        files
            .iter()
            .filter(|f| f.owned)
            .filter_map(|f| {
                let inside = Path::new(&f.path).strip_prefix(&root).ok()?;
                match inside.components().next()? {
                    std::path::Component::Normal(first) => Some(root.join(first)),
                    _ => None,
                }
            })
            .collect()
    }

    /// Everything of ours that belongs to the entry; the user's files stay.
    pub fn remove(&self, entry: &Entry) {
        for part in [Part::Data, Part::Rich, Part::Thumb] {
            self.remove_part(entry.id, part);
        }
        for folder in self.own_folders(entry) {
            let _ = fs::remove_dir_all(folder);
        }
    }

    /// The list is empty now, and nothing of ours is left without it.
    pub fn forget(&self) {
        let _ = fs::remove_file(self.index());
    }

    pub fn wipe(&self) {
        self.drop_aside();
        if self.dir.exists() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use echo_core::clip::{FileRef, New, HISTORY};

    /// Reversed bytes with a tag: enough to see that nothing is written in the clear.
    pub(crate) struct FakeCrypt;

    impl Crypt for FakeCrypt {
        fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
            Some(b"SEAL".iter().copied().chain(plain.iter().rev().map(|b| b ^ 0x55)).collect())
        }
        fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
            Some(sealed.strip_prefix(b"SEAL")?.iter().rev().map(|b| b ^ 0x55).collect())
        }
    }

    pub(crate) fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-clip-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn new(body: Body, hash: u128) -> New {
        New { body, hash, at: 1, source: String::new(), bytes: 0, rich: false }
    }

    #[test]
    fn dpapi_round_trips_and_refuses_damage() {
        let sealed = Dpapi.seal("таємниця".as_bytes()).unwrap();
        assert!(!sealed.windows(4).any(|w| w == &"таємниця".as_bytes()[..4]));
        assert_eq!(Dpapi.open(&sealed).unwrap(), "таємниця".as_bytes());
        let mut bad = sealed.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(Dpapi.open(&bad).is_none() && Dpapi.open(b"").is_none());
    }

    pub(crate) fn ready(loaded: Loaded) -> List {
        match loaded {
            Loaded::Ready(list) => list,
            Loaded::Damaged => panic!("damaged"),
            Loaded::Locked => panic!("locked"),
        }
    }

    /// Opened by nobody else until it is dropped, as a scanner or a backup does it.
    pub(crate) fn hold(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap()
    }

    /// A list with one entry that has a part and a copied file.
    fn shelf(name: &str) -> (Store, PathBuf) {
        let store = Store::new(temp(name).join("shelf"), Arc::new(FakeCrypt));
        let copy = store.files_dir().join("5-0").join("mail.msg");
        fs::create_dir_all(copy.parent().unwrap()).unwrap();
        fs::write(&copy, "the only one").unwrap();
        let mut list = List::default();
        let id = list.reserve_id();
        let file = FileRef { path: copy.to_string_lossy().into(), dir: false, owned: true };
        list.add(id, new(Body::Files(vec![file]), 1), &HISTORY);
        assert!(store.save(&list) && store.put(id, Part::Data, b"long"));
        (store, copy)
    }

    fn root(store: &Store) -> &Path {
        store.dir.parent().unwrap()
    }

    #[test]
    fn a_damaged_index_starts_empty_and_lies_aside_for_a_while() {
        let (store, copy) = shelf("damaged");
        assert_eq!(ready(store.load()).entries.len(), 1);
        for round in 0..2 {
            let mut raw = fs::read(store.index()).unwrap_or_else(|_| b"SEAL123456".to_vec());
            raw.truncate(raw.len() / 2);
            fs::create_dir_all(&store.dir).unwrap();
            fs::write(store.index(), raw).unwrap();
            // A drop that is being copied right now is not part of the damage.
            let arriving = store.files_dir().join(format!("{}-0", store.since + round)).join("new.txt");
            fs::create_dir_all(arriving.parent().unwrap()).unwrap();
            fs::write(&arriving, "x").unwrap();
            assert!(matches!(store.load(), Loaded::Damaged));
            assert!(arriving.exists() && !copy.exists());
            assert_eq!(store.asides().len(), 1, "one generation");
            let (_, old) = &store.asides()[0];
            assert_eq!(old.join("files/5-0/mail.msg").exists(), round == 0);
            assert!(ready(store.load()).entries.is_empty() || round == 0);
        }
        let (at, old) = store.asides().remove(0);
        assert_eq!(store.expire_aside(at + 99, 100), Some(at + 99 + 60_000));
        assert!(old.exists());
        assert_eq!(store.expire_aside(at + 100, 100), None);
        assert!(!old.exists());
        fs::remove_dir_all(root(&store)).unwrap();
    }

    #[test]
    fn a_file_in_use_costs_nothing() {
        let (store, copy) = shelf("in-use");
        let before = fs::read(store.index()).unwrap();
        let held = hold(&store.index());
        assert!(matches!(store.load(), Loaded::Locked));
        drop(held);
        assert_eq!(fs::read(store.index()).unwrap(), before);
        assert!(copy.exists() && store.asides().is_empty());
        assert_eq!(ready(store.load()).entries.len(), 1);
        fs::remove_dir_all(root(&store)).unwrap();
    }

    #[test]
    fn a_missing_index_does_not_cost_the_copies() {
        let (store, copy) = shelf("missing");
        fs::remove_file(store.index()).unwrap();
        assert!(matches!(store.load(), Loaded::Damaged));
        assert!(!copy.exists() && store.asides()[0].1.join("files/5-0/mail.msg").exists());
        assert!(ready(store.load()).entries.is_empty(), "said once");
        store.drop_aside();
        assert!(store.asides().is_empty());
        fs::remove_dir_all(root(&store)).unwrap();
    }

    #[test]
    fn keys_that_come_late_are_waited_for() {
        struct Late(std::sync::atomic::AtomicU32);
        impl Crypt for Late {
            fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
                FakeCrypt.seal(plain)
            }
            fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
                let tries = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                (tries >= 2).then(|| FakeCrypt.open(sealed)).flatten()
            }
        }
        let (store, copy) = shelf("late");
        let late = Store::new(store.dir.clone(), Arc::new(Late(Default::default())));
        assert_eq!(ready(late.load()).entries.len(), 1);
        assert!(copy.exists() && late.asides().is_empty());
        fs::remove_dir_all(root(&store)).unwrap();
    }

    #[test]
    fn a_damaged_history_does_not_outlive_its_days() {
        let store = Store::new(temp("retention").join("clipboard"), Arc::new(FakeCrypt)).expiring();
        fs::create_dir_all(&store.dir).unwrap();
        fs::write(store.index(), "junk").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(3600);
        fs::File::options().write(true).open(store.index()).unwrap().set_modified(old).unwrap();
        assert!(matches!(store.load(), Loaded::Damaged));
        let now = super::super::listen::now_ms();
        assert!(store.expire_aside(now, 7_200_000).is_some(), "copied an hour ago, kept for two");
        assert_eq!(store.expire_aside(now, 1_800_000), None, "kept for half an hour");
        assert!(store.asides().is_empty());
        fs::remove_dir_all(root(&store)).unwrap();
    }

    #[test]
    fn leftovers_go_and_the_users_files_stay() {
        let dir = temp("sweep");
        let store = Store::new(dir.clone(), Arc::new(FakeCrypt));
        let theirs = temp("sweep-user");
        fs::create_dir_all(&theirs).unwrap();
        fs::write(theirs.join("mine.txt"), "x").unwrap();
        let copy = store.files_dir().join("5");
        fs::create_dir_all(&copy).unwrap();
        fs::write(copy.join("a.pdf"), "x").unwrap();
        fs::create_dir_all(store.files_dir().join("6")).unwrap();

        let file = |p: PathBuf, owned| FileRef { path: p.to_string_lossy().into(), dir: false, owned };
        let mut list = List::default();
        let id = list.reserve_id();
        // The second one lies about being ours, the third tries to climb out.
        let files = vec![
            file(copy.join("a.pdf"), true),
            file(theirs.join("mine.txt"), true),
            file(store.files_dir().join("..").join("index.bin"), true),
        ];
        list.add(id, new(Body::Files(files), 1), &HISTORY);
        store.save(&list);
        store.put(id, Part::Thumb, b"t");
        store.put(77, Part::Data, b"orphan");
        let list = ready(store.load());
        assert!(copy.exists() && !store.files_dir().join("6").exists());
        assert!(store.get(77, Part::Data).is_none() && store.get(id, Part::Thumb).is_some());

        store.remove(&list.entries[0]);
        assert!(!copy.exists() && store.get(id, Part::Thumb).is_none());
        assert!(theirs.join("mine.txt").exists() && dir.join("index.bin").exists());
        store.wipe();
        assert!(!dir.exists());
        fs::remove_dir_all(theirs).unwrap();
    }
}
