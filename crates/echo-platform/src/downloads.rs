//! Windows Downloads folder lookup and non-blocking listing helpers.
//! File names and paths are never logged or read during tests (`ECHO_TEST=1` / `quiet()`).

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use echo_core::downloads::{recent_files, DownloadFile, RawEntry};
use windows::Win32::UI::Shell::FOLDERID_Downloads;

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOutcome {
    Ready { folder: PathBuf, files: Vec<DownloadFile> },
    Unavailable,
}

/// Resolves the user's Downloads folder via `SHGetKnownFolderPath` (honouring folder redirection).
/// Returns `None` in tests or when `ECHO_TEST=1`.
pub fn folder() -> Option<PathBuf> {
    if crate::quiet::quiet() {
        return None;
    }
    crate::scan::sys::known_folder(&FOLDERID_Downloads)
}

/// Lists and sorts the newest eligible files in `dir`.
pub fn list_dir(dir: &Path, limit: usize) -> std::io::Result<Vec<DownloadFile>> {
    let entries = std::fs::read_dir(dir)?;
    let mut raw = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let attrs = meta.file_attributes();
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        let path = entry.path();
        raw.push(RawEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            path: path.to_string_lossy().into_owned(),
            is_dir: meta.is_dir(),
            hidden: attrs & FILE_ATTRIBUTE_HIDDEN != 0,
            system: attrs & FILE_ATTRIBUTE_SYSTEM != 0,
            size: if meta.is_dir() { 0 } else { meta.len() },
            modified_ms,
        });
    }
    Ok(recent_files(raw, limit))
}

/// Reads the real Windows Downloads folder unless running under tests/`ECHO_TEST=1`.
pub fn list_downloads(limit: usize) -> ReadOutcome {
    let Some(dir) = folder() else {
        return ReadOutcome::Unavailable;
    };
    match list_dir(&dir, limit) {
        Ok(files) => ReadOutcome::Ready { folder: dir, files },
        Err(_) => ReadOutcome::Unavailable,
    }
}

pub fn open_file(path: &str) -> windows::core::Result<()> {
    crate::launcher::open(path, "", None, false)
}

pub fn reveal_file(path: &str) -> windows::core::Result<()> {
    crate::launcher::reveal(path)
}

pub fn open_folder(dir: &Path) -> windows::core::Result<()> {
    crate::launcher::open(&dir.to_string_lossy(), "", None, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

    fn set_attrs(path: &Path, attrs: u32) {
        let wide: Vec<u16> = OsStr::new(path).encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is NUL-terminated and outlives the synchronous attribute call.
        unsafe {
            SetFileAttributesW(
                PCWSTR(wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(attrs),
            )
            .unwrap();
        }
    }

    #[test]
    fn quiet_mode_never_reads_real_downloads_folder() {
        assert_eq!(folder(), None);
        assert_eq!(list_downloads(10), ReadOutcome::Unavailable);
        assert!(open_file(r"Z:\echo-test-missing\file.pdf").is_ok());
        assert!(reveal_file(r"Z:\echo-test-missing\file.pdf").is_ok());
        assert!(open_folder(Path::new(r"Z:\echo-test-missing")).is_ok());
    }

    #[test]
    fn list_dir_skips_hidden_system_desktop_ini_unfinished_and_folders() {
        let dir = std::env::temp_dir().join(format!("echo-downloads-plat-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(dir.join("subfolder")).unwrap();

        std::fs::write(dir.join("desktop.ini"), "x").unwrap();
        std::fs::write(dir.join("partial.crdownload"), "x").unwrap();
        std::fs::write(dir.join("iso.part"), "x").unwrap();
        std::fs::write(dir.join("doc.partial"), "x").unwrap();
        std::fs::write(dir.join("scratch.tmp"), "x").unwrap();

        let hidden_path = dir.join("hidden.txt");
        std::fs::write(&hidden_path, "h").unwrap();
        set_attrs(&hidden_path, FILE_ATTRIBUTE_HIDDEN.0);

        let sys_path = dir.join("system.dat");
        std::fs::write(&sys_path, "s").unwrap();
        set_attrs(&sys_path, FILE_ATTRIBUTE_SYSTEM.0);

        std::fs::write(dir.join("first.txt"), "hello").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.join("second.pdf"), "world!").unwrap();

        let files = list_dir(&dir, 10).unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["second.pdf", "first.txt"]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
