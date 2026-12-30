//! The user's own `commands.yaml`: same place and schema as in the old Echo. The file is only
//! read. Its commands go over the built-in ones by name; a command with an unsafe template is
//! left out (the built-in one of that name too), and a broken file changes nothing.

use super::config::{CommandDef, CommandsConfig, Params};
use super::CommandError;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const FILE: &str = "commands.yaml";

/// `<ECHO_HOME>\config\commands.yaml` when that is set, else where the old Echo kept it:
/// `%APPDATA%\EchoAide\config` (`EchoAssistant` if only the folder of the old name exists).
pub fn file_path(echo_home: Option<&OsStr>, app_data: Option<&OsStr>) -> Option<PathBuf> {
    let set = |v: Option<&OsStr>| v.filter(|s| !s.is_empty()).map(Path::new).map(Path::to_path_buf);
    let dir = set(echo_home).or_else(|| {
        let base = set(app_data)?;
        let (new, old) = (base.join("EchoAide"), base.join("EchoAssistant"));
        Some(if !new.is_dir() && old.is_dir() { old } else { new })
    })?;
    Some(dir.join("config").join(FILE))
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    commands: Option<BTreeMap<String, Option<Entry>>>,
}

#[derive(Default, Deserialize)]
struct Entry {
    description: Option<String>,
    descriptions: Option<BTreeMap<String, String>>,
    params: Option<Params>,
    cmd: Option<String>,
    require_confirm: Option<bool>,
}

#[derive(Debug)]
pub struct Loaded {
    pub config: CommandsConfig,
    /// Why each left-out command was left out.
    pub refused: Vec<String>,
}

pub fn parse(yaml: &str) -> Result<Loaded, CommandError> {
    let mut config = CommandsConfig::builtin();
    let mut refused = Vec::new();
    if yaml.trim().is_empty() {
        return Ok(Loaded { config, refused });
    }
    let file: File = serde_saphyr::from_str(yaml).map_err(|e| CommandError::Parse(e.to_string()))?;
    for (name, entry) in file.commands.unwrap_or_default() {
        let e = entry.unwrap_or_default();
        let def = CommandDef {
            description: e.description.unwrap_or_default(),
            descriptions: e.descriptions.unwrap_or_default(),
            params: e.params.unwrap_or_default(),
            cmd: e.cmd.unwrap_or_default(),
            require_confirm: e.require_confirm.unwrap_or_default(),
        };
        let one = CommandsConfig { commands: BTreeMap::from([(name.clone(), def)]) };
        match one.check() {
            Ok(()) => config.commands.extend(one.commands),
            Err(why) => {
                config.commands.remove(&name);
                refused.push(why.to_string());
            }
        }
    }
    Ok(Loaded { config, refused })
}

#[derive(Debug, PartialEq)]
pub enum Reload {
    /// Same content, or no file: what was in force stays.
    Unchanged,
    Loaded {
        refused: Vec<String>,
    },
    /// The last good commands stay.
    Broken(String),
}

/// One watched file and the last good commands read from it.
pub struct Store {
    path: PathBuf,
    seen: Option<Vec<u8>>,
    config: CommandsConfig,
}

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self { path, seen: None, config: CommandsConfig::builtin() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn config(&self) -> &CommandsConfig {
        &self.config
    }

    pub fn reload(&mut self) -> Reload {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Reload::Unchanged,
            Err(e) => return Reload::Broken(e.to_string()),
        };
        if self.seen.as_ref() == Some(&bytes) {
            return Reload::Unchanged;
        }
        let parsed = std::str::from_utf8(&bytes)
            .map_err(|e| CommandError::Parse(e.to_string()))
            .and_then(|text| parse(text.trim_start_matches('\u{feff}')));
        self.seen = Some(bytes);
        match parsed {
            Ok(loaded) => {
                self.config = loaded.config;
                Reload::Loaded { refused: loaded.refused }
            }
            Err(e) => Reload::Broken(e.to_string()),
        }
    }
}

fn slot() -> &'static RwLock<&'static CommandsConfig> {
    static ACTIVE: OnceLock<RwLock<&'static CommandsConfig>> = OnceLock::new();
    ACTIVE.get_or_init(|| RwLock::new(Box::leak(Box::new(CommandsConfig::builtin()))))
}

/// The whitelist in force.
pub fn active() -> &'static CommandsConfig {
    *slot().read().unwrap_or_else(|e| e.into_inner())
}

/// Puts `config` in force. A changed one is leaked so that readers can keep a plain reference:
/// a few kilobytes per edit of the file.
pub fn publish(config: &CommandsConfig) {
    let mut active = slot().write().unwrap_or_else(|e| e.into_inner());
    if **active != *config {
        *active = Box::leak(Box::new(config.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::super::config::{Action, Args};
    use super::*;

    const OLD_STYLE: &str = r#"commands:
  weather:
    description: "Get weather"
    descriptions:
      en: "Get weather"
      uk: "Погода"
    params:
      city?: "string"
      date?: "string"
    cmd: "internal_widget"
    require_confirm: false

  flush_dns:
    description: "Flush the DNS cache"
    params: {}
    cmd: "ipconfig /flushdns"
    require_confirm: true

  netstat_port:
    params:
      port: "string"
    cmd: "netstat -ano | findstr :{port}"
"#;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("echo-commands-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn an_old_file_works_unchanged_over_the_built_in_commands() {
        let l = parse(OLD_STYLE).unwrap();
        assert!(l.refused.is_empty(), "{:?}", l.refused);
        let v = l.config.validate("flush_dns", &Args::new()).unwrap();
        assert!(v.requires_confirm);
        assert!(matches!(v.action, Action::Exec { ref plan } if plan.args == ["/flushdns"]));
        // Parameters keep their order, and built-ins the file does not name stay.
        assert_eq!(l.config.get("weather").unwrap().params.0[0].0, "city?");
        assert_eq!(l.config.get("weather").unwrap().descriptions["uk"], "Погода");
        assert!(l.config.get("timer").is_some());
        assert!(parse("").unwrap().config == CommandsConfig::builtin());
        assert!(parse("commands:\n").unwrap().config == CommandsConfig::builtin());
    }

    #[test]
    fn unsafe_commands_are_left_out_and_the_rest_load() {
        let l = parse(concat!(
            "commands:\n",
            "  docker: { params: { name: string }, cmd: \"cd {name} && docker compose up\" }\n",
            "  ping: { cmd: \"powershell -c {target}\", params: { target: string } }\n",
            "  no_cmd: {}\n",
            "  good: { cmd: hostname }\n",
        ))
        .unwrap();
        assert_eq!(l.refused.len(), 3, "{:?}", l.refused);
        assert!(l.config.get("docker").is_none() && l.config.get("no_cmd").is_none());
        assert!(l.config.get("ping").is_none(), "a refused redefinition does not fall back");
        assert!(l.config.get("good").is_some());
    }

    #[test]
    fn a_process_under_a_widget_name_still_asks() {
        let l = parse("commands:\n  terminal: { cmd: \"shutdown /s\", require_confirm: true }\n").unwrap();
        assert!(l.config.validate("terminal", &Args::new()).unwrap().requires_confirm);
    }

    #[test]
    fn a_broken_file_keeps_the_last_good_commands_and_is_never_written() {
        let dir = folder("broken");
        let mut store = Store::new(dir.join(FILE));
        assert_eq!(store.reload(), Reload::Unchanged);
        assert!(!dir.join(FILE).exists());
        std::fs::write(dir.join(FILE), "commands:\n  mine: { cmd: hostname }\n").unwrap();
        assert_eq!(store.reload(), Reload::Loaded { refused: Vec::new() });
        assert_eq!(store.reload(), Reload::Unchanged);
        let broken = "commands:\n  mine: [unclosed\n";
        std::fs::write(dir.join(FILE), broken).unwrap();
        assert!(matches!(store.reload(), Reload::Broken(why) if why.contains("cannot read commands")));
        assert!(store.config().get("mine").is_some());
        assert_eq!(std::fs::read_to_string(dir.join(FILE)).unwrap(), broken);
        std::fs::remove_file(dir.join(FILE)).unwrap();
        assert_eq!(store.reload(), Reload::Unchanged);
        assert!(store.config().get("mine").is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_file_is_where_the_old_echo_kept_it() {
        let base = folder("where");
        let at = |home: Option<&Path>| file_path(home.map(Path::as_os_str), Some(base.as_os_str())).unwrap();
        assert_eq!(at(None), base.join("EchoAide").join("config").join(FILE));
        std::fs::create_dir_all(base.join("EchoAssistant")).unwrap();
        assert_eq!(at(None), base.join("EchoAssistant").join("config").join(FILE));
        std::fs::create_dir_all(base.join("EchoAide")).unwrap();
        assert_eq!(at(None), base.join("EchoAide").join("config").join(FILE));
        assert_eq!(at(Some(&base)), base.join("config").join(FILE));
        let _ = std::fs::remove_dir_all(base);
    }
}
