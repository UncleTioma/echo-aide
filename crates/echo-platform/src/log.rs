//! Tiny file logger: one line per call, size-based rotation (one old file), thread-safe.
//! Use the `error!`/`warn!`/`info!`/`debug!`/`trace!` macros of this crate.

use std::fmt::{self, Write as _};
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

/// Rotate when the file would grow past this.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error = 1,
    Warn = 2,
    Info = 3,
    Debug = 4,
    Trace = 5,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        match s.trim().to_ascii_lowercase().as_str() {
            "error" => Some(Level::Error),
            "warn" | "warning" => Some(Level::Warn),
            "info" => Some(Level::Info),
            "debug" => Some(Level::Debug),
            "trace" => Some(Level::Trace),
            _ => None,
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN ",
            Level::Info => "INFO ",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        }
    }
}

/// The file side of the logger; separate from the global so tests can own one.
pub struct FileSink {
    path: PathBuf,
    old_path: PathBuf,
    max_bytes: u64,
    file: Option<File>,
    size: u64,
}

impl FileSink {
    pub fn open(path: PathBuf, old_path: PathBuf, max_bytes: u64) -> std::io::Result<FileSink> {
        let (file, size) = Self::open_file(&path)?;
        Ok(FileSink { path, old_path, max_bytes, file: Some(file), size })
    }

    fn open_file(path: &Path) -> std::io::Result<(File, u64)> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok((file, size))
    }

    /// Appends one line (newline added). Rotates first if it would not fit.
    pub fn write_line(&mut self, line: &str) {
        let need = line.len() as u64 + 1;
        if self.size > 0 && self.size + need > self.max_bytes {
            self.rotate();
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let mut buf = String::with_capacity(line.len() + 1);
        buf.push_str(line);
        buf.push('\n');
        // One write call per line, so lines from two copies do not interleave mid-line.
        if file.write_all(buf.as_bytes()).is_ok() {
            self.size += need;
        }
    }

    fn rotate(&mut self) {
        self.file = None; // close before rename
        let _ = fs::remove_file(&self.old_path);
        let _ = fs::rename(&self.path, &self.old_path);
        match Self::open_file(&self.path) {
            Ok((f, size)) => {
                self.file = Some(f);
                self.size = size;
            }
            Err(_) => self.size = 0,
        }
    }
}

/// `2026-12-26 14:03:09.123 INFO  module: message`
pub fn format_line(time: &str, level: Level, target: &str, args: fmt::Arguments<'_>) -> String {
    let mut s = String::with_capacity(96);
    let _ = write!(s, "{time} {} {target}: {args}", level.tag());
    // A line is a line: keep multi-line messages (e.g. backtraces) readable but on one record.
    if s.contains('\n') {
        s = s.replace('\n', "\n    ");
    }
    s
}

static LEVEL: AtomicU8 = AtomicU8::new(Level::Info as u8);
static SINK: OnceLock<Mutex<FileSink>> = OnceLock::new();

/// Starts logging to `path` (rotating to `old_path`). Later calls are ignored.
/// `ECHO_LOG=debug` etc. overrides `default_level`.
pub fn init(path: PathBuf, old_path: PathBuf, default_level: Level) -> std::io::Result<()> {
    let sink = FileSink::open(path, old_path, MAX_LOG_BYTES)?;
    let level = std::env::var("ECHO_LOG").ok().and_then(|v| Level::parse(&v)).unwrap_or(default_level);
    LEVEL.store(level as u8, Ordering::Relaxed);
    let _ = SINK.set(Mutex::new(sink));
    Ok(())
}

#[inline]
pub fn enabled(level: Level) -> bool {
    level as u8 <= LEVEL.load(Ordering::Relaxed)
}

pub fn set_level(level: Level) {
    LEVEL.store(level as u8, Ordering::Relaxed);
}

#[doc(hidden)]
pub fn log(level: Level, target: &str, args: fmt::Arguments<'_>) {
    if !enabled(level) {
        return;
    }
    let Some(sink) = SINK.get() else { return };
    let line = format_line(&crate::timefmt::now_utc(), level, target, args);
    // A poisoned lock still holds a usable sink; losing log lines helps nobody.
    let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
    guard.write_line(&line);
}

#[macro_export]
macro_rules! log_at {
    ($lvl:expr, $($arg:tt)+) => {
        if $crate::log::enabled($lvl) {
            $crate::log::log($lvl, module_path!(), format_args!($($arg)+));
        }
    };
}
#[macro_export]
macro_rules! error { ($($arg:tt)+) => { $crate::log_at!($crate::log::Level::Error, $($arg)+) }; }
#[macro_export]
macro_rules! warn { ($($arg:tt)+) => { $crate::log_at!($crate::log::Level::Warn, $($arg)+) }; }
#[macro_export]
macro_rules! info { ($($arg:tt)+) => { $crate::log_at!($crate::log::Level::Info, $($arg)+) }; }
#[macro_export]
macro_rules! debug { ($($arg:tt)+) => { $crate::log_at!($crate::log::Level::Debug, $($arg)+) }; }
#[macro_export]
macro_rules! trace { ($($arg:tt)+) => { $crate::log_at!($crate::log::Level::Trace, $($arg)+) }; }

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("echo-log-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn level_parse_and_order() {
        assert_eq!(Level::parse(" Debug "), Some(Level::Debug));
        assert_eq!(Level::parse("warning"), Some(Level::Warn));
        assert_eq!(Level::parse("loud"), None);
        assert!(Level::Error < Level::Trace);
    }

    #[test]
    fn line_format() {
        let l = format_line("2026-01-02 03:04:05.006", Level::Info, "echo_app", format_args!("hello {}", 7));
        assert_eq!(l, "2026-01-02 03:04:05.006 INFO  echo_app: hello 7");
        let m = format_line("t", Level::Error, "x", format_args!("a\nb"));
        assert_eq!(m, "t ERROR x: a\n    b");
    }

    #[test]
    fn rotation_keeps_one_old_file() {
        let d = temp_dir("rot");
        let (p, o) = (d.join("echo.log"), d.join("echo.log.old"));
        let mut s = FileSink::open(p.clone(), o.clone(), 100).unwrap();
        for i in 0..30 {
            s.write_line(&format!("line number {i:02}")); // 15 bytes + newline
        }
        let cur = fs::read_to_string(&p).unwrap();
        let old = fs::read_to_string(&o).unwrap();
        assert!(cur.len() as u64 <= 100 && old.len() as u64 <= 100);
        assert!(cur.ends_with("line number 29\n"));
        // old holds the lines right before the current file starts
        let first_cur: usize = cur[12..14].parse().unwrap();
        assert!(old.ends_with(&format!("line number {:02}\n", first_cur - 1)));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn appends_to_existing_file_and_counts_size() {
        let d = temp_dir("app");
        let (p, o) = (d.join("echo.log"), d.join("echo.log.old"));
        fs::write(&p, "x".repeat(90)).unwrap();
        let mut s = FileSink::open(p.clone(), o.clone(), 100).unwrap();
        s.write_line("0123456789"); // 90 + 11 > 100 → rotate
        assert_eq!(fs::read_to_string(&p).unwrap(), "0123456789\n");
        assert_eq!(fs::read_to_string(&o).unwrap().len(), 90);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn threads_do_not_tear_lines() {
        let d = temp_dir("thr");
        let p = d.join("echo.log");
        let sink = std::sync::Arc::new(Mutex::new(FileSink::open(p.clone(), d.join("o"), 1 << 20).unwrap()));
        let hs: Vec<_> = (0..4)
            .map(|t| {
                let s = sink.clone();
                std::thread::spawn(move || {
                    for i in 0..200 {
                        s.lock().unwrap().write_line(&format!("t{t} i{i} end"));
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        let text = fs::read_to_string(&p).unwrap();
        assert_eq!(text.lines().count(), 800);
        assert!(text.lines().all(|l| l.ends_with(" end")));
        let _ = fs::remove_dir_all(&d);
    }
}
