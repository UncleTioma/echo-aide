use std::fmt;
use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use super::SttError;

pub const DEFAULT_STT_TIMEOUT: Duration = Duration::from_secs(120);
const DRAIN_AFTER_KILL: Duration = Duration::from_millis(500);
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

type WaitCell = (Mutex<WaitState>, Condvar);

#[derive(Default)]
struct CancelInner {
    cancelled: bool,
    next_id: AtomicU64,
    waiters: Vec<(u64, Weak<WaitCell>)>,
}

#[derive(Clone, Default)]
pub struct CancelToken {
    inner: Arc<Mutex<CancelInner>>,
}

impl fmt::Debug for CancelToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancelToken").field("cancelled", &self.is_cancelled()).finish()
    }
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        let waiters = {
            let Ok(mut inner) = self.inner.lock() else {
                return;
            };
            inner.cancelled = true;
            let mut active = Vec::new();
            inner.waiters.retain(|(_, weak)| {
                if let Some(arc) = weak.upgrade() {
                    active.push(arc);
                    true
                } else {
                    false
                }
            });
            active
        };
        for waiter in waiters {
            if let Ok(mut state) = waiter.0.lock() {
                state.cancelled = true;
                if let Some(child) = state.child.as_mut() {
                    let _ = child.kill();
                }
            }
            waiter.1.notify_all();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.lock().is_ok_and(|g| g.cancelled)
    }

    pub fn cancel_on_drop(&self) -> CancelOnDrop {
        CancelOnDrop { token: self.clone(), disarmed: false }
    }

    fn register(&self, waiter: &Arc<(Mutex<WaitState>, Condvar)>) -> Result<u64, SttError> {
        let Ok(mut inner) = self.inner.lock() else {
            return Err(SttError::Cancelled);
        };
        if inner.cancelled {
            return Err(SttError::Cancelled);
        }
        let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
        inner.waiters.retain(|(_, w)| w.strong_count() > 0);
        inner.waiters.push((id, Arc::downgrade(waiter)));
        Ok(id)
    }

    fn unregister(&self, id: u64) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.waiters.retain(|(entry_id, w)| *entry_id != id && w.strong_count() > 0);
        }
    }
}

#[derive(Debug)]
pub struct CancelOnDrop {
    token: CancelToken,
    disarmed: bool,
}

impl CancelOnDrop {
    pub fn new(token: CancelToken) -> Self {
        Self { token, disarmed: false }
    }

    pub fn token(&self) -> &CancelToken {
        &self.token
    }

    pub fn disarm(&mut self) {
        self.disarmed = true;
    }
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if !self.disarmed {
            self.token.cancel();
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessSpec<'a> {
    pub program: &'a Path,
    pub args: &'a [String],
    pub timeout: Duration,
    pub cancel: &'a CancelToken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit_code: i32,
}

pub trait ProcessRunner: Send + Sync {
    fn run(&self, spec: &ProcessSpec<'_>) -> Result<ProcessOutput, SttError>;
}

struct WaitState {
    child: Option<Child>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_done: bool,
    stderr_done: bool,
    cancelled: bool,
}

struct RunCleanup<'a> {
    token: &'a CancelToken,
    reg_id: u64,
    waiter: Arc<(Mutex<WaitState>, Condvar)>,
}

impl Drop for RunCleanup<'_> {
    fn drop(&mut self) {
        self.token.unregister(self.reg_id);
        let child = self.waiter.0.lock().ok().and_then(|mut g| g.child.take());
        if let Some(mut child) = child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemProcessRunner;

impl SystemProcessRunner {
    pub fn new() -> Self {
        Self
    }
}

fn spawn_pipe_reader<R: Read + Send + 'static>(
    mut pipe: R,
    waiter: Arc<(Mutex<WaitState>, Condvar)>,
    is_stdout: bool,
) -> Option<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name(if is_stdout { "stt-stdout" } else { "stt-stderr" }.into())
        .spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            if let Ok(mut state) = waiter.0.lock() {
                if is_stdout {
                    state.stdout = buf;
                    state.stdout_done = true;
                } else {
                    state.stderr = buf;
                    state.stderr_done = true;
                }
            }
            waiter.1.notify_all();
        })
        .ok()
}

fn kill_and_take(waiter: &Arc<(Mutex<WaitState>, Condvar)>) -> Option<Child> {
    let child = waiter.0.lock().ok().and_then(|mut s| s.child.take());
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
        return Some(child);
    }
    None
}

impl ProcessRunner for SystemProcessRunner {
    fn run(&self, spec: &ProcessSpec<'_>) -> Result<ProcessOutput, SttError> {
        let waiter = Arc::new((
            Mutex::new(WaitState {
                child: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                stdout_done: false,
                stderr_done: false,
                cancelled: false,
            }),
            Condvar::new(),
        ));
        let reg_id = spec.cancel.register(&waiter)?;
        let _cleanup = RunCleanup { token: spec.cancel, reg_id, waiter: Arc::clone(&waiter) };

        #[cfg(windows)]
        if echo_platform::vc_runtime::missing_for(spec.program) {
            return Err(SttError::RuntimeMissing);
        }

        let mut cmd = Command::new(spec.program);
        cmd.args(spec.args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| SttError::Io(e.to_string()))?;
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        {
            let mut state = waiter.0.lock().map_err(|_| SttError::Cancelled)?;
            if state.cancelled {
                drop(state);
                let _ = child.kill();
                let _ = child.wait();
                return Err(SttError::Cancelled);
            }
            state.child = Some(child);
        }

        let stdout_handle = stdout_pipe.and_then(|p| spawn_pipe_reader(p, Arc::clone(&waiter), true));
        let stderr_handle = stderr_pipe.and_then(|p| spawn_pipe_reader(p, Arc::clone(&waiter), false));

        if stdout_handle.is_none() || stderr_handle.is_none() {
            if let Ok(mut state) = waiter.0.lock() {
                if stdout_handle.is_none() {
                    state.stdout_done = true;
                }
                if stderr_handle.is_none() {
                    state.stderr_done = true;
                }
            }
        }

        let start = Instant::now();
        let mut guard = waiter.0.lock().map_err(|_| SttError::Cancelled)?;
        loop {
            if guard.cancelled {
                drop(guard);
                let _ = kill_and_take(&waiter);
                return Err(SttError::Cancelled);
            }
            if guard.stdout_done && guard.stderr_done {
                let child = guard.child.take();
                let stdout = std::mem::take(&mut guard.stdout);
                let stderr = std::mem::take(&mut guard.stderr);
                drop(guard);

                if let Some(h) = stdout_handle {
                    let _ = h.join();
                }
                if let Some(h) = stderr_handle {
                    let _ = h.join();
                }

                let Some(mut child) = child else {
                    return Err(SttError::Cancelled);
                };
                let status = child.wait().map_err(|e| SttError::Io(e.to_string()))?;
                if spec.cancel.is_cancelled() {
                    return Err(SttError::Cancelled);
                }
                let exit_code = status.code().unwrap_or(1);
                if !status.success() {
                    return Err(error_for_exit(exit_code, &stderr));
                }
                return Ok(ProcessOutput { stdout, stderr, exit_code });
            }

            let elapsed = start.elapsed();
            if elapsed >= spec.timeout {
                drop(guard);
                let _ = kill_and_take(&waiter);
                let drain_until = Instant::now() + DRAIN_AFTER_KILL;
                if let Ok(mut g) = waiter.0.lock() {
                    while !(g.stdout_done && g.stderr_done) {
                        let left = drain_until.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        let (next, _) = waiter.1.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner());
                        g = next;
                    }
                }
                return Err(SttError::Timeout);
            }

            let remaining = spec.timeout - elapsed;
            let (next, _) = waiter.1.wait_timeout(guard, remaining).map_err(|_| SttError::Cancelled)?;
            guard = next;
        }
    }
}

#[cfg(windows)]
const STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;
#[cfg(not(windows))]
const STATUS_DLL_NOT_FOUND: i32 = -1_073_741_515;

fn error_for_exit(exit_code: i32, stderr: &[u8]) -> SttError {
    if exit_code == STATUS_DLL_NOT_FOUND {
        return SttError::RuntimeMissing;
    }
    SttError::ProcessFailed {
        message: format!("exit status {exit_code}"),
        stderr: String::from_utf8_lossy(stderr).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pre_cancelled_token_never_spawns() {
        let cancel = CancelToken::new();
        cancel.cancel();
        let runner = SystemProcessRunner::new();
        let args = Vec::new();
        let err = runner
            .run(&ProcessSpec {
                program: Path::new("definitely-missing-binary.exe"),
                args: &args,
                timeout: Duration::from_secs(1),
                cancel: &cancel,
            })
            .unwrap_err();
        assert_eq!(err, SttError::Cancelled);
    }

    #[cfg(windows)]
    fn system_ping() -> std::path::PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| std::ffi::OsString::from(r"C:\Windows"));
        std::path::PathBuf::from(root).join("System32").join("ping.exe")
    }

    #[cfg(windows)]
    #[test]
    fn timeout_kills_sidecar_quickly() {
        let runner = SystemProcessRunner::new();
        let cancel = CancelToken::new();
        let ping = system_ping();
        let args = vec!["-n".into(), "30".into(), "127.0.0.1".into()];
        let started = Instant::now();
        let err = runner
            .run(&ProcessSpec { program: &ping, args: &args, timeout: Duration::from_millis(200), cancel: &cancel })
            .unwrap_err();
        assert_eq!(err, SttError::Timeout);
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    }

    #[cfg(windows)]
    #[test]
    fn cancel_kills_sidecar_immediately() {
        let runner = SystemProcessRunner::new();
        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        let stopper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            trigger.cancel();
        });
        let ping = system_ping();
        let args = vec!["-n".into(), "30".into(), "127.0.0.1".into()];
        let started = Instant::now();
        let err = runner
            .run(&ProcessSpec { program: &ping, args: &args, timeout: Duration::from_secs(30), cancel: &cancel })
            .unwrap_err();
        stopper.join().unwrap();
        assert_eq!(err, SttError::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    }

    #[cfg(windows)]
    #[test]
    fn drop_guard_kills_sidecar() {
        let runner = SystemProcessRunner::new();
        let cancel = CancelToken::new();
        let drop_guard = cancel.cancel_on_drop();
        let dropper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            drop(drop_guard);
        });
        let ping = system_ping();
        let args = vec!["-n".into(), "30".into(), "127.0.0.1".into()];
        let started = Instant::now();
        let err = runner
            .run(&ProcessSpec { program: &ping, args: &args, timeout: Duration::from_secs(30), cancel: &cancel })
            .unwrap_err();
        dropper.join().unwrap();
        assert_eq!(err, SttError::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(3), "{:?}", started.elapsed());
    }

    #[test]
    fn dll_not_found_exit_code_maps_to_runtime_missing() {
        let err = error_for_exit(0xC000_0135_u32 as i32, b"ignored");
        assert_eq!(err, SttError::RuntimeMissing);
        #[cfg(windows)]
        assert_eq!(err.to_string(), echo_platform::vc_runtime::message());
        assert!(matches!(error_for_exit(1, b"boom"), SttError::ProcessFailed { .. }));
    }
}
