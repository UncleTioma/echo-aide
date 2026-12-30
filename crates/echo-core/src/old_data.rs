//! First start of the new Echo: copy what the old (Go) Echo kept in `%APPDATA%\EchoAide`.
//! The old folder is only ever read.

use crate::clip::intro;
use crate::projects::aliases::{import_aliases_from_dir, ALIASES_FILE};
use crate::settings::import::{self, ImportContext};
use crate::settings::secrets::{migrate_imported_secrets, SecretStore};
use crate::settings_store::{self, SETTINGS_FILE};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Left behind when the settings were imported without a credential store (`--try`):
/// the next normal start moves the keys.
pub const SECRETS_PENDING_FILE: &str = "secrets.pending";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub settings: bool,
    pub chats: usize,
    pub aliases: usize,
    pub workflows: bool,
    pub secrets: usize,
    pub problems: Vec<String>,
}

/// The old data folder under `%APPDATA%`; `EchoAssistant` is its name before the rename.
pub fn old_dir(app_data: Option<&OsStr>) -> Option<PathBuf> {
    let base = Path::new(app_data.filter(|v| !v.is_empty())?);
    ["EchoAide", "EchoAssistant"].iter().map(|n| base.join(n)).find(|d| d.join(SETTINGS_FILE).is_file())
}

/// The old Echo's recordings folder under `%APPDATA%`, if it exists (or inside [`old_dir`]).
pub fn old_recordings_dir(app_data: Option<&OsStr>) -> Option<PathBuf> {
    let base = Path::new(app_data.filter(|v| !v.is_empty())?);
    ["EchoAide", "EchoAssistant"]
        .iter()
        .map(|n| base.join(n).join("recordings"))
        .find(|d| d.is_dir())
        .or_else(|| old_dir(app_data).map(|d| d.join("recordings")))
}

/// Imports once, when `new` has no settings yet. `store` is `None` in `--try`: keys stay put.
pub fn import_old<S: SecretStore>(old: &Path, new: &Path, context: ImportContext, store: Option<&mut S>) -> Report {
    let mut report = Report::default();
    if old == new {
        return report;
    }
    let pending = new.join(SECRETS_PENDING_FILE);
    let first = !new.join(SETTINGS_FILE).exists();
    if !first && (store.is_none() || !pending.exists()) {
        return report;
    }
    let Ok(json) = fs::read_to_string(old.join(SETTINGS_FILE)) else {
        return report;
    };
    let mut imported = import::with_context(&json, context);
    // Echo 0.50 had no clipboard history, so nobody turned it off there.
    let known = |v: serde_json::Value| v.get("clipboard_history_enabled").is_some();
    if !serde_json::from_str(&json).is_ok_and(known) {
        intro::begin(&mut imported.settings);
    }
    if let Err(e) = fs::create_dir_all(new) {
        report.problems.push(format!("data folder: {e}"));
        return report;
    }
    match store {
        Some(store) => match migrate_imported_secrets(&imported.secrets, store) {
            Ok(done) => {
                report.secrets = done.moved;
                let _ = fs::remove_file(&pending);
            }
            Err(e) => {
                report.problems.push(format!("keys: {e}"));
                let _ = fs::write(&pending, b"");
            }
        },
        None => {
            let _ = fs::write(&pending, b"");
        }
    }
    if !first {
        return report;
    }
    match copy_chats(&old.join("chats"), &new.join("chats")) {
        Ok(n) => report.chats = n,
        Err(e) => report.problems.push(format!("chats: {e}")),
    }
    let workflows = old.join(crate::paths::WORKFLOWS_FILE);
    if workflows.is_file() {
        match copy_new(&workflows, &new.join(crate::paths::WORKFLOWS_FILE)) {
            Ok(copied) => report.workflows = copied,
            Err(e) => report.problems.push(format!("workflows: {e}")),
        }
    }
    let target = new.join(ALIASES_FILE);
    match import_aliases_from_dir(old) {
        Ok(found) if !found.imported.is_empty() && !target.exists() => {
            let text = serde_json::to_string_pretty(&found.imported).unwrap_or_else(|_| "[]".into());
            match fs::write(&target, text) {
                Ok(()) => report.aliases = found.imported.len(),
                Err(e) => report.problems.push(format!("aliases: {e}")),
            }
        }
        Ok(_) => {}
        Err(e) => report.problems.push(format!("aliases: {e}")),
    }
    // Settings last: an interrupted import runs again.
    match settings_store::save(new, &imported.settings) {
        Ok(()) => report.settings = true,
        Err(e) => report.problems.push(format!("settings: {e}")),
    }
    report
}

/// Copies unless the target is there already.
fn copy_new(from: &Path, to: &Path) -> io::Result<bool> {
    if to.exists() {
        return Ok(false);
    }
    // Read and write, so a read-only flag of the source does not travel.
    fs::write(to, fs::read(from)?)?;
    Ok(true)
}

fn copy_chats(from: &Path, to: &Path) -> io::Result<usize> {
    let entries = match fs::read_dir(from) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    fs::create_dir_all(to)?;
    let mut copied = 0;
    for entry in entries {
        let path = entry?.path();
        let Some(name) = path.file_name() else { continue };
        if path.is_file() && path.extension().is_some_and(|e| e == "json") && copy_new(&path, &to.join(name))? {
            copied += 1;
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Keys(BTreeMap<String, String>);

    impl SecretStore for Keys {
        fn get(&self, p: &str) -> Result<Option<String>, String> {
            Ok(self.0.get(p).cloned())
        }
        fn set(&mut self, p: &str, v: &str) -> Result<(), String> {
            self.0.insert(p.into(), v.into());
            Ok(())
        }
        fn delete(&mut self, p: &str) -> Result<(), String> {
            self.0.remove(p);
            Ok(())
        }
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("echo-olddata-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    const SETTINGS: &str = r#"{"language":"uk","gemini_api_key":"fixture-key","setup_completed":true}"#;

    fn fixture(name: &str) -> (PathBuf, PathBuf) {
        let root = folder(name);
        let old = root.join("old");
        fs::create_dir_all(old.join("chats")).unwrap();
        fs::write(old.join(SETTINGS_FILE), SETTINGS).unwrap();
        fs::write(old.join("chats/a.json"), "{}").unwrap();
        fs::write(old.join("workflows.json"), r#"[{"name":"Notes","steps":[{"type":"app","target":"notepad"}]}]"#)
            .unwrap();
        (old, root.join("new"))
    }

    #[test]
    fn imports_once_and_leaves_the_old_folder_alone() {
        let (old, new) = fixture("once");
        let mut keys = Keys::default();
        let r = import_old(&old, &new, ImportContext::default(), Some(&mut keys));
        assert!(r.settings && r.workflows && r.problems.is_empty(), "{r:?}");
        assert_eq!((r.chats, r.aliases, r.secrets), (1, 1, 1));
        assert_eq!(keys.0["gemini"], "fixture-key");
        let s = settings_store::load(&new).0;
        assert_eq!(s.language, "uk");
        // The clipboard history is on, and the first copy will say so.
        assert!(s.clipboard_history_enabled && intro::due(&s, true) == Some(intro::Notice::Kept));
        assert!(!fs::read_to_string(new.join(SETTINGS_FILE)).unwrap().contains("fixture-key"));
        assert_eq!(fs::read_to_string(old.join(SETTINGS_FILE)).unwrap(), SETTINGS);
        assert!(!new.join(SECRETS_PENDING_FILE).exists());
        settings_store::update(&new, |s| s.clipboard_history_enabled = false).unwrap();
        assert_eq!(import_old(&old, &new, ImportContext::default(), Some(&mut keys)), Report::default());
        intro::settle(&new).unwrap();
        let s = settings_store::load(&new).0;
        assert!(!s.clipboard_history_enabled && intro::due(&s, true).is_none(), "off stays off");
    }

    #[test]
    fn a_trial_keeps_keys_for_the_first_normal_start() {
        let (old, new) = fixture("try");
        let r = import_old(&old, &new, ImportContext::default(), None::<&mut Keys>);
        assert!(r.settings && r.secrets == 0);
        assert!(new.join(SECRETS_PENDING_FILE).exists());
        let mut keys = Keys::default();
        let r = import_old(&old, &new, ImportContext::default(), Some(&mut keys));
        assert_eq!((r.settings, r.chats, r.secrets), (false, 0, 1));
        assert!(!new.join(SECRETS_PENDING_FILE).exists());
    }

    #[test]
    fn finds_the_old_folder() {
        let root = folder("find");
        assert_eq!(old_dir(Some(root.as_os_str())), None);
        assert_eq!(old_recordings_dir(Some(root.as_os_str())), None);
        fs::create_dir_all(root.join("EchoAssistant")).unwrap();
        fs::write(root.join("EchoAssistant").join(SETTINGS_FILE), "{}").unwrap();
        assert_eq!(old_dir(Some(root.as_os_str())), Some(root.join("EchoAssistant")));
        assert_eq!(old_recordings_dir(Some(root.as_os_str())), Some(root.join("EchoAssistant").join("recordings")));
        fs::create_dir_all(root.join("EchoAide").join("recordings")).unwrap();
        assert_eq!(old_recordings_dir(Some(root.as_os_str())), Some(root.join("EchoAide").join("recordings")));
        assert_eq!(old_dir(None), None);
        assert_eq!(old_recordings_dir(None), None);
    }
}
