//! The status line mode Claude Code starts (`--echo-claude-limits`) and where to find Claude Code's
//! settings and its shell. What is kept and written is decided in [`echo_core::claude_status`].

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use echo_core::claude_status::{self as status, Refusal};
use echo_core::paths;

use crate::job::Job;
use crate::{install, quiet};

/// The session JSON is a few kilobytes.
const MAX_INPUT: u64 = 4 << 20;
const INPUT_WAIT: Duration = Duration::from_secs(3);
/// The user's own status line may ask git or start a script engine.
const CHILD_WAIT: Duration = Duration::from_secs(15);
/// Set for the earlier command: an Echo further down the chain only notes the limits.
const INSIDE: &str = "ECHO_CLAUDE_STATUS";
/// Hands the earlier command to bash.
const HANDOVER: &str = "ECHO_CLAUDE_STATUS_COMMAND";

fn var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}

/// Claude Code's settings folder. `None` in tests and `ECHO_TEST` runs: they never see the real one.
pub fn config_dir() -> Option<PathBuf> {
    if quiet::quiet() {
        return None;
    }
    var("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| Some(PathBuf::from(var("USERPROFILE")?).join(".claude")))
}

/// Git Bash, as Claude Code prefers it to PowerShell. `bash` of the PATH does not count: it may be WSL.
fn git_bash() -> Option<PathBuf> {
    let beside_git = |git: PathBuf| git.parent()?.parent().map(|root| root.join(r"bin\bash.exe"));
    let named = var("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    let path = var("PATH").unwrap_or_default();
    let of_path = std::env::split_paths(&path).map(|dir| dir.join("git.exe")).filter(|git| git.is_file());
    let usual = [("ProgramFiles", r"Git\bin\bash.exe"), ("LOCALAPPDATA", r"Programs\Git\bin\bash.exe")]
        .into_iter()
        .filter_map(|(base, rest)| Some(PathBuf::from(var(base)?).join(rest)));
    named.into_iter().chain(of_path.filter_map(beside_git)).chain(usual).find(|bash| bash.is_file())
}

/// Whether this Echo knows the mode; one from before it does not.
fn answers(exe: &Path) -> bool {
    let mut cmd = Command::new(exe);
    cmd.arg(status::FLAG).env(INSIDE, "1").stdout(Stdio::null()).stderr(Stdio::null());
    run_earlier(cmd, Vec::new(), INPUT_WAIT) == Some(0)
}

/// The command for Claude Code: the installed Echo, whose place is stable, or else this one.
pub fn command() -> Option<String> {
    let own = std::env::current_exe().ok()?;
    let installed = install::installed_exe_path_from_env().filter(|exe| *exe != own && exe.is_file() && answers(exe));
    let exe = installed.unwrap_or(own);
    let home = var("USERPROFILE").map(PathBuf::from);
    // Git Bash takes `~` from HOME when that is set.
    let home = home.filter(|h| var("HOME").is_none_or(|set| Path::new(&set) == h));
    let data = var("ECHO_HOME").and_then(|_| paths::data_dir_from_env());
    let bash = git_bash().is_some();
    Some(status::command_line(&exe, home.as_deref(), data.as_deref(), bash))
}

/// Uninstalling: Claude Code gets its earlier status line back.
pub fn disconnect(data: &Path) -> Result<(), Refusal> {
    config_dir().map_or(Ok(()), |config| status::disconnect(&config, data))
}

/// Echo has started: if it lives elsewhere than when the user connected, the command follows.
pub fn follow(data: &Path) {
    if !data.join(status::LINK_FILE).is_file() {
        return;
    }
    let Some((config, command)) = config_dir().zip(command()) else { return };
    match status::follow(&config, data, &command) {
        Ok(true) => crate::info!("claude limits: the status line follows this Echo"),
        Ok(false) => {}
        Err(e) => crate::warn!("claude limits: the status line was not updated: {e:?}"),
    }
}

/// `--echo-claude-limits`: notes the limits, then lets the user's earlier status line answer.
/// Whatever goes wrong stays silent: this runs inside somebody else's window.
pub fn run(data: &Path) -> i32 {
    let input = read_input();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let _ = std::fs::create_dir_all(data).and_then(|()| status::note(data, &input, now));
    if var(INSIDE).is_some() {
        return 0;
    }
    match status::earlier_command(data) {
        Some(command) => run_earlier(shell(git_bash().as_deref(), &command), input, CHILD_WAIT).unwrap_or(0),
        None => 0,
    }
}

fn read_input() -> Vec<u8> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut input = Vec::new();
        let _ = std::io::stdin().take(MAX_INPUT).read_to_end(&mut input);
        let _ = tx.send(input);
    });
    rx.recv_timeout(INPUT_WAIT).unwrap_or_default()
}

fn shell(bash: Option<&Path>, command: &str) -> Command {
    let mut cmd = match bash {
        Some(bash) => {
            let mut cmd = Command::new(bash);
            // Its own reading of quotes differs from Windows', so the command goes around them.
            cmd.args(["-c", &format!("c=${HANDOVER}; unset {HANDOVER}; eval \"$c\"")]).env(HANDOVER, command);
            cmd
        }
        None => {
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", command]);
            cmd
        }
    };
    cmd.env(INSIDE, "1");
    cmd
}

/// Runs `cmd` with `input`; it writes straight to our own output. Everything it starts ends with
/// us, also when Claude Code cancels the status line. `None`: it did not start or did not end.
fn run_earlier(mut cmd: Command, input: Vec<u8>, wait: Duration) -> Option<i32> {
    cmd.stdin(Stdio::piped());
    let job = Job::new().ok()?;
    let mut child = job.spawn_no_window(&mut cmd).ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        // Not every script reads it all.
        std::thread::spawn(move || _ = stdin.write_all(&input));
    }
    let started = Instant::now();
    while started.elapsed() < wait {
        match child.try_wait() {
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Ok(Some(status)) => {
                // What it left running on purpose may go on.
                job.release();
                return status.code();
            }
            Err(_) => break,
        }
    }
    job.terminate();
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_never_see_the_real_claude_code() {
        assert_eq!(config_dir(), None);
        assert!(disconnect(Path::new("nowhere")).is_ok());
    }

    /// The output goes through a file: `run_earlier` lets the child write to ours.
    fn answer(bash: Option<&Path>, command: &str, name: &str) -> (Option<i32>, String) {
        let out = std::env::temp_dir().join(format!("echo-status-{name}-{}", std::process::id()));
        let mut cmd = shell(bash, command);
        cmd.stdout(std::fs::File::create(&out).unwrap()).stderr(Stdio::null());
        let code = run_earlier(cmd, "{\"a\":\"ї\"}\n".into(), Duration::from_secs(60));
        let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).trim().to_string();
        let _ = std::fs::remove_file(out);
        (code, text)
    }

    #[test]
    fn the_earlier_command_gets_the_same_input_and_its_code_comes_back() {
        let ps = "$t = @($input) -join ''; if ($t -match '\"a\"') { [Console]::Write(\"it's \"\"ok\"\"\") }; exit 7";
        assert_eq!(answer(None, ps, "ps"), (Some(7), "it's \"ok\"".into()));
        let Some(bash) = git_bash() else { return };
        let sh = r#"read -r line; printf '%s|%s' "$line" 'їжак "a  b"' | cat; exit 5"#;
        assert_eq!(answer(Some(&bash), sh, "sh"), (Some(5), "{\"a\":\"ї\"}|їжак \"a  b\"".into()));
    }

    #[test]
    fn a_command_that_hangs_is_ended_with_its_children() {
        let mut cmd = shell(None, "cmd /c 'ping -n 60 127.0.0.1 > nul'");
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        let started = Instant::now();
        assert_eq!(run_earlier(cmd, Vec::new(), Duration::from_millis(1500)), None);
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
