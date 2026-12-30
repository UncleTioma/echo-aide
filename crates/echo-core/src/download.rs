//! Resumable, hash-checked downloads over an abstract transport. No network code here.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::update::sha256::Sha256;

/// One file to fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub file: String,
    pub bytes: u64,
    /// Lower-case hex SHA-256 of the whole file.
    pub sha256: &'static str,
}

/// Answer to a (possibly ranged) GET.
pub struct Response {
    pub status: u16,
    /// First byte position from `Content-Range`, if the answer had one.
    pub range_start: Option<u64>,
    pub content_length: Option<u64>,
    pub body: Box<dyn Read>,
}

pub trait Transport {
    /// GET `url`; `offset > 0` asks for `Range: bytes=offset-`.
    fn get(&self, url: &str, offset: u64) -> Result<Response, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadError {
    Cancelled,
    /// The part file is kept, the next run resumes.
    Network(String),
    Status(u16),
    Io(String),
    /// The server sent more than the known size; the part file is removed.
    TooLong,
    /// The content is wrong; the part file is removed.
    HashMismatch,
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Network(m) => write!(f, "network error: {m}"),
            Self::Status(s) => write!(f, "HTTP {s}"),
            Self::Io(m) => write!(f, "file error: {m}"),
            Self::TooLong => f.write_str("the server sent more data than expected"),
            Self::HashMismatch => f.write_str("hash check failed"),
        }
    }
}

impl From<io::Error> for DownloadError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Downloading,
    Verifying,
}

pub fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

fn file_hash(path: &Path, cancel: &dyn Fn() -> bool) -> Result<String, DownloadError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel() {
            return Err(DownloadError::Cancelled);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(hasher.finalize_hex());
        }
        hasher.update(&buf[..n]);
    }
}

fn len_of(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// Brings `asset` into `dir`, resuming a part file. Returns the final path.
pub fn download(
    asset: &Asset,
    dir: &Path,
    transport: &dyn Transport,
    cancel: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(Phase, u64, u64),
) -> Result<PathBuf, DownloadError> {
    fs::create_dir_all(dir)?;
    let dest = dir.join(&asset.file);
    let part = part_path(&dest);
    if dest.is_file() {
        let size = len_of(&dest);
        let size_ok = if asset.bytes > 0 { size == asset.bytes } else { size > 0 && !asset.sha256.is_empty() };
        if size_ok {
            if asset.sha256.is_empty() {
                return Ok(dest);
            }
            progress(Phase::Verifying, size, size);
            if file_hash(&dest, cancel)?.eq_ignore_ascii_case(asset.sha256) {
                return Ok(dest);
            }
            fs::remove_file(&dest)?;
        }
    }
    if asset.bytes > 0 && len_of(&part) > asset.bytes {
        fs::remove_file(&part)?;
    }
    let mut expected_total = (asset.bytes > 0).then_some(asset.bytes);
    // A second round happens only when the server refused the resume position.
    for _ in 0..2 {
        let offset = len_of(&part);
        if asset.bytes > 0 && offset == asset.bytes && part.is_file() {
            break;
        }
        if cancel() {
            return Err(DownloadError::Cancelled);
        }
        let response = transport.get(&asset.url, offset).map_err(DownloadError::Network)?;
        let append = match response.status {
            206 if offset > 0 && response.range_start == Some(offset) => true,
            200 => false,
            206 | 416 if offset > 0 => {
                fs::remove_file(&part)?;
                continue;
            }
            status => return Err(DownloadError::Status(status)),
        };
        expected_total = if asset.bytes > 0 {
            Some(asset.bytes)
        } else {
            response.content_length.map(|len| if append { offset.saturating_add(len) } else { len })
        };
        let report_total = expected_total.unwrap_or(0);
        let mut out = OpenOptions::new().create(true).write(true).append(append).truncate(!append).open(&part)?;
        let mut done = if append { offset } else { 0 };
        let mut body = response.body;
        let mut buf = vec![0u8; 64 * 1024];
        progress(Phase::Downloading, done, report_total);
        loop {
            if cancel() {
                return Err(DownloadError::Cancelled);
            }
            let n = match body.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) if cancel() => return Err(DownloadError::Cancelled),
                Err(e) => return Err(DownloadError::Network(e.to_string())),
            };
            // Cancelled while blocked in `read`: a retry may already be writing this part file.
            if cancel() {
                return Err(DownloadError::Cancelled);
            }
            if n == 0 {
                break;
            }
            done += n as u64;
            if asset.bytes > 0 && done > asset.bytes {
                drop(out);
                fs::remove_file(&part)?;
                return Err(DownloadError::TooLong);
            }
            out.write_all(&buf[..n])?;
            progress(Phase::Downloading, done, report_total);
        }
        out.flush()?;
        break;
    }
    let actual_len = len_of(&part);
    if let Some(expected) = expected_total {
        if actual_len < expected {
            return Err(DownloadError::Network("connection closed early".into()));
        }
    }
    if !asset.sha256.is_empty() {
        progress(Phase::Verifying, actual_len, actual_len);
        if !file_hash(&part, cancel)?.eq_ignore_ascii_case(asset.sha256) {
            fs::remove_file(&part)?;
            return Err(DownloadError::HashMismatch);
        }
    }
    if dest.is_file() {
        fs::remove_file(&dest)?;
    }
    fs::rename(&part, &dest)?;
    Ok(dest)
}

fn find_dir_with(dir: &Path, marker: &str, depth: u32) -> Option<PathBuf> {
    if dir.join(marker).is_file() {
        return Some(dir.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .find_map(|e| find_dir_with(&e.path(), marker, depth - 1))
}

fn unpacked_root(staging: &Path, marker: &str) -> io::Result<PathBuf> {
    find_dir_with(staging, marker, 3).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, marker.to_string()))
}

/// Finds `marker` below `staging` and moves every file beside it into `target`.
pub fn promote_tool(staging: &Path, target: &Path, marker: &str) -> io::Result<()> {
    let from = unpacked_root(staging, marker)?;
    fs::create_dir_all(target)?;
    let mut files: Vec<_> = fs::read_dir(&from)?.collect::<io::Result<_>>()?;
    // The marker goes last: its presence means the folder is complete.
    files.sort_by_key(|e| e.file_name() == std::ffi::OsStr::new(marker));
    for entry in files {
        if entry.path().is_file() {
            fs::rename(entry.path(), target.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// Replaces the folder `target` with the unpacked folder that holds `marker`, sub-folders included.
/// Every `required` file must be there and not empty; `stamp` files are added first. A failure
/// leaves the old folder as it was.
pub fn publish_tool(
    staging: &Path,
    target: &Path,
    marker: &str,
    required: &[&str],
    stamp: (&str, &str),
) -> io::Result<()> {
    let from = unpacked_root(staging, marker)?;
    for file in std::iter::once(&marker).chain(required) {
        if !fs::metadata(from.join(file)).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Err(io::Error::new(io::ErrorKind::NotFound, file.to_string()));
        }
    }
    fs::write(from.join(stamp.0), stamp.1)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    let backup = target.with_file_name(name);
    if backup.exists() {
        fs::remove_dir_all(&backup)?;
    }
    let had_old = target.exists();
    if had_old {
        fs::rename(target, &backup)?;
    }
    if let Err(e) = fs::rename(&from, target) {
        if had_old {
            fs::rename(&backup, target)?;
        }
        return Err(e);
    }
    if had_old {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const DATA: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";

    fn asset() -> Asset {
        Asset {
            url: "test://model".into(),
            file: "model.bin".into(),
            bytes: DATA.len() as u64,
            sha256: Box::leak(crate::update::sha256::hash_hex(DATA).into_boxed_str()),
        }
    }

    /// Serves DATA; can cut the answer, ignore ranges or corrupt bytes.
    #[derive(Default)]
    struct Fake {
        cut: Option<usize>,
        ignore_range: bool,
        refuse_range: bool,
        corrupt: bool,
        asked: RefCell<Vec<u64>>,
    }

    impl Transport for Fake {
        fn get(&self, _url: &str, offset: u64) -> Result<Response, String> {
            self.asked.borrow_mut().push(offset);
            if offset > 0 && self.refuse_range {
                return Ok(Response {
                    status: 416,
                    range_start: None,
                    content_length: None,
                    body: Box::new(io::empty()),
                });
            }
            let ranged = offset > 0 && !self.ignore_range;
            let mut body = DATA[if ranged { offset as usize } else { 0 }..].to_vec();
            if self.corrupt {
                body[0] ^= 1;
            }
            let len = body.len() as u64;
            if let Some(n) = self.cut {
                body.truncate(n);
            }
            Ok(Response {
                status: if ranged { 206 } else { 200 },
                range_start: ranged.then_some(offset),
                content_length: Some(len),
                body: Box::new(io::Cursor::new(body)),
            })
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("echo-dl-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn run(fake: &Fake, d: &Path) -> Result<PathBuf, DownloadError> {
        download(&asset(), d, fake, &|| false, &mut |_, _, _| {})
    }

    #[test]
    fn downloads_and_verifies() {
        let d = dir("ok");
        let mut seen = Vec::new();
        let path =
            download(&asset(), &d, &Fake::default(), &|| false, &mut |p, done, total| seen.push((p, done, total)))
                .unwrap();
        assert_eq!(fs::read(path).unwrap(), DATA);
        assert!(seen.contains(&(Phase::Downloading, 36, 36)));
        assert_eq!(seen.last(), Some(&(Phase::Verifying, 36, 36)));
        // A second run only verifies and asks the server nothing.
        let fake = Fake::default();
        run(&fake, &d).unwrap();
        assert!(fake.asked.borrow().is_empty());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn cut_connection_keeps_the_part_and_resumes() {
        let d = dir("resume");
        let cut = Fake { cut: Some(10), ..Default::default() };
        assert!(matches!(run(&cut, &d), Err(DownloadError::Network(_))));
        assert_eq!(len_of(&d.join("model.bin.part")), 10);
        let rest = Fake::default();
        assert_eq!(fs::read(run(&rest, &d).unwrap()).unwrap(), DATA);
        assert_eq!(*rest.asked.borrow(), [10]);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn server_without_ranges_restarts_from_zero() {
        let fakes =
            [Fake { ignore_range: true, ..Default::default() }, Fake { refuse_range: true, ..Default::default() }];
        for (i, fake) in fakes.into_iter().enumerate() {
            let d = dir(&format!("norange{i}"));
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("model.bin.part"), b"junk").unwrap();
            assert_eq!(fs::read(run(&fake, &d).unwrap()).unwrap(), DATA);
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn wrong_content_is_removed() {
        let d = dir("hash");
        let fake = Fake { corrupt: true, ..Default::default() };
        assert_eq!(run(&fake, &d), Err(DownloadError::HashMismatch));
        assert!(!d.join("model.bin").exists() && !d.join("model.bin.part").exists());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn cancel_keeps_the_part() {
        let d = dir("cancel");
        let calls = std::cell::Cell::new(0);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("model.bin.part"), &DATA[..5]).unwrap();
        let cancel = || {
            calls.set(calls.get() + 1);
            calls.get() > 1
        };
        assert_eq!(download(&asset(), &d, &Fake::default(), &cancel, &mut |_, _, _| {}), Err(DownloadError::Cancelled));
        assert_eq!(len_of(&d.join("model.bin.part")), 5);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn promotes_the_folder_with_the_marker() {
        let d = dir("promote");
        let release = d.join("staging").join("Release");
        fs::create_dir_all(&release).unwrap();
        fs::write(release.join("cli.exe"), b"x").unwrap();
        fs::write(release.join("lib.dll"), b"y").unwrap();
        promote_tool(&d.join("staging"), &d.join("whisper"), "cli.exe").unwrap();
        assert!(d.join("whisper").join("cli.exe").is_file() && d.join("whisper").join("lib.dll").is_file());
        assert!(promote_tool(&d.join("staging"), &d.join("other"), "missing.exe").is_err());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn publishing_swaps_the_whole_folder_or_nothing() {
        let d = dir("publish");
        let (staging, target) = (d.join("staging"), d.join("piper"));
        let root = staging.join("piper");
        fs::create_dir_all(root.join("espeak-ng-data")).unwrap();
        fs::write(root.join("piper.exe"), b"new").unwrap();
        fs::write(root.join("espeak-ng-data").join("phontab"), b"z").unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("stale.dll"), b"old").unwrap();
        assert!(publish_tool(&staging, &target, "piper.exe", &["missing.dll"], ("v", "1")).is_err());
        assert!(target.join("stale.dll").is_file() && !target.join("piper.exe").exists());
        publish_tool(&staging, &target, "piper.exe", &[], ("v", "1")).unwrap();
        assert!(target.join("piper.exe").is_file() && target.join("espeak-ng-data").join("phontab").is_file());
        assert_eq!(fs::read_to_string(target.join("v")).unwrap(), "1");
        assert!(!target.join("stale.dll").exists() && !d.join("piper.old").exists());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn a_read_that_returns_after_cancel_writes_nothing() {
        let d = dir("cancel-read");
        let asked = std::cell::Cell::new(0);
        // False before the request and before the first read, true once that read returned.
        let cancel = || {
            asked.set(asked.get() + 1);
            asked.get() > 2
        };
        let out = download(&asset(), &d, &Fake::default(), &cancel, &mut |_, _, _| {});
        assert_eq!(out, Err(DownloadError::Cancelled));
        assert_eq!(len_of(&d.join("model.bin.part")), 0);
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn unknown_byte_size_verifies_hash_and_skips_when_hash_empty() {
        let d = dir("unknown-size");
        let mut a = asset();
        a.bytes = 0;
        let cut = Fake { cut: Some(12), ..Default::default() };
        assert!(matches!(download(&a, &d, &cut, &|| false, &mut |_, _, _| {}), Err(DownloadError::Network(_))));
        assert_eq!(len_of(&d.join("model.bin.part")), 12);
        let path = download(&a, &d, &Fake::default(), &|| false, &mut |_, _, _| {}).unwrap();
        assert_eq!(fs::read(&path).unwrap(), DATA);
        let corrupt = Fake { corrupt: true, ..Default::default() };
        let _ = fs::remove_file(&path);
        assert_eq!(download(&a, &d, &corrupt, &|| false, &mut |_, _, _| {}), Err(DownloadError::HashMismatch));

        a.sha256 = "";
        let path = download(&a, &d, &corrupt, &|| false, &mut |_, _, _| {}).unwrap();
        assert_ne!(fs::read(&path).unwrap(), DATA);
        let _ = fs::remove_dir_all(d);
    }
}
