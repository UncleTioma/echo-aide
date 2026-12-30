//! Running a command as a child process: argv only (never a shell string), no console flash,
//! a Job Object that kills the whole process tree on timeout/abort/finish, and capped output.
//!
//! What may run is decided by `echo-core::commands`; this module only runs it.

use std::io::{self, Read};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

/// Time limit of one command (Go `CommandTimeout`).
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Default limit of captured output, both streams together.
pub const DEFAULT_MAX_OUTPUT: usize = 1024 * 1024;

const CREATE_SUSPENDED: u32 = 0x0000_0004;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Longer lines are delivered in pieces so a child never blocks and memory stays bounded.
const MAX_LINE: usize = 64 * 1024;
/// How long descendants may keep the pipes open after the command itself has exited.
const LINGER_AFTER_EXIT: Duration = Duration::from_secs(2);
/// How long to wait for the pipes to close after the job was terminated.
const DRAIN_AFTER_KILL: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Debug)]
pub struct ExecSpec {
    /// Bare name (looked up only in System32) or an absolute local path.
    pub program: String,
    /// Passed as separate argv entries; no shell interprets them.
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Keep only lines containing this text.
    pub line_filter: Option<String>,
    pub timeout: Duration,
    pub max_output: usize,
    /// Only for commands that open their own UI; otherwise no console window appears.
    pub show_window: bool,
}

impl ExecSpec {
    pub fn new(program: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            cwd: None,
            line_filter: None,
            timeout: COMMAND_TIMEOUT,
            max_output: DEFAULT_MAX_OUTPUT,
            show_window: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecStatus {
    Done,
    Stopped,
    Timeout,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputLine {
    pub stream: Stream,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct ExecOutcome {
    /// Never 0 when the status is not `Done`.
    pub exit_code: i32,
    pub status: ExecStatus,
    pub duration: Duration,
    pub output: Vec<OutputLine>,
    /// Output beyond `max_output` was dropped.
    pub truncated: bool,
}

impl ExecOutcome {
    pub fn success(&self) -> bool {
        self.exit_code == 0 && self.status == ExecStatus::Done
    }
}

/// Stops a running command from another thread.
#[derive(Clone, Debug, Default)]
pub struct AbortHandle(Arc<AtomicBool>);

impl AbortHandle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn abort(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_aborted(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn refuse(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, msg.to_string())
}

/// Turns a program name into the exact file to start, so neither the current directory nor
/// `PATH` can substitute another binary. Batch files are refused: `cmd.exe` would parse the args.
pub fn resolve_program(program: &str) -> io::Result<PathBuf> {
    if program.is_empty() {
        return Err(refuse("empty program name"));
    }
    let path = if program.contains(['/', '\\', ':']) {
        let p = Path::new(program);
        if !p.is_absolute() || program.starts_with("\\\\") || program.starts_with("//") {
            return Err(refuse("the program must be an absolute local path"));
        }
        p.to_path_buf()
    } else {
        let root = std::env::var_os("SystemRoot").ok_or_else(|| refuse("SystemRoot is not set"))?;
        let mut p = PathBuf::from(root).join("System32").join(program);
        if p.extension().is_none() {
            p.set_extension("exe");
        }
        p
    };
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    // Windows drops trailing dots and spaces, which would hide a `.bat` from the check above.
    if ext != "exe" && ext != "com" {
        return Err(refuse("only .exe and .com programs can run"));
    }
    if !path.is_file() {
        return Err(io::Error::new(io::ErrorKind::NotFound, format!("program not found: {}", path.display())));
    }
    Ok(path)
}

struct Job(HANDLE);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: no security attributes, unnamed job; the handle is owned by `Job`.
        let job = Job(unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(io::Error::other)?);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` matches the information class and its size is passed with it.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(io::Error::other)?;
        Ok(job)
    }

    fn assign(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are alive for the duration of the call.
        unsafe { AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle())) }.map_err(io::Error::other)
    }

    fn terminate(&self) {
        // SAFETY: the job handle is valid; an already empty job is not an error worth reporting.
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: closing the only handle; KILL_ON_JOB_CLOSE ends whatever is still running.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Resumes the main thread of a process created suspended (std does not expose its handle).
fn resume_process(pid: u32) -> io::Result<()> {
    // SAFETY: a thread snapshot; closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.map_err(io::Error::other)?;
    let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut resumed = false;
    // SAFETY: `entry.dwSize` is set and `snap` is a thread snapshot.
    let mut more = unsafe { Thread32First(snap, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: open with the single right needed; the handle is closed right after use.
            if let Ok(thread) = unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) } {
                // SAFETY: `thread` is a valid thread handle with suspend/resume access.
                resumed |= unsafe { ResumeThread(thread) } != u32::MAX;
                // SAFETY: closing the handle opened above.
                let _ = unsafe { CloseHandle(thread) };
            }
        }
        // SAFETY: same snapshot and entry as above.
        more = unsafe { Thread32Next(snap, &mut entry) }.is_ok();
    }
    // SAFETY: closing the snapshot opened above.
    let _ = unsafe { CloseHandle(snap) };
    if resumed {
        Ok(())
    } else {
        Err(io::Error::other("could not resume the new process"))
    }
}

/// UTF-8 when it is valid, otherwise the OEM code page that console tools print in.
fn decode(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: the slices carry their lengths; the first call only measures.
    let len = unsafe { MultiByteToWideChar(CP_OEMCP, flags, bytes, None) };
    if len <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut wide = vec![0u16; len as usize];
    // SAFETY: `wide` has exactly the measured length.
    let written = unsafe { MultiByteToWideChar(CP_OEMCP, flags, bytes, Some(&mut wide)) };
    wide.truncate(written.max(0) as usize);
    String::from_utf16_lossy(&wide)
}

fn read_lines(mut pipe: impl Read, stream: Stream, tx: SyncSender<(Stream, Vec<u8>)>) {
    let mut buf = vec![0u8; 8192];
    let mut line: Vec<u8> = Vec::new();
    loop {
        let n = match pipe.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        for &b in &buf[..n] {
            if b == b'\n' {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if tx.send((stream, std::mem::take(&mut line))).is_err() {
                    return;
                }
            } else {
                line.push(b);
                if line.len() >= MAX_LINE && tx.send((stream, std::mem::take(&mut line))).is_err() {
                    return;
                }
            }
        }
    }
    if !line.is_empty() {
        let _ = tx.send((stream, line));
    }
}

struct Capture<'a> {
    filter: Option<&'a str>,
    left: usize,
    output: Vec<OutputLine>,
    truncated: bool,
}

impl Capture<'_> {
    fn take(&mut self, stream: Stream, bytes: &[u8], on_line: &mut dyn FnMut(&OutputLine)) {
        let mut text = decode(bytes);
        if self.filter.is_some_and(|f| !text.contains(f)) || self.truncated {
            return;
        }
        // Each line costs at least 1 so that endless empty lines are bounded too.
        if text.len() + 1 > self.left {
            let mut end = self.left.min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            self.truncated = true;
            if text.is_empty() {
                return;
            }
        }
        self.left = self.left.saturating_sub(text.len() + 1);
        let line = OutputLine { stream, text };
        on_line(&line);
        self.output.push(line);
    }
}

/// Starts the command and blocks until it ends, is aborted or times out. `on_line` receives the
/// captured lines as they arrive. Call from a worker thread. An error means nothing ran.
pub fn run(spec: &ExecSpec, abort: &AbortHandle, on_line: &mut dyn FnMut(&OutputLine)) -> io::Result<ExecOutcome> {
    let program = resolve_program(&spec.program)?;
    // Never start a command that was cancelled before it began.
    if abort.is_aborted() {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "command not started: cancelled"));
    }
    let job = Job::new()?;

    let mut cmd = Command::new(program);
    cmd.args(&spec.args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = &spec.cwd {
        cmd.current_dir(dir);
    }
    let window = if spec.show_window { 0 } else { CREATE_NO_WINDOW };
    // Suspended until it is inside the job, so no descendant can be born outside it.
    cmd.creation_flags(window | CREATE_SUSPENDED);

    let start = Instant::now();
    let mut child = cmd.spawn()?;
    if let Err(e) = job.assign(&child).and_then(|()| resume_process(child.id())) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }

    let (tx, rx) = sync_channel::<(Stream, Vec<u8>)>(256);
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        thread::Builder::new().name("exec-stdout".into()).spawn(move || read_lines(out, Stream::Stdout, tx))?;
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        thread::Builder::new().name("exec-stderr".into()).spawn(move || read_lines(err, Stream::Stderr, tx))?;
    }
    drop(tx);

    let mut capture =
        Capture { filter: spec.line_filter.as_deref(), left: spec.max_output, output: Vec::new(), truncated: false };
    let mut status = ExecStatus::Done;
    let mut killed_at: Option<Instant> = None;
    let mut exited_at: Option<Instant> = None;
    let mut pipes_open = true;
    let exit = loop {
        if exited_at.is_none() && child.try_wait()?.is_some() {
            exited_at = Some(Instant::now());
        }
        if killed_at.is_none() {
            if exited_at.is_none() && abort.is_aborted() {
                status = ExecStatus::Stopped;
                killed_at = Some(Instant::now());
            } else if start.elapsed() >= spec.timeout && (exited_at.is_none() || pipes_open) {
                if exited_at.is_none() {
                    status = ExecStatus::Timeout;
                }
                killed_at = Some(Instant::now());
            } else if exited_at.is_some_and(|t| t.elapsed() >= LINGER_AFTER_EXIT) && pipes_open {
                killed_at = Some(Instant::now());
            }
            if killed_at.is_some() {
                job.terminate();
            }
        }
        if pipes_open {
            match rx.recv_timeout(POLL) {
                Ok((stream, bytes)) => capture.take(stream, &bytes, on_line),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => pipes_open = false,
            }
        } else if exited_at.is_none() {
            thread::sleep(POLL / 5);
        }
        if !pipes_open || killed_at.is_some_and(|t| t.elapsed() >= DRAIN_AFTER_KILL) {
            if let Some(code) = child.try_wait()? {
                break code;
            }
        }
    };

    let mut exit_code = exit.code().unwrap_or(1);
    if status != ExecStatus::Done && exit_code == 0 {
        exit_code = 1;
    }
    Ok(ExecOutcome {
        exit_code,
        status,
        duration: start.elapsed(),
        output: capture.output,
        truncated: capture.truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(program: &str, args: &[&str]) -> ExecSpec {
        let mut s = ExecSpec::new(program, args.iter().map(|a| a.to_string()).collect());
        s.timeout = Duration::from_secs(30);
        s
    }

    fn run_quiet(s: &ExecSpec) -> ExecOutcome {
        run(s, &AbortHandle::new(), &mut |_| {}).expect("command runs")
    }

    fn texts(o: &ExecOutcome) -> String {
        o.output.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn echo_is_captured_and_streamed() {
        let mut streamed = Vec::new();
        let o =
            run(&spec("cmd", &["/c", "echo", "hello world"]), &AbortHandle::new(), &mut |l| streamed.push(l.clone()))
                .unwrap();
        assert!(o.success(), "{o:?}");
        assert!(texts(&o).contains("hello world"));
        assert_eq!(streamed, o.output);
    }

    #[test]
    fn exit_code_and_stderr() {
        let o = run_quiet(&spec("cmd", &["/c", "echo oops 1>&2 & exit 3"]));
        assert_eq!((o.exit_code, o.status, o.success()), (3, ExecStatus::Done, false));
        assert!(o.output.iter().any(|l| l.stream == Stream::Stderr && l.text.contains("oops")));
    }

    #[test]
    fn arguments_are_not_interpreted_by_a_shell() {
        let o = run_quiet(&spec("where", &["nothing & echo INJECTED | echo INJECTED"]));
        assert!(!o.success());
        assert!(!o.output.iter().any(|l| l.text.trim() == "INJECTED"), "{o:?}");
    }

    #[test]
    fn line_filter_replaces_findstr() {
        let mut s = spec("cmd", &["/c", "echo keep-1 & echo drop & echo keep-2"]);
        s.line_filter = Some("keep".into());
        let o = run_quiet(&s);
        assert_eq!(o.output.len(), 2, "{o:?}");
    }

    #[test]
    fn timeout_kills_the_whole_tree() {
        // ping is a grandchild that holds the pipe: finishing quickly proves it was killed too.
        let mut s = spec("cmd", &["/c", "ping -n 30 127.0.0.1"]);
        s.timeout = Duration::from_millis(500);
        let t = Instant::now();
        let o = run_quiet(&s);
        assert_eq!(o.status, ExecStatus::Timeout);
        assert_ne!(o.exit_code, 0);
        // Far below ping's 29 s; a loaded machine has gone just past 2.5 s.
        assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    }

    #[test]
    fn abort_stops_a_running_command() {
        let abort = AbortHandle::new();
        let other = abort.clone();
        let t = Instant::now();
        let stopper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(400));
            other.abort();
        });
        let o = run(&spec("ping", &["-n", "30", "127.0.0.1"]), &abort, &mut |_| {}).unwrap();
        stopper.join().unwrap();
        assert_eq!(o.status, ExecStatus::Stopped);
        assert_ne!(o.exit_code, 0);
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    }

    #[test]
    fn cancelled_before_start_never_starts() {
        let abort = AbortHandle::new();
        abort.abort();
        let e = run(&spec("ping", &["127.0.0.1"]), &abort, &mut |_| {}).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
    }

    #[test]
    fn descendants_do_not_outlive_the_command() {
        // The shell exits at once, the background ping keeps the pipe: it is ended after a grace.
        let t = Instant::now();
        let o = run_quiet(&spec("cmd", &["/c", "start /b ping -n 30 127.0.0.1"]));
        assert_eq!(o.status, ExecStatus::Done);
        assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    }

    #[test]
    fn output_is_capped() {
        let mut s = spec("cmd", &["/c", "for /L %i in (1,1,3000) do @echo 0123456789012345678901234567890123456789"]);
        s.max_output = 4096;
        let o = run_quiet(&s);
        assert!(o.truncated);
        assert!(o.success(), "the child is drained, not blocked: {o:?}");
        assert!(o.output.iter().map(|l| l.text.len()).sum::<usize>() <= 4096);
    }

    #[test]
    fn huge_line_is_kept_in_pieces() {
        let root = std::env::var("SystemRoot").unwrap();
        let ps = format!("{root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        let mut s = spec(&ps, &["-NoProfile", "-NonInteractive", "-Command", "[Console]::Out.Write('a' * 2097152)"]);
        s.max_output = 4 * 1024 * 1024;
        let o = run_quiet(&s);
        assert!(o.success(), "{:?}", o.status);
        assert!(!o.truncated);
        assert!(o.output.iter().all(|l| l.text.len() <= MAX_LINE && l.text.bytes().all(|b| b == b'a')));
        assert_eq!(o.output.iter().map(|l| l.text.len()).sum::<usize>(), 2 * 1024 * 1024);
    }

    #[test]
    fn program_resolution_is_strict() {
        assert!(resolve_program("ping").unwrap().ends_with("ping.exe"));
        assert!(resolve_program("netstat.exe").is_ok());
        for bad in [
            "",
            "no-such-tool",
            "..\\ping.exe",
            ".\\ping",
            "C:ping.exe",
            "\\\\server\\share\\a.exe",
            "//server/share/a.exe",
            "C:\\x\\run.bat",
            "C:\\x\\run.cmd",
            "C:\\x\\run.bat.",
            "script.ps1",
        ] {
            assert!(resolve_program(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn oem_output_is_decoded() {
        assert_eq!(decode("привіт".as_bytes()), "привіт");
        // Not UTF-8: decoded with the OEM code page, never dropped.
        assert_eq!(decode(&[b'a', 0xFF, b'b']).chars().count(), 3);
    }
}
