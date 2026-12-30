use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKind {
    Parakeet,
    WhisperTurbo,
}

impl EngineKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Parakeet => "parakeet",
            Self::WhisperTurbo => "whisper-turbo",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "parakeet" => Some(Self::Parakeet),
            "whisper-turbo" => Some(Self::WhisperTurbo),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SttModelInfo {
    pub kind: EngineKind,
    pub id: &'static str,
    pub name: &'static str,
    pub file: &'static str,
    pub size: &'static str,
    pub bytes: u64,
    pub cli: &'static str,
    pub url: &'static str,
    pub hint: &'static str,
    pub sha256: &'static str,
}

/// A release archive with the recognition programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliArchive {
    pub file: &'static str,
    pub bytes: u64,
    pub url: &'static str,
    pub sha256: &'static str,
}

/// The CUDA build is large, so only Whisper on an NVIDIA machine gets it.
pub fn cli_archive(kind: EngineKind, nvidia: bool) -> CliArchive {
    if kind == EngineKind::WhisperTurbo && nvidia {
        CliArchive {
            file: "whisper-cublas-12.4.0-bin-x64.zip",
            bytes: 674_539_285,
            url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5130/whisper-cublas-12.4.0-bin-x64.zip",
            sha256: "af520ddd034d985b55dfeea3e465ed93653ba2aee1a55e865033edc548c272a7",
        }
    } else {
        CliArchive {
            file: "whisper-bin-x64.zip",
            bytes: 8_573_270,
            url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5130/whisper-bin-x64.zip",
            sha256: "f9ec6c52a2e949b62ab51fa21d0d497958f9e41c3010c157c4e42932d5316f3c",
        }
    }
}

const MODELS: [SttModelInfo; 2] = [
    SttModelInfo {
        kind: EngineKind::Parakeet,
        id: "parakeet",
        name: "Parakeet v3 (fast)",
        file: "ggml-parakeet-tdt-0.6b-v3-q8_0.bin",
        size: "637 MB",
        bytes: 668_757_119,
        cli: "parakeet-cli.exe",
        url: "https://huggingface.co/ggml-org/parakeet-GGUF/resolve/main/ggml-parakeet-tdt-0.6b-v3-q8_0.bin",
        hint: "Runs fast without a GPU",
        sha256: "4d64e9e96c2792186d072fde0034df0ad670cf680a2f53069052ead827fd600e",
    },
    SttModelInfo {
        kind: EngineKind::WhisperTurbo,
        id: "whisper-turbo",
        name: "Whisper Large-v3 Turbo (accurate)",
        file: "ggml-large-v3-turbo.bin",
        size: "1.5 GB",
        bytes: 1_624_555_275,
        cli: "whisper-cli.exe",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
        hint: "Requires NVIDIA GPU",
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
    },
];

pub fn stt_models() -> &'static [SttModelInfo] {
    &MODELS
}

pub fn stt_model_info(engine: &str) -> &'static SttModelInfo {
    MODELS.iter().find(|m| m.id == engine).unwrap_or(&MODELS[1])
}

pub fn stt_model_file(engine: &str) -> &'static str {
    stt_model_info(engine).file
}

fn is_non_empty_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

pub fn normalize_stt_engine(engine: &str, models_dir: &Path) -> EngineKind {
    if let Some(kind) = EngineKind::from_id(engine) {
        return kind;
    }
    let whisper_file = stt_model_file(EngineKind::WhisperTurbo.id());
    for dir in model_search_dirs(models_dir).into_iter().flatten() {
        if is_non_empty_file(&dir.join(whisper_file)) {
            return EngineKind::WhisperTurbo;
        }
    }
    EngineKind::Parakeet
}

pub fn normalize_app_language(lang: &str) -> &'static str {
    let lower = lang.trim().to_lowercase();
    if lower.starts_with("uk") || matches!(lower.as_str(), "ua" | "ukrainian" | "українська") {
        "uk"
    } else {
        "en"
    }
}

pub fn resolve_stt_language(app_lang: &str, stt_lang: &str) -> String {
    match stt_lang.trim().to_lowercase().as_str() {
        "auto" => "auto".to_string(),
        "en" => "en".to_string(),
        "uk" | "ua" => "uk".to_string(),
        _ => normalize_app_language(app_lang).to_string(),
    }
}

pub fn has_nvidia_gpu() -> bool {
    has_nvidia_gpu_with(std::env::var_os("SystemRoot").as_deref(), std::env::var_os("PATH").as_deref())
}

pub fn has_nvidia_gpu_with(system_root: Option<&OsStr>, path_env: Option<&OsStr>) -> bool {
    let root = system_root.filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    if root.join("System32").join("nvcuda.dll").exists() {
        return true;
    }
    find_in_path("nvidia-smi.exe", path_env).is_some()
}

fn cli_search_dirs(models_dir: &Path) -> [Option<PathBuf>; 4] {
    let parent = models_dir.parent();
    [
        parent.map(|p| p.join("whisper")),
        parent.map(|p| p.join("bin").join("whisper")),
        Some(models_dir.to_path_buf()),
        Some(models_dir.join("whisper")),
    ]
}

fn model_search_dirs(models_dir: &Path) -> [Option<PathBuf>; 2] {
    [Some(models_dir.to_path_buf()), models_dir.parent().map(Path::to_path_buf)]
}

fn find_in_path(exe: &str, path_env: Option<&OsStr>) -> Option<PathBuf> {
    let path_env = path_env?;
    for dir in std::env::split_paths(path_env) {
        let candidate = dir.join(exe);
        if is_non_empty_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

pub fn find_cli_and_model(
    models_dir: &Path,
    model: &SttModelInfo,
    path_env: Option<&OsStr>,
) -> (Option<PathBuf>, Option<PathBuf>) {
    let cli = cli_search_dirs(models_dir)
        .into_iter()
        .flatten()
        .map(|d| d.join(model.cli))
        .find(|p| is_non_empty_file(p))
        .or_else(|| find_in_path(model.cli, path_env));

    let model_path =
        model_search_dirs(models_dir).into_iter().flatten().map(|d| d.join(model.file)).find(|p| is_non_empty_file(p));

    (cli, model_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stt_language_resolution() {
        assert_eq!(resolve_stt_language("en", "app"), "en");
        assert_eq!(resolve_stt_language("uk", "app"), "uk");
        assert_eq!(resolve_stt_language("uk", ""), "uk");
        assert_eq!(resolve_stt_language("en", "ua"), "uk");
        assert_eq!(resolve_stt_language("en", "UK"), "uk");
        assert_eq!(resolve_stt_language("uk", "en"), "en");
        assert_eq!(resolve_stt_language("uk", "auto"), "auto");
        assert_eq!(resolve_stt_language("українська", "app"), "uk");
    }

    #[test]
    fn nvidia_gpu_check_accepts_missing_system_root() {
        let empty = OsStr::new("");
        let _ = has_nvidia_gpu_with(Some(empty), Some(empty));
        assert!(!has_nvidia_gpu_with(Some(OsStr::new("Z:\\nonexistent-echo-root")), Some(empty)));
    }
}
