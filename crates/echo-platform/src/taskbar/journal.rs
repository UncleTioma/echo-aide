//! The journal file `taskbar.txt`: written next to the old one and swapped in, so a crash
//! never leaves half a file.

use echo_core::taskbar_state::{Snapshot, JOURNAL_FILE};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};

pub fn path(dir: &Path) -> PathBuf {
    dir.join(JOURNAL_FILE)
}

pub fn exists(dir: &Path) -> bool {
    path(dir).exists()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Read {
    Missing,
    Ok(Snapshot),
    /// Exists but cannot be trusted; the text says why.
    Corrupt(String),
}

pub fn read(dir: &Path) -> Read {
    match std::fs::read_to_string(path(dir)) {
        Ok(text) => match Snapshot::parse(&text) {
            Some(s) => Read::Ok(s),
            None => Read::Corrupt("unrecognised content".into()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Missing,
        Err(e) => Read::Corrupt(e.to_string()),
    }
}

/// Atomic write: temp file, flush to disk, `MoveFileExW(REPLACE_EXISTING)`.
pub fn write(dir: &Path, snap: &Snapshot) -> Result<(), String> {
    let dest = path(dir);
    let tmp = dir.join(format!("{JOURNAL_FILE}.tmp"));
    let io = |what: &str, e: std::io::Error| format!("{what}: {e}");
    let mut f = std::fs::File::create(&tmp).map_err(|e| io("create temp journal", e))?;
    f.write_all(snap.to_text().as_bytes()).map_err(|e| io("write journal", e))?;
    f.sync_all().map_err(|e| io("flush journal", e))?;
    drop(f);
    let from: Vec<u16> = tmp.as_os_str().encode_wide().chain(Some(0)).collect();
    let to: Vec<u16> = dest.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: both buffers are NUL-terminated and outlive the call.
    let moved = unsafe {
        MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    };
    moved.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("replace journal: {e}")
    })
}

pub fn remove(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Moves an unreadable journal aside as `taskbar.txt.broken`.
pub fn quarantine(dir: &Path) -> std::io::Result<()> {
    let broken = dir.join(format!("{JOURNAL_FILE}.broken"));
    let _ = std::fs::remove_file(&broken);
    std::fs::rename(path(dir), broken)
}
