//! Where piper and its voice models are: the same places the old Echo used.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::TtsError;

/// Tried in this order when the chosen voice is not here. Lessac and Ryan are not offered any more
/// but still speak for those who have them.
const PREFERRED: [&str; 7] = [
    "en_US-kristin-medium",
    "en_US-lessac-high",
    "en_US-ryan-high",
    "uk_UA-tetiana-high",
    "uk_UA-mykyta-high",
    "uk_UA-oleksa-high",
    "uk_UA-ukrainian_tts-medium",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PiperArchive {
    pub file: &'static str,
    pub bytes: u64,
    pub url: &'static str,
    pub sha256: &'static str,
}

pub fn piper_archive() -> PiperArchive {
    PiperArchive {
        file: "piper_windows_amd64.zip",
        bytes: 0,
        url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip",
        sha256: "",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceDownloadSpec {
    pub id: &'static str,
    pub subdir: &'static str,
    pub onnx_url: String,
    pub json_url: String,
}

const VOICE_SUBDIRS: [(&str, &str); 6] = [
    ("en_US-kristin-medium", "en/en_US/kristin/medium"),
    ("uk_UA-tetiana-high", "uk/uk_UA/tetiana/high"),
    ("uk_UA-mykyta-high", "uk/uk_UA/mykyta/high"),
    ("uk_UA-oleksa-high", "uk/uk_UA/oleksa/high"),
    ("uk_UA-ukrainian_tts-medium", "uk/uk_UA/ukrainian_tts/medium"),
    ("uk_UA-lada-x_low", "uk/uk_UA/lada/x_low"),
];

pub fn normalize_voice_id(voice: &str) -> &str {
    let trimmed = voice.trim();
    if trimmed == "en_US-amy-medium" {
        "en_US-kristin-medium"
    } else {
        trimmed
    }
}

pub fn voice_download_info(voice_id: &str) -> Option<VoiceDownloadSpec> {
    let id = normalize_voice_id(voice_id);
    let (id, subdir) = VOICE_SUBDIRS.iter().copied().find(|(v, _)| *v == id)?;
    let base = format!("https://huggingface.co/rhasspy/piper-voices/resolve/main/{subdir}/{id}");
    Some(VoiceDownloadSpec {
        id,
        subdir,
        onnx_url: format!("{base}.onnx"),
        json_url: format!("{base}.onnx.json"),
    })
}

#[derive(Debug, Clone, Default)]
pub struct VoicePaths<'a> {
    /// Echo's data directory.
    pub data_dir: PathBuf,
    /// `voice_dir` and `piper_path` settings; empty means default.
    pub voice_dir: &'a str,
    pub piper_path: &'a str,
    /// The `PATH` variable, searched last.
    pub path_env: Option<&'a OsStr>,
}

impl VoicePaths<'_> {
    fn voice_root(&self) -> PathBuf {
        if self.voice_dir.is_empty() {
            self.data_dir.join("voice")
        } else {
            PathBuf::from(self.voice_dir)
        }
    }

    pub fn find_piper(&self) -> Result<PathBuf, TtsError> {
        let voice = self.voice_root();
        let default = voice.join("piper").join("piper.exe");
        let mut candidates = Vec::new();
        if !self.piper_path.is_empty() {
            candidates.push(PathBuf::from(self.piper_path));
        }
        candidates.extend([
            default.clone(),
            self.data_dir.join("bin").join("piper").join("piper.exe"),
            voice.join("piper.exe"),
            voice.join("models").join("piper.exe"),
        ]);
        if let Some(path) = self.path_env {
            candidates.extend(std::env::split_paths(path).map(|d| d.join("piper.exe")));
        }
        candidates.into_iter().find(|p| p.is_file()).ok_or(TtsError::PiperMissing(default))
    }

    /// The voice can speak: its model and config are both on disk.
    pub fn has_voice(&self, id: &str) -> bool {
        let root = self.voice_root();
        [root.join("models"), root, self.data_dir.join("models")].iter().any(|dir| {
            let model = dir.join(format!("{id}.onnx"));
            model.is_file() && config_path(&model).is_file()
        })
    }

    /// The wanted voice, else a preferred one, else any compatible model.
    pub fn find_model(&self, voice: &str) -> Result<PathBuf, TtsError> {
        let root = self.voice_root();
        let dirs = [root.join("models"), root, self.data_dir.join("models")];
        let voice = normalize_voice_id(voice);
        let wanted = Some(voice).filter(|v| !v.is_empty()).into_iter().chain(PREFERRED);
        for name in wanted {
            for dir in &dirs {
                let model = dir.join(format!("{name}.onnx"));
                if model.is_file() && is_compatible(&model) {
                    return Ok(model);
                }
            }
        }
        for dir in &dirs {
            let Ok(entries) = std::fs::read_dir(dir) else { continue };
            let mut models: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                // Voice models are `<lang>_<REGION>-name-quality`; VAD and others live here too.
                .filter(|p| p.extension().is_some_and(|x| x == "onnx") && config_path(p).is_file())
                .filter(|p| is_compatible(p))
                .collect();
            models.sort();
            if let Some(model) = models.into_iter().next() {
                return Ok(model);
            }
        }
        Err(TtsError::VoiceMissing(dirs[0].clone()))
    }
}

fn config_path(model: &Path) -> PathBuf {
    let mut name = model.as_os_str().to_owned();
    name.push(".json");
    PathBuf::from(name)
}

/// The piper we ship cannot read configs whose phonemes are longer than one character.
/// A model without a config file is given the benefit of the doubt.
fn is_compatible(model: &Path) -> bool {
    let data = match std::fs::read(config_path(model)) {
        Ok(data) => data,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    let Ok(cfg) = serde_json::from_slice::<serde_json::Value>(&data) else { return false };
    cfg.get("phoneme_id_map")
        .and_then(|m| m.as_object())
        .is_some_and(|m| !m.is_empty() && m.keys().all(|k| k.chars().count() <= 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-tts-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("voice").join("models")).unwrap();
        std::fs::create_dir_all(dir.join("voice").join("piper")).unwrap();
        dir
    }

    #[test]
    fn missing_binary_and_voice_are_clear_errors() {
        let dir = temp("missing");
        let paths = VoicePaths { data_dir: dir.clone(), ..VoicePaths::default() };
        let err = paths.find_piper().unwrap_err();
        assert!(err.to_string().contains("piper.exe"), "{err}");
        assert!(matches!(paths.find_model("uk_UA-tetiana-high"), Err(TtsError::VoiceMissing(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wanted_voice_wins_and_incompatible_models_are_skipped() {
        let dir = temp("voices");
        let models = dir.join("voice").join("models");
        let good = r#"{"phoneme_id_map":{"a":[1]}}"#;
        let put = |name: &str, cfg: &str| {
            std::fs::write(models.join(format!("{name}.onnx")), b"x").unwrap();
            std::fs::write(models.join(format!("{name}.onnx.json")), cfg).unwrap();
        };
        put("uk_UA-tetiana-high", r#"{"phoneme_id_map":{"ab":[1]}}"#);
        put("en_US-ryan-high", good);
        put("zz_custom", good);
        std::fs::write(models.join("silero_vad.onnx"), b"x").unwrap();
        std::fs::write(dir.join("voice").join("piper").join("piper.exe"), b"x").unwrap();
        let paths = VoicePaths { data_dir: dir.clone(), ..VoicePaths::default() };
        assert_eq!(paths.find_model("zz_custom").unwrap(), models.join("zz_custom.onnx"));
        assert_eq!(paths.find_model("uk_UA-tetiana-high").unwrap(), models.join("en_US-ryan-high.onnx"));
        std::fs::remove_file(models.join("en_US-ryan-high.onnx")).unwrap();
        assert_eq!(paths.find_model("").unwrap(), models.join("zz_custom.onnx"));
        assert_eq!(paths.find_piper().unwrap(), dir.join("voice").join("piper").join("piper.exe"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn voice_download_info_normalizes_and_builds_urls() {
        assert_eq!(normalize_voice_id("en_US-amy-medium"), "en_US-kristin-medium");
        let spec = voice_download_info("en_US-amy-medium").unwrap();
        assert_eq!(spec.id, "en_US-kristin-medium");
        assert_eq!(spec.subdir, "en/en_US/kristin/medium");
        assert!(spec.onnx_url.ends_with("/en/en_US/kristin/medium/en_US-kristin-medium.onnx"));
        assert!(spec.json_url.ends_with("/en/en_US/kristin/medium/en_US-kristin-medium.onnx.json"));
        for id in ["unknown", "en_US-lessac-high", "en_US-ryan-high"] {
            assert!(voice_download_info(id).is_none(), "{id}");
        }
        assert_eq!(piper_archive().file, "piper_windows_amd64.zip");
    }
}
