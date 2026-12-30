//! The guard: a tiny copy of echo-aide.exe that waits for the main process and puts the taskbar back
//! whatever the reason it ended. Started through an intermediate process that exits at once, so
//! "End process tree" on the main process does not reach it. No logger, no COM, no window, no extra threads.

use super::{api_from_env, journal, restore_from_journal};
use echo_core::paths::instance_key;
use echo_core::taskbar_state::{restore_retry_delay, should_restart, CLEAN_EXIT_FILE};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    CreateMutexW, GetExitCodeProcess, GetProcessTimes, OpenMutexW, OpenProcess, WaitForSingleObject, INFINITE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, SYNCHRONIZATION_SYNCHRONIZE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
const ERROR_ACCESS_DENIED_CODE: i32 = 5;
const GUARD_LOG: &str = "guard.log";
const GUARD_LOG_MAX: u64 = 64 * 1024;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// One line appended to `guard.log` (only in the guard and its spawner); cheap and allocation-light.
pub fn guard_note(msg: &str) {
    let Some(p) = LOG_PATH.get() else { return };
    if std::fs::metadata(p).is_ok_and(|m| m.len() > GUARD_LOG_MAX) {
        let _ = std::fs::remove_file(p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} pid={} {msg}", crate::timefmt::now_utc(), std::process::id());
    }
}

fn mutex_name(dir: &Path, pid: u32) -> Vec<u16> {
    format!("Local\\Echo.Guard.{}.{pid}\0", instance_key(dir)).encode_utf16().collect()
}

/// Called by the main process: starts the guard through the intermediate and waits until it is up.
/// The taskbar must not be hidden when this fails.
pub fn ensure_started(dir: &Path, main_pid: u32) -> Result<(), String> {
    let name = mutex_name(dir, main_pid);
    // SAFETY: `name` is NUL-terminated and outlives the call.
    if let Ok(h) = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) } {
        // SAFETY: closing the handle we just opened.
        unsafe {
            let _ = CloseHandle(h);
        }
        return Ok(());
    }
    start(dir, main_pid)
}

/// Called by the main process: starts the guard through the intermediate and waits until it is up.
/// The taskbar must not be hidden when this fails.
pub fn start(dir: &Path, main_pid: u32) -> Result<(), String> {
    let _ = LOG_PATH.set(dir.join(GUARD_LOG));
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let run = |flags: u32| {
        Command::new(&exe)
            .arg("--spawn-guard")
            .arg(main_pid.to_string())
            .creation_flags(flags)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let mut child = match run(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED_CODE) => run(CREATE_NO_WINDOW),
        other => other,
    }
    .map_err(|e| format!("cannot start the guard launcher: {e}"))?;
    let _ = child.wait(); // the intermediate exits at once
    let name = mutex_name(dir, main_pid);
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        // SAFETY: `name` is NUL-terminated and outlives the call.
        if let Ok(h) = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) } {
            // SAFETY: closing the handle we just opened.
            unsafe {
                let _ = CloseHandle(h);
            }
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Err("the guard did not report in within 5 s".into())
}

/// `--spawn-guard <pid>`: start `--guard` detached from everything and leave.
pub fn run_spawn_guard(main_pid: u32, dir: &Path) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 1 };
    let run = |flags: u32| {
        Command::new(&exe)
            .arg("--guard")
            .arg(main_pid.to_string())
            .arg(dir)
            .creation_flags(flags)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    match run(base | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED_CODE) => run(base),
        other => other,
    }
    .map_or(1, |_| 0)
}

fn filetime_100ns(f: FILETIME) -> u64 {
    (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
}

/// `--guard <pid> <dir>`: wait for the main process, restore, maybe restart it.
pub fn run_guard(main_pid: u32, dir: &Path) -> i32 {
    let _ = LOG_PATH.set(dir.join(GUARD_LOG));
    let name = mutex_name(dir, main_pid);
    // SAFETY: `name` is NUL-terminated and outlives the call; the handle lives until exit.
    let mutex = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) };
    // SAFETY: read right after the call above on the same thread.
    if mutex.is_err() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return 0; // another guard already watches this process
    }
    guard_note(&format!("guard started for main pid {main_pid}"));

    // SAFETY: plain open of a process by id.
    let owner = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, main_pid) };
    let (mut ran_for, mut exit_code) = (Duration::ZERO, 0u32);
    match owner {
        Ok(h) => {
            // SAFETY: `h` is a valid process handle with SYNCHRONIZE.
            let r = unsafe { WaitForSingleObject(h, INFINITE) };
            if r != WAIT_OBJECT_0 {
                guard_note("wait failed, restoring anyway");
            }
            (ran_for, exit_code) = process_facts(h);
            // SAFETY: closing our handle.
            unsafe {
                let _ = CloseHandle(h);
            }
            guard_note(&format!("main ended: code {exit_code}, ran {} s", ran_for.as_secs()));
        }
        Err(e) => guard_note(&format!("main process is already gone ({e})")),
    }

    let restored = restore_with_retries(dir);
    if let Err(e) = crate::notifications::restore_from_journal(dir) {
        guard_note(&format!("notification banners NOT restored ({e})"));
    }
    let clean = dir.join(CLEAN_EXIT_FILE).exists();
    if should_restart(ran_for, exit_code, clean) {
        guard_note("abnormal exit after a long run: restarting Echo");
        restart_main(dir);
    }
    guard_note(if restored { "guard done" } else { "guard gave up: taskbar NOT restored" });
    // SAFETY: closing the mutex handle we own (also freed by the OS at exit).
    if let Ok(m) = mutex {
        unsafe {
            let _ = CloseHandle(m);
        }
    }
    i32::from(!restored)
}

fn process_facts(h: HANDLE) -> (Duration, u32) {
    let (mut c, mut e, mut k, mut u) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: all four out pointers are valid for the call.
    let times = unsafe { GetProcessTimes(h, &mut c, &mut e, &mut k, &mut u) };
    let ran = if times.is_ok() {
        Duration::from_nanos(filetime_100ns(e).saturating_sub(filetime_100ns(c)) * 100)
    } else {
        Duration::ZERO
    };
    let mut code = 0u32;
    // SAFETY: `code` is a valid out pointer.
    if unsafe { GetExitCodeProcess(h, &mut code) }.is_err() {
        code = 0;
    }
    (ran, code)
}

/// Tries until the journal is gone (or there never was one); gives up after the deadline.
pub fn restore_with_retries(dir: &Path) -> bool {
    let api = api_from_env();
    let start = Instant::now();
    loop {
        match restore_from_journal(dir, api.as_ref()) {
            Ok(r) => {
                guard_note(&format!("restore: {r:?}"));
                return true;
            }
            Err(e) => {
                let Some(pause) = restore_retry_delay(start.elapsed()) else {
                    guard_note(&format!("restore failed for good: {e}"));
                    return false;
                };
                if start.elapsed() < Duration::from_secs(2) || start.elapsed().as_secs() % 30 == 0 {
                    guard_note(&format!("restore failed ({e}), retrying"));
                }
                std::thread::sleep(pause);
            }
        }
    }
}

fn restart_main(dir: &Path) {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = std::fs::remove_file(dir.join(CLEAN_EXIT_FILE));
    let base = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    let run = |flags: u32| {
        Command::new(&exe)
            .creation_flags(flags)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    };
    let r = match run(base | CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED_CODE) => run(base),
        other => other,
    };
    match r {
        Ok(c) => guard_note(&format!("restarted Echo, pid {}", c.id())),
        Err(e) => guard_note(&format!("cannot restart Echo: {e}")),
    }
}

/// For `--restore`: same logic with retries limited to a few seconds, returns a human report.
pub fn restore_now(dir: &Path) -> (bool, String) {
    let api = api_from_env();
    let mut notes = Vec::new();
    let mut ok = true;
    if journal::exists(dir) {
        let start = Instant::now();
        loop {
            match restore_from_journal(dir, api.as_ref()) {
                Ok(r) => {
                    notes.push(format!("taskbar restored ({r:?})"));
                    break;
                }
                Err(e) => {
                    if start.elapsed() > Duration::from_secs(10) {
                        ok = false;
                        notes.push(format!("cannot restore: {e}; the journal is kept, try again"));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        }
    }
    if crate::notifications::journal_exists(dir) {
        match crate::notifications::restore_from_journal(dir) {
            Ok(n) => notes.push(format!("notification banners restored ({n})")),
            Err(e) => {
                ok = false;
                notes.push(format!("cannot restore notification banners: {e}"));
            }
        }
    }
    if notes.is_empty() {
        return (true, "nothing to restore (no taskbar or notification journal)".into());
    }
    (ok, notes.join("; "))
}
