//! Where Echo keeps its files. Pure: the caller passes the environment in, so tests need no globals.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Current log file; the previous one is kept as [`LOG_OLD_FILE`].
pub const LOG_FILE: &str = "echo.log";
pub const LOG_OLD_FILE: &str = "echo.log.old";
pub const CRASH_FILE: &str = "crash.txt";
pub const SECRETS_FILE: &str = "secrets.json";
pub const QUOTAS_FILE: &str = "quotas.json";
pub const WORKFLOWS_FILE: &str = "workflows.json";
pub const NOTIFICATION_BANNERS_FILE: &str = "notification-banners.json";
/// What clicks on tray icons send, see `echo_platform::tray`.
pub const TRAY_CLICKS_FILE: &str = "tray-clicks.txt";
pub const SUDOKU_FILE: &str = "sudoku_state.json";

/// `ECHO_HOME` wins (lets two copies run side by side), else `%LOCALAPPDATA%\EchoAide`.
/// Empty values count as unset.
pub fn data_dir(echo_home: Option<&OsStr>, local_app_data: Option<&OsStr>) -> Option<PathBuf> {
    fn non_empty(v: Option<&OsStr>) -> Option<&OsStr> {
        v.filter(|s| !s.is_empty())
    }
    if let Some(home) = non_empty(echo_home) {
        return Some(PathBuf::from(home));
    }
    non_empty(local_app_data).map(|base| Path::new(base).join("EchoAide"))
}

/// [`data_dir`] read from the process environment.
pub fn data_dir_from_env() -> Option<PathBuf> {
    data_dir(std::env::var_os("ECHO_HOME").as_deref(), std::env::var_os("LOCALAPPDATA").as_deref())
}

pub fn log_path(dir: &Path) -> PathBuf {
    dir.join(LOG_FILE)
}

pub fn log_old_path(dir: &Path) -> PathBuf {
    dir.join(LOG_OLD_FILE)
}

pub fn crash_path(dir: &Path) -> PathBuf {
    dir.join(CRASH_FILE)
}

pub fn secrets_path(dir: &Path) -> PathBuf {
    dir.join(SECRETS_FILE)
}

pub fn quotas_path(dir: &Path) -> PathBuf {
    dir.join(QUOTAS_FILE)
}

pub fn workflows_path(dir: &Path) -> PathBuf {
    dir.join(WORKFLOWS_FILE)
}

pub fn notification_banners_path(dir: &Path) -> PathBuf {
    dir.join(NOTIFICATION_BANNERS_FILE)
}

pub fn sudoku_path(dir: &Path) -> PathBuf {
    dir.join(SUDOKU_FILE)
}

/// Stable short key of a data dir (case-insensitive, `/` = `\`), used to name the
/// single-instance mutex and window so that copies with different `ECHO_HOME` do not clash.
pub fn instance_key(dir: &Path) -> String {
    // FNV-1a 64: no dependency, stable across runs and Rust versions.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for ch in dir.to_string_lossy().chars() {
        let ch = if ch == '/' { '\\' } else { ch.to_ascii_lowercase() };
        let mut buf = [0u8; 4];
        for b in ch.encode_utf8(&mut buf).bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_home_wins() {
        let d = data_dir(Some(OsStr::new("D:\\x")), Some(OsStr::new("C:\\L")));
        assert_eq!(d, Some(PathBuf::from("D:\\x")));
    }

    #[test]
    fn falls_back_to_local_app_data() {
        let d = data_dir(None, Some(OsStr::new("C:\\L")));
        assert_eq!(d, Some(Path::new("C:\\L").join("EchoAide")));
    }

    #[test]
    fn empty_values_are_unset() {
        let d = data_dir(Some(OsStr::new("")), Some(OsStr::new("C:\\L")));
        assert_eq!(d, Some(Path::new("C:\\L").join("EchoAide")));
        assert_eq!(data_dir(Some(OsStr::new("")), Some(OsStr::new(""))), None);
        assert_eq!(data_dir(None, None), None);
    }

    #[test]
    fn file_names() {
        let d = Path::new("D:\\e");
        assert_eq!(log_path(d), d.join("echo.log"));
        assert_eq!(log_old_path(d), d.join("echo.log.old"));
        assert_eq!(crash_path(d), d.join("crash.txt"));
        assert_eq!(secrets_path(d), d.join("secrets.json"));
        assert_eq!(quotas_path(d), d.join("quotas.json"));
        assert_eq!(workflows_path(d), d.join("workflows.json"));
        assert_eq!(notification_banners_path(d), d.join("notification-banners.json"));
    }

    #[test]
    fn instance_key_is_stable_and_case_insensitive() {
        let a = instance_key(Path::new("C:\\Users\\A\\Echo"));
        assert_eq!(a.len(), 16);
        assert_eq!(a, instance_key(Path::new("c:/users/a/echo")));
        assert_ne!(a, instance_key(Path::new("C:\\Users\\A\\Echo2")));
        // Pinned value: changing it would let an old and a new copy run together.
        assert_eq!(instance_key(Path::new("")), "cbf29ce484222325");
    }
}
