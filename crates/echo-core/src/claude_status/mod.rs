//! Claude's limits as Claude Code itself tells them to its status line command
//! (<https://code.claude.com/docs/en/statusline>). Echo stands in that command, notes the two
//! limits and lets the user's earlier command go on. No sign-in is read and no server is asked.

mod json_edit;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The command line mode Claude Code starts.
pub const FLAG: &str = "--echo-claude-limits";
/// The limits last seen, in Echo's data folder.
pub const LIMITS_FILE: &str = "claude-limits.json";
/// The status line that was there before, in Echo's data folder.
pub const LINK_FILE: &str = "claude-status-line.json";
/// The copy of Claude Code's settings made before the change, beside them.
pub const BACKUP_FILE: &str = "settings.json.echo-backup";
const SETTINGS_FILE: &str = "settings.json";
const LINE: &str = "statusLine";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// Percent used, 0..=100.
    pub used: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub five_hour: Option<Limit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seven_day: Option<Limit>,
    /// When Claude Code told them, Unix seconds.
    pub at: i64,
}

fn limit(window: &Value) -> Option<Limit> {
    let used = window["used_percentage"].as_f64()?.clamp(0.0, 100.0);
    let reset = &window["resets_at"];
    let resets_at = reset.as_i64().or_else(|| reset.as_f64().map(|f| f as i64)).filter(|t| *t > 0);
    Some(Limit { used, resets_at })
}

impl Limits {
    /// Takes the limits out of the JSON Claude Code gives a status line and nothing else of it.
    /// False when it has none: what was known stays. A window that is missing stays too, because
    /// Claude Code drops one whose reset time has passed.
    pub fn take(&mut self, session: &[u8], now: i64) -> bool {
        let Ok(session) = serde_json::from_slice::<Value>(session) else { return false };
        let told = &session["rate_limits"];
        let (five, week) = (limit(&told["five_hour"]), limit(&told["seven_day"]));
        if five.is_none() && week.is_none() {
            return false;
        }
        *self = Self { five_hour: five.or(self.five_hour), seven_day: week.or(self.seven_day), at: now };
        true
    }

    pub fn load(data: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(data.join(LIMITS_FILE)).ok()?).ok()
    }
}

/// Keeps the limits of one status line call in `data`.
pub fn note(data: &Path, session: &[u8], now: i64) -> io::Result<()> {
    let mut limits = Limits::load(data).unwrap_or_default();
    if limits.take(session, now) {
        write_whole(&data.join(LIMITS_FILE), &serde_json::to_vec(&limits)?)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Link {
    /// The command Echo put in.
    command: String,
    /// The whole `statusLine` as Echo wrote it, and what stood there before; both as text.
    written: String,
    #[serde(default)]
    earlier: Option<String>,
}

impl Link {
    fn load(data: &Path) -> Option<Self> {
        serde_json::from_slice(&fs::read(data.join(LINK_FILE)).ok()?).ok()
    }

    fn save(&self, data: &Path) -> io::Result<()> {
        write_whole(&data.join(LINK_FILE), &serde_json::to_vec_pretty(self)?)
    }
}

fn command_of(line: &str) -> Option<String> {
    serde_json::from_str::<Value>(line).ok()?["command"].as_str().map(str::to_string)
}

/// The text before and after [`FLAG`], where it stands as a whole argument: another program may
/// have an option that only starts or ends like it.
fn around_flag(command: &str) -> Option<(&str, &str)> {
    let edge = |c: Option<char>| c.is_none_or(|c| c.is_whitespace() || c == '"' || c == '\'');
    command.match_indices(FLAG).find_map(|(at, _)| {
        let (before, after) = (&command[..at], &command[at + FLAG.len()..]);
        (edge(before.chars().next_back()) && edge(after.chars().next())).then_some((before, after))
    })
}

/// The user's own status line command, to be run after Echo has read the limits.
pub fn earlier_command(data: &Path) -> Option<String> {
    let command = command_of(&Link::load(data)?.earlier?)?;
    // Never Echo again, however it got there.
    (!command.trim().is_empty() && around_flag(&command).is_none()).then_some(command)
}

/// Whether `command` is one that Echo wrote, and not a line of the user's with Echo in it.
fn is_ours(command: &str) -> bool {
    let Some((exe, rest)) = around_flag(command) else { return false };
    let exe = exe.trim().trim_start_matches("& ").trim_matches(['"', '\'']).to_lowercase();
    let joined = |s: &str| s.contains(['|', ';', '&', '<', '>', '\n']);
    exe.ends_with("echo-aide.exe") && !joined(&exe) && !joined(rest)
}

/// Written beside the file and moved over it: a reader sees the old text or the new one.
fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let done = fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, path));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

#[derive(Debug)]
pub enum Refusal {
    /// Claude Code has no settings folder here.
    NoClaudeCode,
    /// Its settings cannot be understood, so they are left alone.
    BadSettings,
    Io(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// `settings.json` of Claude Code.
struct Settings {
    /// Where the text really is: people link this file to their dotfiles.
    path: PathBuf,
    /// Empty when there is no file.
    before: Vec<u8>,
    bom: bool,
    text: String,
}

impl Settings {
    fn load(config: &Path) -> Result<Self, Refusal> {
        if !config.is_dir() {
            return Err(Refusal::NoClaudeCode);
        }
        let path = config.join(SETTINGS_FILE);
        let before = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        let path = fs::canonicalize(&path).unwrap_or(path);
        let text = std::str::from_utf8(&before).map_err(|_| Refusal::BadSettings)?;
        let (bom, text) = text.strip_prefix('\u{feff}').map_or((false, text), |rest| (true, rest));
        let text = if text.trim().is_empty() { "{}\n" } else { text }.to_string();
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(_)) => Ok(Self { path, before, bom, text }),
            _ => Err(Refusal::BadSettings),
        }
    }

    fn line(&self) -> Option<&str> {
        json_edit::get(&self.text, LINE)
    }

    fn save(&self, text: &str) -> io::Result<()> {
        write_whole(&self.path, format!("{}{text}", if self.bom { "\u{feff}" } else { "" }).as_bytes())
    }
}

/// `line` with `command` in it; its other fields (`padding`, ...) stay.
fn with_command(line: Option<&str>, command: &str) -> String {
    let command = Value::from(command).to_string();
    match line.filter(|l| l.starts_with('{')) {
        Some(line) => json_edit::set(&json_edit::set(line, "type", "\"command\""), "command", &command),
        None => format!(r#"{{ "type": "command", "command": {command} }}"#),
    }
}

/// Whether Claude Code in `config` calls Echo.
pub fn is_connected(config: &Path) -> bool {
    let line = Settings::load(config).ok().and_then(|s| s.line().and_then(command_of));
    line.is_some_and(|c| around_flag(&c).is_some())
}

/// Puts `command` into Claude Code's status line and remembers in `data` what was there.
pub fn connect(config: &Path, data: &Path, command: &str) -> Result<(), Refusal> {
    let settings = Settings::load(config)?;
    let line = settings.line();
    if let Some(present) = line.and_then(command_of).filter(|c| around_flag(c).is_some()) {
        // Connected already; the earlier line is in the file of the first time.
        return if present != command && is_ours(&present) { renew(&settings, data, command) } else { Ok(()) };
    }
    let written = with_command(line, command);
    let link = Link { command: command.into(), written: written.clone(), earlier: line.map(str::to_string) };
    fs::create_dir_all(data)?;
    link.save(data)?;
    let changed = (|| {
        if !settings.before.is_empty() {
            fs::write(config.join(BACKUP_FILE), &settings.before)?;
        }
        settings.save(&json_edit::set(&settings.text, LINE, &written))
    })();
    if changed.is_err() {
        let _ = fs::remove_file(data.join(LINK_FILE));
    }
    Ok(changed?)
}

fn renew(settings: &Settings, data: &Path, command: &str) -> Result<(), Refusal> {
    let written = with_command(settings.line(), command);
    let known = Link::load(data).unwrap_or_default();
    Link { command: command.into(), written: written.clone(), ..known }.save(data)?;
    Ok(settings.save(&json_edit::set(&settings.text, LINE, &written))?)
}

/// Echo has moved: the command follows. Does nothing for who has not connected.
pub fn follow(config: &Path, data: &Path, command: &str) -> Result<bool, Refusal> {
    let Some(link) = Link::load(data).filter(|l| l.command != command) else { return Ok(false) };
    let settings = Settings::load(config)?;
    let ours = settings.line().and_then(command_of).is_some_and(|c| c == link.command);
    if ours {
        renew(&settings, data, command)?;
    }
    Ok(ours)
}

/// Puts the earlier status line back, or takes Echo's away. A line the user has changed since is
/// left alone. The limits are forgotten.
pub fn disconnect(config: &Path, data: &Path) -> Result<(), Refusal> {
    let link = Link::load(data);
    let settings = match Settings::load(config) {
        Err(Refusal::NoClaudeCode) => None,
        other => Some(other?),
    };
    if let Some((settings, line)) = settings.as_ref().and_then(|s| Some((s, s.line()?))) {
        let link = link.unwrap_or_default();
        let ours = command_of(line).is_some_and(|c| c == link.command || is_ours(&c));
        if ours {
            let text = match &link.earlier {
                Some(earlier) if line == link.written => json_edit::set(&settings.text, LINE, earlier),
                // The user has set another padding or the like: only the command goes back.
                Some(earlier) => match command_of(earlier) {
                    Some(command) => json_edit::set(&settings.text, LINE, &with_command(Some(line), &command)),
                    None => json_edit::set(&settings.text, LINE, earlier),
                },
                None => json_edit::remove(&settings.text, LINE),
            };
            settings.save(&text)?;
            let backup = config.join(BACKUP_FILE);
            // Nothing has changed since: the copy has done its work.
            if fs::read(&backup).is_ok_and(|b| fs::read(&settings.path).is_ok_and(|now| now == b)) {
                let _ = fs::remove_file(backup);
            }
        }
    }
    for file in [LINK_FILE, LIMITS_FILE] {
        match fs::remove_file(data.join(file)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

/// The command for Claude Code to run. It goes through Git Bash, or through PowerShell where there
/// is no Git Bash, so the same text has to suit both: forward slashes and, where it can be had, a
/// path that needs no quotes. `~` hides a user name with spaces or letters of another alphabet.
/// `data` is given when it is not the usual folder.
pub fn command_line(exe: &Path, home: Option<&Path>, data: Option<&Path>, bash: bool) -> String {
    let slashes = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "/:._-~".contains(c));
    let full = slashes(exe);
    let short = home.and_then(|h| exe.strip_prefix(h).ok()).map(|rest| format!("~/{}", slashes(rest)));
    let quoted = |s: &str| format!("'{}'", s.replace('\'', if bash { r"'\''" } else { "''" }));
    let program = match short {
        _ if plain(&full) => full,
        Some(short) if plain(&short) => short,
        // Only here the two shells differ.
        _ if bash => quoted(&full),
        _ => format!("& {}", quoted(&full)),
    };
    match data {
        Some(data) => format!("{program} {FLAG} {}", quoted(&slashes(data))),
        None => format!("{program} {FLAG}"),
    }
}

#[cfg(test)]
mod tests;
