//! Frame times for live diagnosis: with `ECHO_PERF=1` one line per frame goes to
//! `<data>/perf.log`. Off, every call is a flag check.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// One log file; the previous one is kept as `perf.log.old`.
const CAP: u64 = 2 * 1024 * 1024;

struct Log {
    path: PathBuf,
    file: File,
    size: u64,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();
static START: OnceLock<Instant> = OnceLock::new();

thread_local! {
    /// Details reported from inside a frame (settings sections).
    static NOTES: RefCell<String> = const { RefCell::new(String::new()) };
}

fn open(path: &Path) -> Option<Log> {
    let file = OpenOptions::new().create(true).append(true).open(path).ok()?;
    let size = file.metadata().map_or(0, |m| m.len());
    Some(Log { path: path.to_path_buf(), file, size })
}

pub fn init(dir: &Path) {
    if std::env::var_os("ECHO_PERF").is_some_and(|v| v == "1") {
        START.get_or_init(Instant::now);
        if let Some(log) = open(&dir.join("perf.log")) {
            let _ = LOG.set(Mutex::new(log));
            line(format_args!(
                "start v{}{}",
                env!("CARGO_PKG_VERSION"),
                if cfg!(debug_assertions) { " DEBUG BUILD" } else { "" }
            ));
        }
    }
}

pub fn on() -> bool {
    LOG.get().is_some()
}

pub fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

pub fn line(args: std::fmt::Arguments<'_>) {
    let Some(log) = LOG.get() else { return };
    let Ok(mut log) = log.lock() else { return };
    let at = START.get().map_or(0.0, |s| ms(*s));
    let text = format!("{at:10.1} {args}\n");
    if log.size + text.len() as u64 > CAP {
        let _ = std::fs::rename(&log.path, log.path.with_extension("log.old"));
        let Some(next) = open(&log.path.clone()) else { return };
        *log = next;
    }
    if log.file.write_all(text.as_bytes()).is_ok() {
        log.size += text.len() as u64;
    }
}

/// Adds `key=value` to the frame being timed.
pub fn note(args: std::fmt::Arguments<'_>) {
    if on() {
        NOTES.with_borrow_mut(|n| {
            let _ = write!(n, " {args}");
        });
    }
}

/// One frame of a window; written when dropped.
pub struct Frame {
    text: String,
    start: Instant,
    last: Instant,
}

impl Frame {
    pub fn start(window: &str) -> Option<Frame> {
        on().then(|| {
            NOTES.with_borrow_mut(String::clear);
            let now = Instant::now();
            Frame { text: window.to_string(), start: now, last: now }
        })
    }

    /// Time since the previous lap, under `name`.
    pub fn lap(&mut self, name: &str) {
        let _ = write!(self.text, " {name}={:.2}", ms(self.last));
        self.last = Instant::now();
    }

    pub fn add(&mut self, args: std::fmt::Arguments<'_>) {
        let _ = write!(self.text, " {args}");
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let notes = NOTES.with_borrow_mut(std::mem::take);
        line(format_args!("{}{notes} total={:.2}", self.text, ms(self.start)));
    }
}
