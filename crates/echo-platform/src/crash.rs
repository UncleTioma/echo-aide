//! Panic hook: writes `crash.txt` and the log, then lets the default behaviour continue.

use std::backtrace::Backtrace;
use std::panic::PanicHookInfo;
use std::path::PathBuf;

/// Pure text of the crash file.
pub fn format_crash(
    version: &str,
    time_utc: &str,
    thread: &str,
    message: &str,
    location: &str,
    backtrace: &str,
) -> String {
    format!(
        "Echo {version} crashed\ntime (UTC): {time_utc}\nthread: {thread}\nmessage: {message}\nlocation: {location}\n\nbacktrace:\n{backtrace}\n"
    )
}

fn panic_message(info: &PanicHookInfo<'_>) -> String {
    let p = info.payload();
    if let Some(s) = p.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else {
        "(non-string panic payload)".to_string()
    }
}

/// Installs the hook. `crash_file` is written (replaced) on every panic.
pub fn install(crash_file: PathBuf, version: &'static str) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = panic_message(info);
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        let thread = std::thread::current().name().unwrap_or("<unnamed>").to_string();
        let bt = Backtrace::force_capture().to_string();
        let text = format_crash(version, &crate::timefmt::now_utc(), &thread, &message, &location, &bt);
        let _ = std::fs::write(&crash_file, &text);
        crate::error!("panic in thread '{thread}' at {location}: {message}");
        crate::error!("{}", bt);
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_text_has_all_parts() {
        let t = format_crash("0.1.0", "2026-01-01 00:00:00.000", "main", "boom", "a.rs:1:2", "bt");
        assert!(t.starts_with("Echo 0.1.0 crashed\n"));
        for part in ["time (UTC): 2026-01-01", "thread: main", "message: boom", "location: a.rs:1:2", "backtrace:\nbt"]
        {
            assert!(t.contains(part), "missing {part}");
        }
    }

    /// Set in the child run that owns its process: the file for the hook to write.
    const CHILD_FILE: &str = "ECHO_CRASH_TEST_FILE";

    /// The panic hook belongs to the whole process and every panic rewrites the file, so it is
    /// tried in a process of its own, where no other test can panic into it.
    #[test]
    fn hook_writes_file() {
        if let Some(f) = std::env::var_os(CHILD_FILE) {
            install(f.into(), "9.9.9");
            assert!(std::panic::catch_unwind(|| panic!("test panic xyz")).is_err());
            return;
        }
        let f = std::env::temp_dir().join(format!("echo-crash-test-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&f);
        let name = concat!(module_path!(), "::hook_writes_file");
        // The test harness names tests without the crate.
        let name = name.split_once("::").map_or(name, |(_, rest)| rest);
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--test-threads=1"])
            .env(CHILD_FILE, &f)
            .output()
            .unwrap();
        assert!(child.status.success(), "{}", String::from_utf8_lossy(&child.stdout));
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("Echo 9.9.9 crashed"));
        assert!(text.contains("test panic xyz"));
        let _ = std::fs::remove_file(&f);
    }
}
