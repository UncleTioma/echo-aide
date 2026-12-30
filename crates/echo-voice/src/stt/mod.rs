pub mod batch;
pub mod choice;
pub mod parakeet;
pub mod primer;
pub mod process;
pub mod whisper;

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::sanitizer::is_hallucination;
use crate::vad::VadConfig;
use crate::wav::encode_wav_f32_mono;

pub use choice::{
    has_nvidia_gpu, normalize_stt_engine, resolve_stt_language, stt_model_file, stt_model_info, stt_models, EngineKind,
    SttModelInfo,
};
pub use parakeet::{clean_parakeet_output, ParakeetCliStt};
pub use primer::{load_primer, load_primer_with, trim_to_speech};
pub use process::{
    CancelOnDrop, CancelToken, ProcessOutput, ProcessRunner, ProcessSpec, SystemProcessRunner, DEFAULT_STT_TIMEOUT,
};
pub use whisper::{clean_whisper_output, WhisperCliStt};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SttError {
    Cancelled,
    Timeout,
    RuntimeMissing,
    NotInstalled { engine: String, cli: String, model: String },
    Io(String),
    ProcessFailed { message: String, stderr: String },
    InvalidAudio(String),
}

#[cfg(windows)]
fn runtime_missing_message() -> &'static str {
    echo_platform::vc_runtime::message()
}

#[cfg(not(windows))]
fn runtime_missing_message() -> &'static str {
    echo_core::i18n::tr("The Microsoft Visual C++ library is missing. Get it in Settings > Voice")
}

impl fmt::Display for SttError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "speech recognition cancelled"),
            Self::Timeout => write!(f, "speech recognition timed out"),
            Self::RuntimeMissing => f.write_str(runtime_missing_message()),
            Self::NotInstalled { engine, cli, model } => {
                write!(f, "speech recognition model {engine} is not installed: requires {cli} and {model}")
            }
            Self::Io(msg) | Self::InvalidAudio(msg) => write!(f, "{msg}"),
            Self::ProcessFailed { message, stderr } => {
                if stderr.is_empty() {
                    write!(f, "stt process failed: {message}")
                } else {
                    write!(f, "stt process failed: {message}: {stderr}")
                }
            }
        }
    }
}

impl std::error::Error for SttError {}

impl From<io::Error> for SttError {
    fn from(err: io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

pub trait SttEngine: Send + Sync {
    fn transcribe(&self, pcm: &[f32], cancel: &CancelToken) -> Result<String, SttError>;
}

pub trait BatchTranscriber: Send + Sync {
    fn transcribe_files(&self, wavs: &[PathBuf], cancel: &CancelToken) -> Result<Vec<String>, SttError>;
}

#[derive(Debug, Clone, Default)]
pub struct MockStt {
    pub result: String,
    pub err: Option<SttError>,
}

impl SttEngine for MockStt {
    fn transcribe(&self, _pcm: &[f32], cancel: &CancelToken) -> Result<String, SttError> {
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }
        if let Some(err) = &self.err {
            return Err(err.clone());
        }
        if !self.result.is_empty() {
            return Ok(self.result.clone());
        }
        Ok("погода у Києві".to_string())
    }
}

impl BatchTranscriber for MockStt {
    fn transcribe_files(&self, wavs: &[PathBuf], cancel: &CancelToken) -> Result<Vec<String>, SttError> {
        if let Some(err) = &self.err {
            return Err(err.clone());
        }
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }
        Ok(vec![self.result.clone(); wavs.len()])
    }
}

pub enum ResolvedEngine {
    Whisper(WhisperCliStt),
    Parakeet(ParakeetCliStt),
    Unavailable(MockStt),
}

impl SttEngine for ResolvedEngine {
    fn transcribe(&self, pcm: &[f32], cancel: &CancelToken) -> Result<String, SttError> {
        match self {
            Self::Whisper(w) => w.transcribe(pcm, cancel),
            Self::Parakeet(p) => p.transcribe(pcm, cancel),
            Self::Unavailable(m) => m.transcribe(pcm, cancel),
        }
    }
}

impl BatchTranscriber for ResolvedEngine {
    fn transcribe_files(&self, wavs: &[PathBuf], cancel: &CancelToken) -> Result<Vec<String>, SttError> {
        match self {
            Self::Whisper(w) => w.transcribe_files(wavs, cancel),
            Self::Parakeet(p) => p.transcribe_files(wavs, cancel),
            Self::Unavailable(m) => m.transcribe_files(wavs, cancel),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SttResolveOptions<'a> {
    pub path_env: Option<&'a OsStr>,
    pub primer_env: Option<&'a str>,
    pub primer_wav_path: Option<&'a Path>,
    pub embedded_primer_wav: Option<&'a [u8]>,
    pub use_gpu: bool,
}

pub fn resolve_stt_engine(models_dir: &Path, language: &str, engine: &str) -> ResolvedEngine {
    let path_env = std::env::var_os("PATH");
    let primer_env = std::env::var("ECHO_PARAKEET_PRIMER").ok();
    let primer_wav_env = std::env::var_os("ECHO_PARAKEET_PRIMER_WAV");
    resolve_stt_engine_with_options(
        models_dir,
        language,
        engine,
        SttResolveOptions {
            path_env: path_env.as_deref(),
            primer_env: primer_env.as_deref(),
            primer_wav_path: primer_wav_env.as_deref().map(Path::new),
            embedded_primer_wav: Some(primer::EMBEDDED_PRIMER_UK),
            use_gpu: has_nvidia_gpu(),
        },
    )
}

pub fn resolve_stt_engine_with_options(
    models_dir: &Path,
    language: &str,
    engine: &str,
    options: SttResolveOptions<'_>,
) -> ResolvedEngine {
    let kind = normalize_stt_engine(engine, models_dir);
    let model = stt_model_info(kind.id());
    let (cli, model_path) = choice::find_cli_and_model(models_dir, model, options.path_env);
    let (Some(cli_path), Some(model_path)) = (cli, model_path) else {
        return ResolvedEngine::Unavailable(MockStt {
            result: String::new(),
            err: Some(SttError::NotInstalled {
                engine: kind.id().to_string(),
                cli: model.cli.to_string(),
                model: model.file.to_string(),
            }),
        });
    };

    match kind {
        EngineKind::Parakeet => {
            let parent = models_dir.parent();
            let mut dirs = Vec::new();
            dirs.push(models_dir);
            if let Some(p) = parent {
                dirs.push(p);
            }
            let primer = load_primer_with(
                language,
                options.primer_env,
                options.primer_wav_path,
                options.embedded_primer_wav,
                &dirs,
            );
            ResolvedEngine::Parakeet(ParakeetCliStt::new(cli_path, model_path, options.use_gpu, primer))
        }
        EngineKind::WhisperTurbo => ResolvedEngine::Whisper(WhisperCliStt::new(cli_path, model_path, language)),
    }
}

pub fn transcribe_pcm_batch(
    engine: &dyn BatchTranscriber,
    clips: &[&[f32]],
    cancel: &CancelToken,
) -> Result<Vec<String>, SttError> {
    if cancel.is_cancelled() {
        return Err(SttError::Cancelled);
    }
    if clips.is_empty() {
        return Ok(Vec::new());
    }

    let cfg = VadConfig::default();
    let mut temp_files = Vec::new();
    let mut slots: Vec<Option<i64>> = Vec::with_capacity(clips.len());
    for pcm in clips {
        if let Some((trimmed, speech_ms)) = trim_to_speech(pcm, cfg) {
            let wav = encode_wav_f32_mono(&trimmed, 16_000);
            temp_files.push(TempWavFile::create("echo_batch", &wav)?);
            slots.push(Some(speech_ms));
        } else {
            slots.push(None);
        }
    }

    if temp_files.is_empty() {
        return Ok(vec![String::new(); clips.len()]);
    }

    let paths: Vec<PathBuf> = temp_files.iter().map(|t| t.path().to_path_buf()).collect();
    let texts = engine.transcribe_files(&paths, cancel)?;
    let mut iter = texts.into_iter();
    let mut out = Vec::with_capacity(clips.len());
    for slot in slots {
        match slot {
            None => out.push(String::new()),
            Some(speech_ms) => {
                let text = iter.next().unwrap_or_default();
                if is_hallucination(&text, speech_ms) {
                    out.push(String::new());
                } else {
                    out.push(text);
                }
            }
        }
    }
    Ok(out)
}

pub(crate) struct TempWavFile {
    path: PathBuf,
}

impl TempWavFile {
    pub(crate) fn create(prefix: &str, bytes: &[u8]) -> Result<Self, SttError> {
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        for _ in 0..32 {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = dir.join(format!("{prefix}_{pid}_{seq}.wav"));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    if let Err(err) = file.write_all(bytes) {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        return Err(SttError::Io(err.to_string()));
                    }
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(SttError::Io(err.to_string())),
            }
        }
        Err(SttError::Io("failed to create unique temp wav".into()))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWavFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::primer::tests::primer_test_signal;
    use crate::wav::decode_wav;
    use std::sync::Mutex;

    struct BatchFake {
        calls: Mutex<Vec<Vec<PathBuf>>>,
        replies: Vec<String>,
    }

    impl BatchTranscriber for BatchFake {
        fn transcribe_files(&self, wavs: &[PathBuf], _cancel: &CancelToken) -> Result<Vec<String>, SttError> {
            self.calls.lock().unwrap().push(wavs.to_vec());
            for wav in wavs {
                let bytes = fs::read(wav).unwrap();
                let decoded = decode_wav(&bytes).unwrap();
                assert_eq!(decoded.sample_rate, 16_000);
                assert_eq!(decoded.channels, 1);
            }
            Ok(self.replies[..wavs.len()].to_vec())
        }
    }

    #[test]
    fn mock_stt_transcribe_and_batch() {
        let cancel = CancelToken::new();
        let mock = MockStt { result: "тестове розпізнавання".into(), err: None };
        assert_eq!(mock.transcribe(&[0.1, 0.2], &cancel).unwrap(), "тестове розпізнавання");

        let default_mock = MockStt::default();
        assert_eq!(default_mock.transcribe(&[0.1], &cancel).unwrap(), "погода у Києві");
        assert_eq!(mock.transcribe_files(&[PathBuf::from("a.wav")], &cancel).unwrap(), vec!["тестове розпізнавання"]);
    }

    #[test]
    fn resolve_selected_stt() {
        let base = std::env::temp_dir().join(format!("echo-stt-choice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let empty_path = OsStr::new("");

        for model in stt_models() {
            let root = base.join(model.id);
            let models = root.join("models");
            let model_file = models.join(model.file);
            let cli_file = root.join("whisper").join(model.cli);
            for file in [&model_file, &cli_file] {
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, b"fixture").unwrap();
            }

            let opts = SttResolveOptions { path_env: Some(empty_path), ..Default::default() };
            let engine = resolve_stt_engine_with_options(&models, "uk", model.id, opts);
            match (&engine, model.kind) {
                (ResolvedEngine::Parakeet(_), EngineKind::Parakeet)
                | (ResolvedEngine::Whisper(_), EngineKind::WhisperTurbo) => {}
                _ => panic!("unexpected engine for {}", model.id),
            }

            for file in [&cli_file, &model_file] {
                fs::remove_file(file).unwrap();
                let missing = resolve_stt_engine_with_options(&models, "uk", model.id, opts);
                match missing {
                    ResolvedEngine::Unavailable(m) => {
                        assert!(matches!(m.err, Some(SttError::NotInstalled { .. })));
                        assert!(m.transcribe(&[], &CancelToken::new()).is_err());
                    }
                    _ => panic!("missing selection silently replaced"),
                }
                fs::write(file, b"fixture").unwrap();
            }

            let other = if model.id == "parakeet" { "whisper-turbo" } else { "parakeet" };
            assert!(matches!(
                resolve_stt_engine_with_options(&models, "uk", other, opts),
                ResolvedEngine::Unavailable(_)
            ));

            for legacy in ["", "unknown"] {
                let resolved = resolve_stt_engine_with_options(&models, "uk", legacy, opts);
                match (&resolved, model.kind) {
                    (ResolvedEngine::Parakeet(_), EngineKind::Parakeet)
                    | (ResolvedEngine::Whisper(_), EngineKind::WhisperTurbo) => {}
                    _ => panic!("legacy normalization failed for {legacy:?} with {}", model.id),
                }
            }
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn resolve_parakeet_primer_cases() {
        let root = std::env::temp_dir().join(format!("echo-stt-primer-choice-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let model = stt_model_info("parakeet");
        for name in [model.cli, model.file] {
            fs::write(root.join(name), b"fixture").unwrap();
        }
        let primer_wav = encode_wav_f32_mono(&primer_test_signal(0.0, 0.5, 0.0), 16_000);
        let empty_path = OsStr::new("");

        for (language, env, enabled) in [
            ("uk", "", true),
            ("en", "", false),
            ("uk", "off", false),
            ("uk", "OFF", false),
            ("uk", "0", false),
            ("uk", "FaLsE", false),
        ] {
            let resolved = resolve_stt_engine_with_options(
                &root,
                language,
                "parakeet",
                SttResolveOptions {
                    path_env: Some(empty_path),
                    primer_env: Some(env),
                    primer_wav_path: None,
                    embedded_primer_wav: Some(&primer_wav),
                    use_gpu: false,
                },
            );
            match resolved {
                ResolvedEngine::Parakeet(p) => assert_eq!(p.has_primer(), enabled, "{language} {env}"),
                _ => panic!("expected parakeet"),
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_shipped_ukrainian_primer_is_used_for_parakeet_in_ukrainian_only() {
        let primer = primer::decode_wav_mono_16k(primer::EMBEDDED_PRIMER_UK).unwrap();
        // About four seconds of speech.
        assert!((32_000..96_000).contains(&primer.len()), "{}", primer.len());
        let (head, tail) = (&primer[..800], &primer[primer.len() - 800..]);
        assert!(head.iter().chain(tail).all(|s| s.abs() < 0.01), "the ends are silent");
        // A command after it is cut off right behind it, whatever its length.
        let (primed, cutoff) = primer::build_primed_pcm(&primer, &primer_test_signal(0.5, 1.0, 0.5)).unwrap();
        assert_eq!(primed[..primer.len()], primer[..]);
        assert_eq!(cutoff, (primer.len() as f64 / 160.0 + 20.0).round() as i32);
        let root = std::env::temp_dir().join(format!("echo-stt-shipped-primer-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let model = stt_model_info("parakeet");
        for name in [model.cli, model.file] {
            fs::write(root.join(name), b"fixture").unwrap();
        }
        for (language, want) in [("uk", true), ("en", false)] {
            match resolve_stt_engine(&root, language, "parakeet") {
                ResolvedEngine::Parakeet(p) => assert_eq!(p.has_primer(), want, "{language}"),
                _ => panic!("expected parakeet"),
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn transcribe_pcm_batch_skips_silent_and_batches_voiced() {
        let speech_ok = primer_test_signal(0.2, 1.0, 0.2);
        let silence = vec![0.0_f32; 16_000];
        let short_speech = primer_test_signal(0.2, 0.5, 0.2);

        let fake = BatchFake {
            calls: Mutex::new(Vec::new()),
            replies: vec!["Перший кліп".into(), "Дякую за перегляд!".into()],
        };
        let got = transcribe_pcm_batch(&fake, &[&speech_ok, &silence, &short_speech], &CancelToken::new()).unwrap();
        assert_eq!(got, vec!["Перший кліп", "", ""]);

        let calls = fake.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].len(), 2);
        for p in &calls[0] {
            assert!(!p.exists());
        }
    }
}
