//! Small machine facts the settings and wizard windows share.

use std::path::{Path, PathBuf};

use echo_core::i18n::{set_language, Language};
use echo_core::settings::{Settings, Warning};
use echo_core::{settings_store, setup_flow};
use echo_ui::Theme;
use echo_voice::stt::choice::{find_cli_and_model, stt_model_info};
use echo_voice::tts::voices::VoicePaths;

/// Folder of models and speech programs: the chosen one, else `<data>\voice`.
pub fn voice_dir(data: &Path, s: &Settings) -> PathBuf {
    if s.voice_dir.trim().is_empty() {
        data.join("voice")
    } else {
        PathBuf::from(&s.voice_dir)
    }
}

/// The voice is downloaded, or may be in a folder that cannot be reached now.
pub fn voice_here(data: &Path, s: &Settings, id: &str) -> bool {
    let chosen = s.voice_dir.trim();
    let paths = VoicePaths { data_dir: data.to_path_buf(), voice_dir: chosen, ..VoicePaths::default() };
    paths.has_voice(id) || (!chosen.is_empty() && !Path::new(chosen).is_dir())
}

/// At start: moves the setting off a voice that is not offered any more and is not on disk.
pub fn settle_voice(data: &Path) {
    let (old, warnings) = settings_store::load(data);
    if warnings.iter().any(Warning::requires_broken_backup) {
        return;
    }
    let mut new = old.clone();
    if setup_flow::settle_voice(&mut new, |id| voice_here(data, &old, id)) {
        if let Err(e) = settings_store::update(data, |s| s.tts_voice = new.tts_voice) {
            echo_platform::warn!("voice setting: {e}");
        }
    }
}

/// The model of `engine` and the program that runs it are both on disk.
pub fn stt_ready(voice: &Path, engine: &str) -> bool {
    let path = std::env::var_os("PATH");
    let (cli, model) = find_cli_and_model(&voice.join("models"), stt_model_info(engine), path.as_deref());
    cli.is_some() && model.is_some()
}

/// `(endpoint id, name)` of the active microphones.
pub fn microphones() -> Vec<(String, String)> {
    echo_voice::devices::list_devices(echo_voice::devices::DeviceKind::Capture)
        .map(|list| list.into_iter().map(|d| (d.id, d.name)).collect())
        .unwrap_or_default()
}

/// The theme the settings ask for, with "follow Windows" resolved.
pub fn theme_id(s: &Settings) -> &str {
    match s.follow_windows_theme {
        true if echo_gfx::system_dark() => "dark",
        true => "light",
        false => s.theme.as_str(),
    }
}

pub fn theme_of(s: &Settings) -> Theme {
    match theme_id(s) {
        "light" => Theme::light(),
        "midnight" => Theme::midnight(),
        _ => Theme::dark(),
    }
}

pub fn apply_language(language: &str) {
    set_language(if language == "uk" { Language::Uk } else { Language::En });
}

#[cfg(test)]
mod tests {
    use super::*;

    const LESSAC: &str = "en_US-lessac-high";
    const KRISTIN: &str = "en_US-kristin-medium";

    fn temp(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-services-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(voice: &Path, id: &str) {
        std::fs::create_dir_all(voice.join("models")).unwrap();
        for ext in ["onnx", "onnx.json"] {
            std::fs::write(voice.join("models").join(format!("{id}.{ext}")), b"{}").unwrap();
        }
    }

    fn settled(dir: &Path, json: &str) -> String {
        std::fs::write(dir.join(settings_store::SETTINGS_FILE), json).unwrap();
        settle_voice(dir);
        settings_store::load(dir).0.tts_voice
    }

    #[test]
    fn start_moves_an_old_voice_only_when_it_is_not_downloaded() {
        let dir = temp("settle");
        settle_voice(&dir);
        assert!(!dir.join(settings_store::SETTINGS_FILE).exists(), "a fresh start writes nothing");

        let lessac = r#"{"tts_voice":"en_US-lessac-high","setup_completed":true,"future":1}"#;
        assert_eq!(settled(&dir, lessac), KRISTIN);
        assert!(std::fs::read_to_string(dir.join(settings_store::SETTINGS_FILE)).unwrap().contains("future"));
        assert!(!dir.join("voice").exists(), "nothing is downloaded");

        put(&dir.join("voice"), LESSAC);
        assert_eq!(settled(&dir, lessac), LESSAC);
        assert_eq!(settled(&dir, r#"{"tts_voice":"en_US-ryan-high","setup_completed":true}"#), KRISTIN);
        assert_eq!(settled(&dir, "{}"), LESSAC, "installed again beside the kept voices");

        // A broken file is left for the first real change.
        assert_eq!(settled(&dir, "{broken"), KRISTIN);
        assert_eq!(std::fs::read_to_string(dir.join(settings_store::SETTINGS_FILE)).unwrap(), "{broken");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_imported_voice_folder_is_looked_into() {
        use echo_core::settings::import;
        let dir = temp("settle-import");
        let old = dir.join("old-voice");
        let json = serde_json::json!({"tts_voice": LESSAC, "setup_completed": true, "voice_dir": old}).to_string();
        let imported = echo_core::settings::to_json(&import::parse(&json).settings);
        assert_eq!(settled(&dir, &imported), LESSAC, "the drive may not be connected");
        put(&old, "uk_UA-mykyta-high");
        assert_eq!(settled(&dir, &imported), KRISTIN);
        put(&old, LESSAC);
        assert_eq!(settled(&dir, &imported), LESSAC);
        let _ = std::fs::remove_dir_all(dir);
    }
}
