//! Command line and the text form of commands sent between copies. Pure, no Windows.

/// What the user (or another copy) asks Echo to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// No arguments: start, or bring the running copy forward.
    Activate,
    Render {
        view: String,
        out: String,
        options: Vec<String>,
    },
    Version,
    Help,
    Quit,
    /// Open a surface: `chat`, `settings`, ...
    Show(String),
    ToggleInput,
    /// Run next to the normal taskbar; takes no keys, leaves the taskbar alone.
    Try,
    /// Install for the current user.
    Install,
    /// Remove the program; `purge` also removes the data folder.
    Uninstall {
        purge: bool,
    },
    /// Internal: run by the old exe after an update; `target` is the new one.
    Handover {
        pid: u32,
        target: String,
    },
    /// Put the taskbar back after a crash.
    Restore,
    /// Internal: start the guard for process `pid` detached, then exit at once.
    SpawnGuard(u32),
    /// Internal: the guard itself, watching process `pid`; `dir` is the data folder.
    Guard {
        pid: u32,
        dir: String,
    },
    /// Internal: Claude Code's status line; `dir` is the data folder when it is not the usual one.
    ClaudeStatus {
        dir: Option<String>,
    },
}

/// Instance key suffix of `--try` copies, which live beside the normal one.
pub const TRY_SUFFIX: &str = "-try";

/// What a freshly started process does, given which copies of the same data folder already run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Become the first copy of its own kind.
    Start,
    /// Hand the command over and leave.
    Forward { normal: bool, trial: bool },
    /// Nothing to do (`--quit` with nothing running).
    Exit,
}

/// Commands aimed at a running Echo (`--show`, `--toggle-input`, `--quit`) reach the normal copy,
/// else the `--try` one, so they never start a full Echo (and reserve a strip) beside a trial.
/// `--quit` goes to both. Plain `echo-aide` and `--try` only care about a copy of their own kind.
pub fn route(cmd: &Command, normal: bool, trial: bool) -> Route {
    let to = |normal, trial| Route::Forward { normal, trial };
    match cmd {
        Command::Try if trial => to(false, true),
        Command::Activate if normal => to(true, false),
        Command::Quit if normal || trial => to(normal, trial),
        Command::Quit => Route::Exit,
        Command::Show(_) | Command::ToggleInput if normal => to(true, false),
        Command::Show(_) | Command::ToggleInput if trial => to(false, true),
        _ => Route::Start,
    }
}

pub const USAGE: &str =
    "Usage: echo [--version | --help | --quit | --show <what> | --toggle-input | --try | --restore | --install | --uninstall [--purge-data] | --render <view> out.png [light | midnight] [uk] [scale=1.5]]\n";

impl Command {
    /// Text sent to a running copy; `None` for commands that never travel.
    pub fn to_wire(&self) -> Option<String> {
        match self {
            Command::Activate => Some("activate".into()),
            Command::Quit => Some("quit".into()),
            Command::ToggleInput => Some("toggle-input".into()),
            Command::Show(what) => Some(format!("show {what}")),
            Command::Render { .. }
            | Command::Version
            | Command::Help
            | Command::Try
            | Command::Restore
            | Command::Install
            | Command::Uninstall { .. }
            | Command::Handover { .. }
            | Command::SpawnGuard(_)
            | Command::Guard { .. }
            | Command::ClaudeStatus { .. } => None,
        }
    }

    pub fn from_wire(text: &str) -> Option<Command> {
        let (head, rest) = match text.split_once(' ') {
            Some((h, r)) => (h, Some(r)),
            None => (text, None),
        };
        match (head, rest) {
            ("activate", None) => Some(Command::Activate),
            ("quit", None) => Some(Command::Quit),
            ("toggle-input", None) => Some(Command::ToggleInput),
            ("show", Some(what)) if valid_target(what) => Some(Command::Show(what.to_string())),
            _ => None,
        }
    }
}

fn valid_target(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn pid_arg(v: Option<&str>, flag: &str) -> Result<u32, String> {
    v.and_then(|s| s.parse::<u32>().ok()).filter(|p| *p != 0).ok_or_else(|| format!("{flag} needs a process id"))
}

/// Parses the arguments after the program name. One command at most.
pub fn parse<S: AsRef<str>>(args: &[S]) -> Result<Command, String> {
    let mut it = args.iter().map(|a| a.as_ref());
    let Some(first) = it.next() else {
        return Ok(Command::Activate);
    };
    if first == "--render" {
        let view = it.next().ok_or("--render needs a view")?.to_owned();
        let out = it.next().ok_or("--render needs an output path")?.to_owned();
        return Ok(Command::Render { view, out, options: it.map(str::to_owned).collect() });
    }
    let cmd = match first {
        "--version" | "-V" => Command::Version,
        "--help" | "-h" | "-?" => Command::Help,
        "--quit" => Command::Quit,
        "--toggle-input" => Command::ToggleInput,
        "--try" => Command::Try,
        // The second name is the old Echo's: Windows may still have it in RunOnce for this very path.
        "--restore" | "--restore-taskbar" => Command::Restore,
        "--install" => Command::Install,
        "--uninstall" => match it.next() {
            None => Command::Uninstall { purge: false },
            Some("--purge-data") => Command::Uninstall { purge: true },
            Some(extra) => return Err(format!("unexpected argument '{extra}'")),
        },
        "--handover" => {
            let pid = pid_arg(it.next(), "--handover")?;
            let target = it.next().ok_or_else(|| "--handover needs the program path".to_string())?;
            Command::Handover { pid, target: target.to_string() }
        }
        "--show" => {
            let what = it.next().ok_or_else(|| "--show needs an argument (for example: --show chat)".to_string())?;
            if !valid_target(what) {
                return Err(format!("--show: unknown target '{what}'"));
            }
            Command::Show(what.to_string())
        }
        "--spawn-guard" => Command::SpawnGuard(pid_arg(it.next(), "--spawn-guard")?),
        "--guard" => {
            let pid = pid_arg(it.next(), "--guard")?;
            let dir = it.next().ok_or_else(|| "--guard needs a data folder".to_string())?;
            Command::Guard { pid, dir: dir.to_string() }
        }
        echo_core::claude_status::FLAG => Command::ClaudeStatus { dir: it.next().map(str::to_string) },
        other => return Err(format!("unknown argument '{other}'")),
    };
    if let Some(extra) = it.next() {
        return Err(format!("unexpected argument '{extra}'"));
    }
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(args)
    }

    #[test]
    fn commands_reach_a_trial_copy_and_never_start_a_full_one() {
        let trial = Route::Forward { normal: false, trial: true };
        let normal = Route::Forward { normal: true, trial: false };
        for c in [Command::Show("chat".into()), Command::Show("settings".into()), Command::ToggleInput, Command::Quit] {
            assert_eq!(route(&c, false, true), trial, "{c:?}");
            assert_eq!(route(&c, true, false), normal, "{c:?}");
        }
        assert_eq!(route(&Command::Show("chat".into()), true, true), normal);
        assert_eq!(route(&Command::Quit, true, true), Route::Forward { normal: true, trial: true });
        assert_eq!(route(&Command::Quit, false, false), Route::Exit);
        assert_eq!(route(&Command::Show("chat".into()), false, false), Route::Start);
    }

    #[test]
    fn plain_and_try_starts_only_meet_their_own_kind() {
        assert_eq!(route(&Command::Activate, false, true), Route::Start);
        assert_eq!(route(&Command::Activate, true, true), Route::Forward { normal: true, trial: false });
        assert_eq!(route(&Command::Try, true, false), Route::Start);
        assert_eq!(route(&Command::Try, false, true), Route::Forward { normal: false, trial: true });
    }

    #[test]
    fn parses_every_command() {
        assert_eq!(p(&[]), Ok(Command::Activate));
        assert_eq!(p(&["--version"]), Ok(Command::Version));
        assert_eq!(p(&["--quit"]), Ok(Command::Quit));
        assert_eq!(p(&["--toggle-input"]), Ok(Command::ToggleInput));
        assert_eq!(p(&["--try"]), Ok(Command::Try));
        assert_eq!(p(&["--restore"]), Ok(Command::Restore));
        assert_eq!(p(&["--restore-taskbar"]), Ok(Command::Restore));
        assert_eq!(p(&["--show", "chat"]), Ok(Command::Show("chat".into())));
        assert_eq!(p(&["--help"]), Ok(Command::Help));
    }

    #[test]
    fn install_arguments() {
        assert_eq!(p(&["--install"]), Ok(Command::Install));
        assert_eq!(p(&["--uninstall"]), Ok(Command::Uninstall { purge: false }));
        assert_eq!(p(&["--uninstall", "--purge-data"]), Ok(Command::Uninstall { purge: true }));
        assert!(p(&["--uninstall", "--all"]).is_err());
        assert!(p(&["--install", "x"]).is_err());
        let handover = Command::Handover { pid: 7, target: "C:\\a b\\e.exe".into() };
        assert_eq!(p(&["--handover", "7", "C:\\a b\\e.exe"]), Ok(handover.clone()));
        assert!(p(&["--handover", "7"]).is_err());
        assert_eq!(handover.to_wire(), None);
    }

    #[test]
    fn guard_arguments() {
        assert_eq!(p(&["--spawn-guard", "42"]), Ok(Command::SpawnGuard(42)));
        assert_eq!(p(&["--guard", "42", "D:\\a b"]), Ok(Command::Guard { pid: 42, dir: "D:\\a b".into() }));
        assert!(p(&["--guard", "42"]).is_err());
        assert!(p(&["--guard", "x", "D:\\e"]).is_err());
        assert!(p(&["--spawn-guard"]).is_err());
        assert!(p(&["--spawn-guard", "0"]).is_err());
        assert!(p(&["--spawn-guard", "4", "5"]).is_err());
        assert_eq!(Command::SpawnGuard(1).to_wire(), None);
    }

    #[test]
    fn status_line_arguments() {
        assert_eq!(p(&["--echo-claude-limits"]), Ok(Command::ClaudeStatus { dir: None }));
        assert_eq!(p(&["--echo-claude-limits", "D:/a b"]), Ok(Command::ClaudeStatus { dir: Some("D:/a b".into()) }));
        assert!(p(&["--echo-claude-limits", "a", "b"]).is_err());
        assert_eq!(Command::ClaudeStatus { dir: None }.to_wire(), None);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(p(&["--bogus"]).unwrap_err().contains("--bogus"));
        assert!(p(&["--show"]).unwrap_err().contains("--show"));
        assert!(p(&["--show", "Bad Target"]).is_err());
        assert!(p(&["--show", ""]).is_err());
        assert!(p(&["--quit", "--try"]).unwrap_err().contains("--try"));
        assert!(p(&["chat"]).is_err());
    }

    #[test]
    fn wire_round_trip() {
        for c in [Command::Activate, Command::Quit, Command::ToggleInput, Command::Show("chat".into())] {
            assert_eq!(Command::from_wire(&c.to_wire().unwrap()), Some(c));
        }
        assert_eq!(Command::Try.to_wire(), None);
        assert_eq!(Command::from_wire("show"), None);
        assert_eq!(Command::from_wire("show a b"), None);
        assert_eq!(Command::from_wire("quit now"), None);
        assert_eq!(Command::from_wire("format c:"), None);
    }
}
