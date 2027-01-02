//! Claude through the user's Claude Code login: `claude -p --output-format
//! stream-json` as a child process (no shell; the prompt goes through stdin).
//!
//! Only plain chat: Echo's own tools and images are refused, because the CLI
//! would run its own agent loop instead of handing the call back to us.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

#[cfg(windows)]
use echo_platform::job::Job;
use serde_json::Value;

use super::error::ProviderError;
use super::types::{ChatEvent, ChatRequest, ModelInfo, Part, Provider, Role};
use crate::http::{CancelToken, HttpError};
use crate::stream::{StreamEvent, Usage};

/// How often the worker looks at the cancel flag while the child is quiet.
const POLL: Duration = Duration::from_millis(50);
const STDERR_MAX: u64 = 4096;

pub struct ClaudeCodeProvider {
    /// `None`: look `claude` up in PATH when a request starts.
    program: Option<PathBuf>,
    /// Longest silence from the child before the request is abandoned.
    idle_timeout: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaudeCliState {
    CliMissing,
    NotSignedIn(String),
    Ready,
}

impl Default for ClaudeCodeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ClaudeCodeProvider {
    pub fn new() -> Self {
        Self { program: None, idle_timeout: Duration::from_secs(300) }
    }

    /// A specific executable (tests use a stub script).
    pub fn with_program(program: impl Into<PathBuf>) -> Self {
        Self { program: Some(program.into()), idle_timeout: Duration::from_secs(300) }
    }

    pub fn with_idle_timeout(mut self, d: Duration) -> Self {
        self.idle_timeout = d;
        self
    }

    /// Command line (without the program) for a request.
    pub fn build_args(&self, req: &ChatRequest) -> Result<Vec<String>, ProviderError> {
        check_supported(req)?;
        let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]
            .into_iter()
            .map(String::from)
            .collect();
        // No built-in tools and no saved session: a plain answer.
        args.extend(["--no-session-persistence", "--tools", "", "--strict-mcp-config"].map(String::from));
        let model = req.model.trim();
        if !model.is_empty() {
            if !model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']')) {
                return Err(ProviderError::BadRequest(format!("bad model id: {model}")));
            }
            args.extend(["--model".to_string(), model.to_string()]);
        }
        if let Some(sys) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            args.extend(["--system-prompt".to_string(), sys.to_string()]);
        }
        Ok(args)
    }

    /// What goes to stdin: the single user message, or a transcript.
    pub fn build_prompt(req: &ChatRequest) -> String {
        if let [m] = req.messages.as_slice() {
            if m.role == Role::User {
                return m.text();
            }
        }
        let mut out = String::new();
        for m in &req.messages {
            let who = if m.role == Role::User { "User" } else { "Assistant" };
            out.push_str(who);
            out.push_str(": ");
            out.push_str(&m.text());
            out.push_str("\n\n");
        }
        out.push_str("Assistant:");
        out
    }

    fn resolve(&self) -> Result<PathBuf, ProviderError> {
        match &self.program {
            Some(p) => Ok(p.clone()),
            None => find_in_path("claude")
                .ok_or_else(|| ProviderError::Unavailable("Claude Code (`claude`) was not found in PATH".into())),
        }
    }

    pub fn probe_state(&self, cancel: &CancelToken) -> ClaudeCliState {
        let Ok(program) = self.resolve() else {
            return ClaudeCliState::CliMissing;
        };
        if self.program.is_some() && !program.is_file() {
            return ClaudeCliState::CliMissing;
        }
        probe_auth_status(&program, Duration::from_secs(4), cancel)
    }
}

fn probe_auth_status(program: &Path, timeout: Duration, cancel: &CancelToken) -> ClaudeCliState {
    let mut cmd = Command::new(program);
    cmd.args(["auth", "status"]);
    probe_auth_cmd(cmd, timeout, cancel)
}

fn probe_auth_cmd(mut cmd: Command, timeout: Duration, cancel: &CancelToken) -> ClaudeCliState {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN");
    let mut child = match ChildGuard::spawn(&mut cmd) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return ClaudeCliState::CliMissing,
        Err(e) => return ClaudeCliState::NotSignedIn(e.to_string()),
    };
    let stdout = child.child.stdout.take();
    let stderr = child.child.stderr.take();
    let (done_tx, done_rx) = channel::<(Vec<u8>, Vec<u8>)>();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        if let Some(s) = stdout {
            let _ = s.take(STDERR_MAX * 2).read_to_end(&mut out);
        }
        let mut err = Vec::new();
        if let Some(s) = stderr {
            let _ = s.take(STDERR_MAX).read_to_end(&mut err);
        }
        let _ = done_tx.send((out, err));
    });
    let started = Instant::now();
    let (out_bytes, err_bytes) = loop {
        if cancel.is_cancelled() {
            child.kill_tree();
            return ClaudeCliState::NotSignedIn("cancelled".into());
        }
        if started.elapsed() >= timeout {
            child.kill_tree();
            return ClaudeCliState::NotSignedIn("Claude Code status check timed out".into());
        }
        match done_rx.recv_timeout(POLL) {
            Ok(pair) => break pair,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break (Vec::new(), Vec::new()),
        }
    };
    let success = child.child.wait().is_ok_and(|s| s.success());
    let out = String::from_utf8_lossy(&out_bytes).into_owned();
    let err = String::from_utf8_lossy(&err_bytes).into_owned();
    if let Ok(v) = serde_json::from_str::<Value>(out.trim()) {
        if let Some(logged_in) = v["loggedIn"].as_bool().or_else(|| v["logged_in"].as_bool()) {
            return if logged_in { ClaudeCliState::Ready } else { ClaudeCliState::NotSignedIn("not logged in".into()) };
        }
    }
    let combined = format!("{out} {err}").to_lowercase();
    if success && !combined.contains("not logged in") && !combined.contains("logged in: false") {
        ClaudeCliState::Ready
    } else {
        let detail = if err.trim().is_empty() { out.trim() } else { err.trim() };
        ClaudeCliState::NotSignedIn(detail.chars().take(200).collect())
    }
}

fn check_supported(req: &ChatRequest) -> Result<(), ProviderError> {
    if !req.tools.is_empty() {
        return Err(ProviderError::BadRequest("the Claude Code provider does not support tool calls".into()));
    }
    let unsupported = req.messages.iter().flat_map(|m| &m.parts).any(|p| !matches!(p, Part::Text(_)));
    if unsupported {
        return Err(ProviderError::BadRequest("the Claude Code provider takes text only".into()));
    }
    if req.messages.is_empty() {
        return Err(ProviderError::BadRequest("no messages".into()));
    }
    Ok(())
}

/// Only a real executable: batch files would go through `cmd.exe` (a shell),
/// which also cannot take a multi-line system prompt.
fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| executable_in(&dir, name))
}

/// `claude.exe` in `dir` (native install), or the executable the npm shim
/// `claude.cmd` next to it would run.
fn executable_in(dir: &Path, name: &str) -> Option<PathBuf> {
    let exe = dir.join(format!("{name}.exe"));
    if exe.is_file() {
        return Some(exe);
    }
    if !dir.join(format!("{name}.cmd")).is_file() {
        return None;
    }
    let inner = dir.join("node_modules").join("@anthropic-ai").join("claude-code").join("bin").join("claude.exe");
    inner.is_file().then_some(inner)
}

/// A CLI process and everything it starts, in a job object: all of it ends on a cancel, on drop
/// while the CLI still runs, and with Echo itself. `taskkill /T` is not enough: it ends children
/// before their parent, which then runs on, and it cannot find the children of a dead parent.
struct ChildGuard {
    child: Child,
    #[cfg(windows)]
    job: Job,
}

impl ChildGuard {
    /// Starts `cmd` without a window, inside the job before its first instruction.
    fn spawn(cmd: &mut Command) -> std::io::Result<Self> {
        #[cfg(windows)]
        {
            let job = Job::new()?;
            Ok(Self { child: job.spawn_no_window(cmd)?, job })
        }
        #[cfg(not(windows))]
        Ok(Self { child: cmd.spawn()? })
    }

    fn kill_tree(&mut self) {
        #[cfg(windows)]
        self.job.terminate();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            // It ended on its own: what it left running (an updater, say) is its business.
            #[cfg(windows)]
            self.job.release();
        } else {
            self.kill_tree();
        }
    }
}

/// State across lines.
#[derive(Default)]
pub struct LineState {
    streamed: bool,
}

/// One `stream-json` line → stream events (the terminal one is last).
pub fn parse_line(v: &Value, st: &mut LineState) -> Vec<ChatEvent> {
    let mut out = Vec::new();
    match v["type"].as_str() {
        Some("stream_event") => {
            let d = &v["event"]["delta"];
            if v["event"]["type"] == "content_block_delta" && d["type"] == "text_delta" {
                if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
                    st.streamed = true;
                    out.push(StreamEvent::Delta(t.to_string()));
                }
            }
        }
        // Without partial messages the whole text arrives here.
        Some("assistant") if !st.streamed => {
            for b in v["message"]["content"].as_array().into_iter().flatten() {
                if b["type"] == "text" {
                    if let Some(t) = b["text"].as_str().filter(|t| !t.is_empty()) {
                        st.streamed = true;
                        out.push(StreamEvent::Delta(t.to_string()));
                    }
                }
            }
        }
        Some("result") => {
            let text = v["result"].as_str().unwrap_or_default();
            if v["is_error"] == true || v["subtype"].as_str().is_some_and(|s| s != "success") {
                out.push(StreamEvent::Error(result_error(text, v["subtype"].as_str())));
            } else {
                if !st.streamed && !text.is_empty() {
                    out.push(StreamEvent::Delta(text.to_string()));
                }
                let u = &v["usage"];
                let usage =
                    Usage { input_tokens: u["input_tokens"].as_u64(), output_tokens: u["output_tokens"].as_u64() };
                let has = usage.input_tokens.is_some() || usage.output_tokens.is_some();
                out.push(StreamEvent::Done { usage: has.then_some(usage) });
            }
        }
        _ => {} // system/init, user, rate_limit_event, ...
    }
    out
}

/// Map the CLI's error text to the same classes the HTTP providers use.
fn result_error(text: &str, subtype: Option<&str>) -> HttpError {
    let msg: String = if text.is_empty() {
        subtype.unwrap_or("Claude Code failed").to_string()
    } else {
        text.chars().take(500).collect()
    };
    let l = msg.to_lowercase();
    let status = |s: u16| HttpError::Status { status: s, body: msg.clone(), retry_after: None };
    if l.contains("not logged in")
        || l.contains("/login")
        || l.contains("invalid api key")
        || l.contains("authentication")
    {
        status(401)
    } else if l.contains("usage limit") || l.contains("rate limit") || l.contains("limit reached") {
        status(429)
    } else {
        HttpError::Protocol(msg.clone())
    }
}

enum Msg {
    Line(String),
    /// stdout closed.
    Eof,
}

fn run(program: &Path, args: &[String], prompt: String, idle: Duration, cancel: &CancelToken, tx: &Sender<ChatEvent>) {
    let fail = |e: HttpError| {
        let _ = tx.send(StreamEvent::Error(e));
    };
    if cancel.is_cancelled() {
        return fail(HttpError::Cancelled);
    }
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // An API key in the environment would switch the CLI from the user's subscription to API billing.
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN");
    let mut child = match ChildGuard::spawn(&mut cmd) {
        Ok(c) => c,
        Err(e) => return fail(HttpError::Network(format!("cannot start Claude Code: {e}"))),
    };
    // The prompt can be long: feed it from a thread so a full pipe cannot deadlock us.
    if let Some(mut stdin) = child.child.stdin.take() {
        std::thread::spawn(move || {
            let _ = stdin.write_all(prompt.as_bytes());
        });
    }
    let (lines_tx, lines_rx) = channel::<Msg>();
    if let Some(out) = child.child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(out).split(b'\n') {
                match line {
                    Ok(b) => {
                        if lines_tx.send(Msg::Line(String::from_utf8_lossy(&b).into_owned())).is_err() {
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            let _ = lines_tx.send(Msg::Eof);
        });
    }
    let (err_tx, err_rx) = channel::<String>();
    if let Some(err) = child.child.stderr.take() {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.take(STDERR_MAX).read_to_end(&mut buf);
            let _ = err_tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
    }

    let mut st = LineState::default();
    let mut last = Instant::now();
    loop {
        if cancel.is_cancelled() {
            child.kill_tree();
            return fail(HttpError::Cancelled);
        }
        match lines_rx.recv_timeout(POLL) {
            Ok(Msg::Line(l)) => {
                last = Instant::now();
                let Ok(v) = serde_json::from_str::<Value>(l.trim()) else { continue };
                for ev in parse_line(&v, &mut st) {
                    let terminal = ev.is_terminal();
                    if tx.send(ev).is_err() || terminal {
                        // Receiver gone, or finished: the guard reaps the child.
                        return;
                    }
                }
            }
            Ok(Msg::Eof) | Err(RecvTimeoutError::Disconnected) => {
                let code = child.child.wait().ok().and_then(|s| s.code());
                let stderr = err_rx.recv_timeout(Duration::from_millis(500)).unwrap_or_default();
                let detail: String = stderr.trim().chars().take(300).collect();
                let text = format!("Claude Code ended without an answer (exit code {code:?}) {detail}");
                return fail(result_error_or(&detail, text));
            }
            Err(RecvTimeoutError::Timeout) => {
                if last.elapsed() > idle {
                    child.kill_tree();
                    return fail(HttpError::Timeout);
                }
            }
        }
    }
}

/// Stderr that says "not logged in" is an auth problem, anything else a protocol one.
fn result_error_or(stderr: &str, fallback: String) -> HttpError {
    match result_error(stderr, None) {
        e @ HttpError::Status { .. } => e,
        _ => HttpError::Protocol(fallback),
    }
}

impl Provider for ClaudeCodeProvider {
    fn id(&self) -> &str {
        "claude_code"
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        let (tx, rx) = channel();
        let prepared = self.build_args(req).and_then(|args| Ok((args, self.resolve()?)));
        match prepared {
            Err(e) => {
                let _ = tx.send(StreamEvent::Error(e.to_http()));
            }
            Ok((args, program)) => {
                let prompt = Self::build_prompt(req);
                let idle = self.idle_timeout;
                let spawned = std::thread::Builder::new()
                    .name("echo-claude-code".into())
                    .spawn(move || run(&program, &args, prompt, idle, &cancel, &tx));
                drop(spawned);
            }
        }
        rx
    }

    /// The CLI accepts these aliases for `--model`.
    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok([("sonnet", "Claude Sonnet"), ("opus", "Claude Opus"), ("haiku", "Claude Haiku")]
            .into_iter()
            .map(|(id, name)| ModelInfo {
                id: id.into(),
                display_name: name.into(),
                input_token_limit: None,
                output_token_limit: None,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_chat_loads_no_mcp_configuration() {
        let args = ClaudeCodeProvider::new()
            .build_args(&ChatRequest { messages: vec![crate::providers::Message::user("Hello")], ..Default::default() })
            .unwrap();
        assert!(args.iter().any(|a| a == "--strict-mcp-config"));
        assert!(!args.iter().any(|a| a == "--mcp-config"));
        assert!(args.windows(2).any(|pair| pair == ["--tools", ""]));
    }

    /// A CLI that ended on its own may leave something running (an updater): not ours to kill.
    #[cfg(windows)]
    #[test]
    fn a_finished_cli_keeps_what_it_left_running() {
        let dir = std::env::temp_dir().join(format!("echo-guard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("late.cmd"), "@ping -n 3 127.0.0.1 >nul\r\n@echo x > \"%~dp0done\"\r\n").unwrap();
        std::fs::write(dir.join("cli.cmd"), "@start \"\" /b cmd /c \"%~dp0late.cmd\"\r\n").unwrap();
        let mut cmd = Command::new(dir.join("cli.cmd"));
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let mut guard = ChildGuard::spawn(&mut cmd).unwrap();
        guard.child.wait().unwrap();
        drop(guard);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !dir.join("done").exists() {
            assert!(Instant::now() < deadline, "the process left running was killed");
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn npm_shim_resolves_to_its_exe() {
        let dir = std::env::temp_dir().join(format!("echo-claude-path-{}", std::process::id()));
        let bin = dir.join("node_modules").join("@anthropic-ai").join("claude-code").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        assert_eq!(executable_in(&dir, "claude"), None);
        std::fs::write(dir.join("claude.cmd"), "").unwrap();
        assert_eq!(executable_in(&dir, "claude"), None, "a shim without its exe is not run through a shell");
        std::fs::write(bin.join("claude.exe"), "").unwrap();
        assert_eq!(executable_in(&dir, "claude"), Some(bin.join("claude.exe")));
        std::fs::write(dir.join("claude.exe"), "").unwrap();
        assert_eq!(executable_in(&dir, "claude"), Some(dir.join("claude.exe")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_executable_reports_cli_missing() {
        let missing = std::env::temp_dir().join(format!("nonexistent-claude-{}.exe", std::process::id()));
        let provider = ClaudeCodeProvider::with_program(missing);
        assert_eq!(provider.probe_state(&CancelToken::new()), ClaudeCliState::CliMissing);
    }

    #[cfg(windows)]
    #[test]
    fn probe_auth_status_parses_logged_in_and_logged_out() {
        let ps = |script: &str| {
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
            cmd
        };
        assert_eq!(
            probe_auth_cmd(
                ps(r#"[Console]::Out.WriteLine('{"loggedIn":true}')"#),
                Duration::from_secs(10),
                &CancelToken::new(),
            ),
            ClaudeCliState::Ready
        );
        assert!(matches!(
            probe_auth_cmd(
                ps(r#"[Console]::Out.WriteLine('{"loggedIn":false}'); exit 1"#),
                Duration::from_secs(10),
                &CancelToken::new(),
            ),
            ClaudeCliState::NotSignedIn(_)
        ));
    }
}
