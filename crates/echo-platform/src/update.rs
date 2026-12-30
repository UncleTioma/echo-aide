//! Windows side of the updater: the `--version` check, the swap and the handover.

use std::io::{self, Read};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use echo_core::update::flow::{self, Probe, Step, Verdict, ROLLBACK_MARKER};
use echo_core::update::{
    parse_version_output, rollback_executable, BinaryVerifier, SemVer, UpdateError, UpdateManifest, UpdateTransport,
};
use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

use crate::job::CREATE_NO_WINDOW;
use crate::msgwin;

fn io_err(what: &str, e: io::Error) -> UpdateError {
    UpdateError::Io(format!("{what}: {e}"))
}

/// Kills the child if it is still running after `limit`.
fn wait_limited(child: &mut Child, limit: Duration) -> io::Result<std::process::ExitStatus> {
    let end = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if Instant::now() >= end {
            let _ = child.kill();
            return child.wait();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What `exe --version` answers, if it is an Echo of this kind. Never ask the old (Go) Echo:
/// it ignores the argument and starts.
pub fn version_of(exe: &Path) -> Result<SemVer, String> {
    let mut child = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("it did not start: {e}"))?;
    let status = wait_limited(&mut child, Duration::from_secs(10)).map_err(|e| e.to_string())?;
    let mut text = String::new();
    if let Some(pipe) = child.stdout.take() {
        let _ = pipe.take(4096).read_to_string(&mut text);
    }
    match parse_version_output(&text) {
        Some(v) if status.success() && text.trim_start().starts_with("Echo ") => Ok(v),
        _ => Err(format!("no version answer ({status}): {}", text.trim())),
    }
}

/// The downloaded exe must answer `--version` with `Echo x.y.z`.
pub struct VersionCheck;

impl BinaryVerifier for VersionCheck {
    fn verify_version(&self, exe: &Path, expected: &str) -> Result<(), UpdateError> {
        let got = version_of(exe).map_err(UpdateError::VersionCheckFailed)?;
        match SemVer::parse(expected) {
            Ok(want) if got == want => Ok(()),
            _ => Err(UpdateError::VersionCheckFailed(format!("it is {got}, not {expected}"))),
        }
    }
}

/// Puts the new version in place of `exe` and starts the old one as the handover; the caller quits next.
pub fn install(
    transport: &dyn UpdateTransport,
    manifest: &UpdateManifest,
    exe: &Path,
    on_step: &mut dyn FnMut(Step),
) -> Result<(), UpdateError> {
    let out = flow::download_and_swap(transport, &VersionCheck, manifest, exe, on_step)?;
    if crate::quiet::quiet() {
        crate::quiet::blocked("spawn", &out.backup_exe.to_string_lossy(), "--handover");
        return Ok(());
    }
    let started = Command::new(&out.backup_exe).arg("--handover").arg(std::process::id().to_string()).arg(exe).spawn();
    if let Err(e) = started {
        rollback_executable(exe, &out.backup_exe)?;
        return Err(io_err("cannot start the handover", e));
    }
    Ok(())
}

/// Waits for a process to end; true when it is gone.
fn wait_pid(pid: u32, limit: Duration) -> bool {
    // SAFETY: the handle is used only here and closed below.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return true;
        };
        let gone = WaitForSingleObject(h, limit.as_millis() as u32) != WAIT_TIMEOUT;
        let _ = CloseHandle(h);
        gone
    }
}

struct Started<'a> {
    child: Child,
    class: &'a str,
}

impl Probe for Started<'_> {
    fn exited(&mut self) -> Option<bool> {
        self.child.try_wait().ok().flatten().map(|s| s.success())
    }
    fn has_window(&mut self) -> bool {
        msgwin::find(self.class).is_some()
    }
    fn sleep(&mut self, step: Duration) {
        std::thread::sleep(step);
    }
}

/// Runs in the old exe (renamed): wait for the old copy, start the new one, roll back if it fails
/// within `watch` ([`flow::WATCH_FOR`]).
pub fn handover(
    old_pid: u32,
    target: &Path,
    window_class: &str,
    data_dir: &Path,
    watch: Duration,
) -> Result<Verdict, UpdateError> {
    let backup = std::env::current_exe().map_err(|e| io_err("own path", e))?;
    let start = || Command::new(target).spawn();
    if !wait_pid(old_pid, Duration::from_secs(60)) {
        // The old copy stays, so put its file back.
        rollback_executable(target, &backup)?;
        return Err(UpdateError::Io("the old copy did not quit".into()));
    }
    let verdict = match start() {
        Ok(child) => {
            let mut new = Started { child, class: window_class };
            let verdict = flow::watch(&mut new, watch);
            if verdict != Verdict::Healthy {
                let _ = new.child.kill();
                let _ = new.child.wait();
            }
            verdict
        }
        Err(_) => Verdict::Died,
    };
    if verdict != Verdict::Healthy {
        rollback_executable(target, &backup)?;
        let _ = std::fs::write(data_dir.join(ROLLBACK_MARKER), format!("{verdict:?}\n"));
        start().map_err(|e| io_err("cannot start the previous version", e))?;
    }
    Ok(verdict)
}
