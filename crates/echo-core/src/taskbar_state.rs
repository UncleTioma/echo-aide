//! Taskbar safety logic without Windows: the journal text, restart and retry decisions,
//! and the "is the old Echo hiding the taskbar" verdict. The Win32 side lives in `echo-platform`.

use std::time::Duration;

/// File in the data dir; while it exists the taskbar may be left hidden and there is something to restore.
pub const JOURNAL_FILE: &str = "taskbar.txt";
/// Written by a clean exit of the main process; the guard does not restart after it.
pub const CLEAN_EXIT_FILE: &str = "clean-exit.txt";
/// The guard keeps trying to restore for this long when Explorer is down.
pub const RESTORE_DEADLINE: Duration = Duration::from_secs(600);
/// A crash of a copy that ran shorter than this is not answered with a restart (no crash loops).
pub const MIN_RUN_FOR_RESTART: Duration = Duration::from_secs(60);

const MAGIC: &str = "echo-taskbar 1";

/// What the taskbar looked like before Echo touched it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// `ABM_GETSTATE` result (bit 0 = auto-hide, bit 1 = always on top).
    pub abm_state: u32,
    /// `IsWindowVisible(Shell_TrayWnd)`.
    pub main_visible: bool,
    /// One entry per `Shell_SecondaryTrayWnd`, in enumeration order.
    pub secondary_visible: Vec<bool>,
}

pub const ABS_AUTOHIDE: u32 = 1;

impl Snapshot {
    pub fn to_text(&self) -> String {
        let mut s = format!("{MAGIC}\nstate {}\nmain {}\n", self.abm_state, u8::from(self.main_visible));
        for v in &self.secondary_visible {
            s.push_str(&format!("secondary {}\n", u8::from(*v)));
        }
        s
    }

    /// Strict: a journal we cannot read exactly is not trusted (`None`), the caller falls back to defaults.
    pub fn parse(text: &str) -> Option<Snapshot> {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        if lines.next()? != MAGIC {
            return None;
        }
        let (mut state, mut main) = (None, None);
        let mut secondary = Vec::new();
        for line in lines {
            let (key, val) = line.split_once(' ')?;
            match key {
                "state" => state = Some(val.parse::<u32>().ok()?),
                "main" => main = Some(flag(val)?),
                "secondary" if secondary.len() < 32 => secondary.push(flag(val)?),
                _ => return None,
            }
        }
        Some(Snapshot { abm_state: state?, main_visible: main?, secondary_visible: secondary })
    }

    /// Visibility for each of `count` secondary taskbars now present: the journalled value by position,
    /// extra windows (a monitor was plugged in meanwhile) follow the main taskbar.
    pub fn secondary_plan(&self, count: usize) -> Vec<bool> {
        (0..count).map(|i| self.secondary_visible.get(i).copied().unwrap_or(self.main_visible)).collect()
    }

    /// State to set while hiding: the original one plus auto-hide.
    pub fn hidden_state(&self) -> u32 {
        self.abm_state | ABS_AUTOHIDE
    }
}

fn flag(v: &str) -> Option<bool> {
    match v {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// Should the guard start Echo again after the main process ended?
pub fn should_restart(ran_for: Duration, exit_code: u32, clean_exit_marker: bool) -> bool {
    exit_code != 0 && !clean_exit_marker && ran_for >= MIN_RUN_FOR_RESTART
}

/// Pause before the next restore attempt, or `None` when the deadline has passed.
/// Quick at first (Explorer is usually just busy), then gentle.
pub fn restore_retry_delay(elapsed: Duration) -> Option<Duration> {
    if elapsed >= RESTORE_DEADLINE {
        return None;
    }
    let s = elapsed.as_secs();
    Some(match s {
        0..=4 => Duration::from_millis(200),
        5..=59 => Duration::from_secs(1),
        _ => Duration::from_secs(5),
    })
}

/// Facts about the old Go Echo (installed as `echo.exe`, state in `%LOCALAPPDATA%\EchoAssistant\shell`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OldEchoFacts {
    /// Its "bar is active" mutex exists: it is hiding the taskbar right now.
    pub bar_active: bool,
    /// Its journal `taskbar_state.json` exists: the taskbar may be hidden or half restored by it.
    pub journal_exists: bool,
    /// A process `echo.exe` from the old install folder is running.
    pub process_running: bool,
}

/// Why the new Echo must not hide the taskbar, or `None` if it may.
pub fn old_echo_blocks_hiding(f: OldEchoFacts) -> Option<&'static str> {
    if f.bar_active {
        Some("the old Echo bar is running and hides the taskbar")
    } else if f.journal_exists && f.process_running {
        Some("the old Echo is running with a taskbar journal")
    } else if f.journal_exists {
        // Capturing now would record the hidden taskbar as the "original" one.
        Some("the old Echo left a taskbar journal (taskbar may still be hidden by it)")
    } else {
        None
    }
}

/// Whether a starting copy hides the taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideDecision {
    Hide,
    /// Not asked to, or a `--try` copy: the taskbar is left alone.
    Leave,
    /// Asked to, but the old Echo is in the way.
    Refuse(&'static str),
}

/// `ignore_old` is for dry runs only.
pub fn hide_decision(try_mode: bool, requested: bool, ignore_old: bool, old: OldEchoFacts) -> HideDecision {
    if try_mode || !requested {
        return HideDecision::Leave;
    }
    match old_echo_blocks_hiding(old).filter(|_| !ignore_old) {
        Some(why) => HideDecision::Refuse(why),
        None => HideDecision::Hide,
    }
}

/// The old Echo's journal (`taskbar_state.json`). `None`: it cannot be trusted.
pub fn parse_old_journal(json: &str) -> Option<Snapshot> {
    #[derive(serde::Deserialize)]
    struct Old {
        version: u32,
        orig_state: u32,
        orig_visible: bool,
    }
    let old: Old = serde_json::from_str(json).ok()?;
    // It did not note the taskbars of other monitors: they follow the main one.
    (old.version == 1).then(|| Snapshot {
        abm_state: old.orig_state,
        main_visible: old.orig_visible,
        secondary_visible: vec![],
    })
}

/// Does `exe_path` look like the old Echo (`...\Programs\EchoAssistant\echo.exe`)?
pub fn is_old_echo_path(exe_path: &str) -> bool {
    let p = exe_path.replace('/', "\\").to_ascii_lowercase();
    p.ends_with("\\echoassistant\\echo.exe")
}

/// Does Echo replace the Windows taskbar? Old Echo: in both bar modes, never in "assistant".
/// `ECHO_HIDE_TASKBAR` overrides the setting: "1" hides, "0" leaves the taskbar alone.
pub fn hiding_requested(shell_mode: &str, env: Option<&str>) -> bool {
    match env {
        Some("1") => true,
        Some("0") => false,
        _ => matches!(shell_mode, "bar" | "assistant_bar"),
    }
}

/// Start, quick settings and search live on the taskbar: hiding it under them dismisses them.
pub fn is_shell_experience(exe_path: &str) -> bool {
    let name = exe_path.rsplit(['\\', '/']).next().unwrap_or("");
    ["startmenuexperiencehost.exe", "shellexperiencehost.exe", "searchhost.exe"]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}

/// What to do after Explorer may have shown its taskbar again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enforce {
    Nothing,
    /// Hide it at once.
    Rehide,
    /// Too many in a row (Explorer is fighting back): check again after [`REHIDE_BACKOFF_MS`].
    Later,
}

/// At most this many immediate re-hides per window, so two sides can never spin.
pub const REHIDE_BURST: u32 = 8;
pub const REHIDE_WINDOW_MS: u64 = 2000;
pub const REHIDE_BACKOFF_MS: u32 = 500;

#[derive(Clone, Copy, Debug, Default)]
pub struct Enforcer {
    since_ms: u64,
    count: u32,
}

impl Enforcer {
    /// `hiding`: we hold the taskbar hidden. `shown`: some Explorer taskbar is visible.
    /// `flyout`: Start or a shell flyout is in front (its closing is a foreground change, which asks again).
    pub fn check(&mut self, hiding: bool, shown: bool, flyout: bool, now_ms: u64) -> Enforce {
        if !hiding || !shown || flyout {
            return Enforce::Nothing;
        }
        if now_ms.saturating_sub(self.since_ms) >= REHIDE_WINDOW_MS {
            (self.since_ms, self.count) = (now_ms, 0);
        }
        if self.count >= REHIDE_BURST {
            return Enforce::Later;
        }
        self.count += 1;
        Enforce::Rehide
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        Snapshot { abm_state: 2, main_visible: true, secondary_visible: vec![true, false] }
    }

    #[test]
    fn journal_round_trip() {
        let s = snap();
        assert_eq!(Snapshot::parse(&s.to_text()), Some(s));
        let bare = Snapshot { abm_state: 0, main_visible: false, secondary_visible: vec![] };
        assert_eq!(Snapshot::parse(&bare.to_text()), Some(bare));
    }

    #[test]
    fn parse_tolerates_crlf_and_blank_lines() {
        let t = "echo-taskbar 1\r\nstate 3\r\n\r\nmain 1\r\n";
        let s = Snapshot::parse(t).unwrap();
        assert_eq!((s.abm_state, s.main_visible, s.secondary_visible.len()), (3, true, 0));
    }

    #[test]
    fn parse_rejects_damaged_journals() {
        for bad in [
            "",
            "garbage",
            "echo-taskbar 2\nstate 0\nmain 1\n",
            "echo-taskbar 1\nmain 1\n",                 // no state
            "echo-taskbar 1\nstate 0\n",                // no main
            "echo-taskbar 1\nstate x\nmain 1\n",        // bad number
            "echo-taskbar 1\nstate 0\nmain 2\n",        // bad flag
            "echo-taskbar 1\nstate 0\nmain 1\nfoo 1\n", // unknown key
            "echo-taskbar 1\nstate 0\nmain 1\nsecondary\n",
        ] {
            assert_eq!(Snapshot::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn secondary_plan_follows_journal_then_main() {
        let s = snap();
        assert_eq!(s.secondary_plan(0), Vec::<bool>::new());
        assert_eq!(s.secondary_plan(2), vec![true, false]);
        assert_eq!(s.secondary_plan(3), vec![true, false, true]);
        assert_eq!(s.secondary_plan(1), vec![true]);
    }

    #[test]
    fn hidden_state_adds_autohide_and_keeps_other_bits() {
        assert_eq!(snap().hidden_state(), 3);
        let s = Snapshot { abm_state: 1, ..snap() };
        assert_eq!(s.hidden_state(), 1);
    }

    #[test]
    fn restart_rules() {
        let long = Duration::from_secs(61);
        assert!(should_restart(long, 1, false));
        assert!(!should_restart(long, 0, false), "clean code");
        assert!(!should_restart(long, 1, true), "clean marker");
        assert!(!should_restart(Duration::from_secs(59), 1, false), "ran too short");
        assert!(should_restart(Duration::from_secs(60), 0xC000_0005, false));
    }

    #[test]
    fn retry_schedule_ends_after_ten_minutes() {
        assert_eq!(restore_retry_delay(Duration::ZERO), Some(Duration::from_millis(200)));
        assert_eq!(restore_retry_delay(Duration::from_secs(10)), Some(Duration::from_secs(1)));
        assert_eq!(restore_retry_delay(Duration::from_secs(120)), Some(Duration::from_secs(5)));
        assert_eq!(restore_retry_delay(Duration::from_secs(599)), Some(Duration::from_secs(5)));
        assert_eq!(restore_retry_delay(Duration::from_secs(600)), None);
        // total waiting is bounded: simulate
        let mut t = Duration::ZERO;
        let mut n = 0;
        while let Some(d) = restore_retry_delay(t) {
            t += d;
            n += 1;
            assert!(n < 1000);
        }
        assert!(t >= RESTORE_DEADLINE);
    }

    #[test]
    fn old_echo_verdicts() {
        let none = OldEchoFacts::default();
        assert_eq!(old_echo_blocks_hiding(none), None);
        assert!(old_echo_blocks_hiding(OldEchoFacts { bar_active: true, ..none }).is_some());
        assert!(old_echo_blocks_hiding(OldEchoFacts { journal_exists: true, process_running: true, ..none }).is_some());
        assert!(old_echo_blocks_hiding(OldEchoFacts { journal_exists: true, ..none }).is_some());
        // Just running (assistant mode, no journal) does not touch the taskbar.
        assert_eq!(old_echo_blocks_hiding(OldEchoFacts { process_running: true, ..none }), None);
    }

    #[test]
    fn hide_mode_is_refused_beside_the_old_echo() {
        let clear = OldEchoFacts::default();
        let bar = OldEchoFacts { bar_active: true, ..clear };
        let journal = OldEchoFacts { journal_exists: true, ..clear };
        assert_eq!(hide_decision(false, true, false, clear), HideDecision::Hide);
        assert!(matches!(hide_decision(false, true, false, bar), HideDecision::Refuse(_)));
        assert!(matches!(hide_decision(false, true, false, journal), HideDecision::Refuse(_)));
        assert_eq!(hide_decision(true, true, false, clear), HideDecision::Leave);
        assert_eq!(hide_decision(false, false, false, bar), HideDecision::Leave);
        assert_eq!(hide_decision(false, true, true, bar), HideDecision::Hide);
    }

    #[test]
    fn old_journal() {
        let s = parse_old_journal(r#"{"version":1,"orig_state":2,"orig_visible":true,"appbar_hwnd":66048}"#).unwrap();
        assert_eq!((s.abm_state, s.main_visible, s.secondary_plan(2)), (2, true, vec![true, true]));
        for bad in ["", "{}", r#"{"version":2,"orig_state":2,"orig_visible":true}"#] {
            assert_eq!(parse_old_journal(bad), None, "{bad}");
        }
    }

    #[test]
    fn old_echo_path() {
        assert!(is_old_echo_path("C:\\Users\\A\\AppData\\Local\\Programs\\EchoAssistant\\echo.exe"));
        assert!(is_old_echo_path("c:/x/echoassistant/ECHO.EXE"));
        assert!(!is_old_echo_path("C:\\Users\\A\\AppData\\Local\\Programs\\EchoAide\\echo-aide.exe"));
        assert!(!is_old_echo_path("C:\\tools\\echo.exe"));
    }

    #[test]
    fn hiding_follows_the_shell_mode_and_the_override() {
        assert!(hiding_requested("bar", None));
        assert!(hiding_requested("assistant_bar", None));
        assert!(!hiding_requested("assistant", None));
        assert!(!hiding_requested("", None));
        assert!(hiding_requested("assistant", Some("1")));
        assert!(!hiding_requested("bar", Some("0")));
        assert!(hiding_requested("bar", Some("")));
    }

    #[test]
    fn a_shown_taskbar_is_hidden_again_unless_a_flyout_is_open() {
        let mut e = Enforcer::default();
        assert_eq!(e.check(true, true, false, 10), Enforce::Rehide);
        assert_eq!(e.check(true, false, false, 11), Enforce::Nothing, "already hidden");
        assert_eq!(e.check(true, true, true, 12), Enforce::Nothing, "Start is open");
        assert_eq!(e.check(false, true, false, 13), Enforce::Nothing, "restored or never hidden");
    }

    #[test]
    fn a_fighting_explorer_is_slowed_down_not_given_up_on() {
        let mut e = Enforcer::default();
        for i in 0..u64::from(REHIDE_BURST) {
            assert_eq!(e.check(true, true, false, 5000 + i), Enforce::Rehide);
        }
        assert_eq!(e.check(true, true, false, 5100), Enforce::Later);
        assert_eq!(e.check(true, true, false, 5000 + REHIDE_WINDOW_MS), Enforce::Rehide);
    }

    #[test]
    fn shell_experience_hosts() {
        assert!(is_shell_experience("C:\\Windows\\SystemApps\\x\\StartMenuExperienceHost.exe"));
        assert!(is_shell_experience("searchhost.exe"));
        assert!(!is_shell_experience("C:\\Windows\\explorer.exe"));
        assert!(!is_shell_experience(""));
    }
}
