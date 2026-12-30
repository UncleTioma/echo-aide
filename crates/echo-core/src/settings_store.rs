//! Reads and atomically rewrites `settings.json` in a data folder.

use std::fs;
use std::io;
use std::path::Path;

use crate::clip::intro;
use crate::settings::{self, Settings, Warning};

pub const SETTINGS_FILE: &str = "settings.json";
pub const BROKEN_FILE: &str = "settings.broken.json";

/// Missing or unreadable file gives the defaults.
pub fn load(dir: &Path) -> (Settings, Vec<Warning>) {
    read(dir).unwrap_or_default()
}

/// Like [`load`], but a file that is there and cannot be read now is an error.
pub fn read(dir: &Path) -> io::Result<(Settings, Vec<Warning>)> {
    match fs::read_to_string(dir.join(SETTINGS_FILE)) {
        Ok(json) => Ok(settings::parse(&json)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Default::default()),
        // Not text: as broken as half a document.
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok((Settings::default(), vec![Warning::BrokenDocument])),
        Err(e) => Err(e),
    }
}

/// Writes beside the old file and swaps. A broken old file is kept as [`BROKEN_FILE`].
pub fn save(dir: &Path, value: &Settings) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(SETTINGS_FILE);
    if load(dir).1.iter().any(Warning::requires_broken_backup) {
        fs::copy(&path, dir.join(BROKEN_FILE))?;
    }
    let tmp = dir.join("settings.json.tmp");
    fs::write(&tmp, settings::to_json(value))?;
    fs::rename(&tmp, &path)
}

/// Fresh load, one change, save: other writers of the file are not overwritten.
pub fn update(dir: &Path, change: impl FnOnce(&mut Settings)) -> io::Result<Settings> {
    let was_missing = !dir.join(SETTINGS_FILE).exists();
    let (mut value, warnings) = read(dir)?;
    let clipboard = value.clipboard_history_enabled;
    change(&mut value);
    // The switch was used, wherever that was; or what it said is lost: no more questions about it.
    if value.clipboard_history_enabled != clipboard || warnings.contains(&Warning::BrokenDocument) {
        value.clipboard_history_intro = intro::DONE.into();
    }
    if was_missing {
        value.notifications_widget_added = true;
    }
    save(dir, &value)?;
    Ok(load(dir).0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_keys_survive_load_and_save() {
        let d = std::env::temp_dir().join(format!("echo-store-unknown-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let file = r#"{"language":"uk","future":{"a":[1,2]},"api_key":"leak",
            "bar_layout":{"version":5,"future_bar":true,"entries":[
                {"id":"echo","type":"widget","at":0.5,"future_entry":"e"},
                {"id":"app:x","type":"app","at":0.9,"future_app":7}]}}"#;
        fs::write(d.join(SETTINGS_FILE), file).unwrap();
        update(&d, |s| s.voice_enabled = false).unwrap();
        let saved: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(d.join(SETTINGS_FILE)).unwrap()).unwrap();
        assert_eq!(saved["future"], serde_json::json!({"a": [1, 2]}));
        assert_eq!(saved["bar_layout"]["future_bar"], true);
        assert_eq!(saved["bar_layout"]["entries"][0]["future_entry"], "e");
        assert_eq!(saved["bar_layout"]["entries"][1]["future_app"], 7);
        assert_eq!(saved["voice_enabled"], false);
        // Credentials are still never written back.
        assert!(saved.get("api_key").is_none());
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn update_saves_and_keeps_a_broken_file() {
        let d = std::env::temp_dir().join(format!("echo-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        assert_eq!(load(&d).0, Settings::default());
        let s = update(&d, |s| s.language = "uk".into()).unwrap();
        assert_eq!(s.language, "uk");
        // Invalid values fall back before they reach the file.
        let s = update(&d, |s| s.openai_model = "  ".into()).unwrap();
        assert_eq!(s.openai_model, Settings::default().openai_model);
        assert_eq!(s.language, "uk");
        fs::write(d.join(SETTINGS_FILE), "{broken").unwrap();
        update(&d, |s| s.voice_enabled = false).unwrap();
        assert_eq!(fs::read_to_string(d.join(BROKEN_FILE)).unwrap(), "{broken");
        let _ = fs::remove_dir_all(d);
    }
}
