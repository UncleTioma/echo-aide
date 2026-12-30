use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::sanitizer::is_hallucination;
use crate::vad::VadConfig;
use crate::wav::{encode_wav_f32_mono, read_wav};

use super::batch::batch_files;
use super::primer::{speech_duration_ms_i16, trim_to_speech};
use super::process::{CancelToken, ProcessRunner, ProcessSpec, SystemProcessRunner, DEFAULT_STT_TIMEOUT};
use super::{SttEngine, SttError, TempWavFile, BatchTranscriber};

#[derive(Clone)]
pub struct WhisperCliStt {
    cli_path: PathBuf,
    model_path: PathBuf,
    language: String,
    timeout: Duration,
    verify_files: bool,
    runner: Arc<dyn ProcessRunner>,
}

impl WhisperCliStt {
    pub fn new(cli_path: impl Into<PathBuf>, model_path: impl Into<PathBuf>, language: &str) -> Self {
        Self::create(cli_path, model_path, language, true, Arc::new(SystemProcessRunner::new()))
    }

    pub fn with_runner(
        cli_path: impl Into<PathBuf>,
        model_path: impl Into<PathBuf>,
        language: &str,
        runner: Arc<dyn ProcessRunner>,
    ) -> Self {
        Self::create(cli_path, model_path, language, false, runner)
    }

    fn create(
        cli_path: impl Into<PathBuf>,
        model_path: impl Into<PathBuf>,
        language: &str,
        verify_files: bool,
        runner: Arc<dyn ProcessRunner>,
    ) -> Self {
        let lang = if language.is_empty() { "en".to_string() } else { language.to_string() };
        Self {
            cli_path: cli_path.into(),
            model_path: model_path.into(),
            language: lang,
            timeout: DEFAULT_STT_TIMEOUT,
            verify_files,
            runner,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn cli_path(&self) -> &Path {
        &self.cli_path
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    pub fn language(&self) -> &str {
        &self.language
    }

    pub fn single_args(&self, wav: &Path) -> Vec<String> {
        vec![
            "-m".into(),
            self.model_path.to_string_lossy().into_owned(),
            "-l".into(),
            self.language.clone(),
            "-nt".into(),
            "-np".into(),
            "-fa".into(),
            "-sns".into(),
            "-f".into(),
            wav.to_string_lossy().into_owned(),
        ]
    }

    pub fn batch_args(&self, wavs: &[PathBuf]) -> Vec<String> {
        let mut args = vec![
            "-m".into(),
            self.model_path.to_string_lossy().into_owned(),
            "-l".into(),
            self.language.clone(),
            "-nt".into(),
            "-np".into(),
            "-sns".into(),
            "-otxt".into(),
        ];
        args.extend(wavs.iter().map(|p| p.to_string_lossy().into_owned()));
        args
    }

    fn ensure_files(&self) -> Result<(), SttError> {
        if !self.verify_files {
            return Ok(());
        }
        if !self.cli_path.exists() {
            return Err(SttError::Io(format!("whisper cli binary not found at {}", self.cli_path.display())));
        }
        if !self.model_path.exists() {
            return Err(SttError::Io(format!("whisper model not found at {}", self.model_path.display())));
        }
        Ok(())
    }
}

fn match_timestamp_at(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut pos = parse_time_part(s, 1)?;
    let rest = &s[pos..];
    let ws1 = rest.chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum::<usize>();
    pos += ws1;
    if !s[pos..].starts_with("-->") {
        return None;
    }
    pos += 3;
    let ws2 = s[pos..].chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum::<usize>();
    pos += ws2;
    pos = parse_time_part(s, pos)?;
    if s.as_bytes().get(pos) == Some(&b']') {
        Some(pos + 1)
    } else {
        None
    }
}

fn parse_time_part(s: &str, start: usize) -> Option<usize> {
    let b = s.as_bytes();
    if start + 5 > b.len() {
        return None;
    }
    if !(b[start].is_ascii_digit()
        && b[start + 1].is_ascii_digit()
        && b[start + 2] == b':'
        && b[start + 3].is_ascii_digit()
        && b[start + 4].is_ascii_digit())
    {
        return None;
    }
    let mut pos = start + 5;
    if b.get(pos) == Some(&b'.') {
        if pos + 4 > b.len()
            || !b[pos + 1].is_ascii_digit()
            || !b[pos + 2].is_ascii_digit()
            || !b[pos + 3].is_ascii_digit()
        {
            return None;
        }
        pos += 4;
    }
    Some(pos)
}

pub fn strip_whisper_timestamps(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw.as_bytes()[i] == b'[' {
            if let Some(end) = match_timestamp_at(&raw[i..]) {
                i += end;
                continue;
            }
        }
        let Some(ch) = raw[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn strip_noise_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        let closer = match rest.as_bytes()[0] {
            b'[' => Some(b']'),
            b'(' => Some(b')'),
            b'<' => Some(b'>'),
            _ => None,
        };
        if let Some(close) = closer {
            let line_len = rest.find('\n').unwrap_or(rest.len());
            if let Some(pos) = rest[1..line_len].bytes().position(|b| b == close) {
                i += 1 + pos + 1;
                continue;
            }
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub fn clean_whisper_output(raw: &str) -> String {
    let without_ts = strip_whisper_timestamps(raw);
    let without_tags = strip_noise_tags(&without_ts);
    without_tags.trim().to_string()
}

impl SttEngine for WhisperCliStt {
    fn transcribe(&self, pcm: &[f32], cancel: &CancelToken) -> Result<String, SttError> {
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }
        if pcm.is_empty() {
            return Ok(String::new());
        }
        self.ensure_files()?;

        let Some((trimmed, speech_ms)) = trim_to_speech(pcm, VadConfig::default()) else {
            return Ok(String::new());
        };
        let wav_bytes = encode_wav_f32_mono(&trimmed, 16_000);
        let tmp = TempWavFile::create("echo_whisper", &wav_bytes)?;
        let args = self.single_args(tmp.path());
        let output = self
            .runner
            .run(&ProcessSpec { program: &self.cli_path, args: &args, timeout: self.timeout, cancel })?;
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }

        let cleaned = clean_whisper_output(&String::from_utf8_lossy(&output.stdout));
        if is_hallucination(&cleaned, speech_ms) {
            return Ok(String::new());
        }
        Ok(cleaned)
    }
}

enum BatchSlot {
    Silent,
    Active(Option<i64>),
}

impl BatchTranscriber for WhisperCliStt {
    fn transcribe_files(&self, wavs: &[PathBuf], cancel: &CancelToken) -> Result<Vec<String>, SttError> {
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }
        if wavs.is_empty() {
            return Ok(Vec::new());
        }
        self.ensure_files()?;

        let mut slots = Vec::with_capacity(wavs.len());
        let mut active_wavs = Vec::new();
        for wav in wavs {
            match read_wav(wav) {
                Ok(audio) if audio.channels == 1 && audio.sample_rate > 0 => {
                    let cfg = VadConfig { sample_rate: audio.sample_rate, ..VadConfig::default() };
                    let speech_ms = speech_duration_ms_i16(&audio.samples, cfg);
                    if speech_ms == 0 {
                        slots.push(BatchSlot::Silent);
                    } else {
                        slots.push(BatchSlot::Active(Some(speech_ms)));
                        active_wavs.push(wav.clone());
                    }
                }
                _ => {
                    slots.push(BatchSlot::Active(None));
                    active_wavs.push(wav.clone());
                }
            }
        }

        if active_wavs.is_empty() {
            return Ok(vec![String::new(); wavs.len()]);
        }

        let args = self.batch_args(&active_wavs);
        let spec = ProcessSpec { program: &self.cli_path, args: &args, timeout: self.timeout, cancel };
        let texts = batch_files(&spec, &active_wavs, self.runner.as_ref(), clean_whisper_output)?;

        let mut active_iter = texts.into_iter();
        let mut out = Vec::with_capacity(wavs.len());
        for slot in slots {
            match slot {
                BatchSlot::Silent => out.push(String::new()),
                BatchSlot::Active(speech_ms) => {
                    let text = active_iter.next().unwrap_or_default();
                    if speech_ms.is_some_and(|ms| is_hallucination(&text, ms)) {
                        out.push(String::new());
                    } else {
                        out.push(text);
                    }
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::batch::append_txt_extension;
    use crate::stt::primer::tests::primer_test_signal;
    use crate::stt::process::ProcessOutput;
    use std::fs;
    use std::sync::Mutex;

    struct RecordingRunner {
        calls: Mutex<Vec<Vec<String>>>,
        stdout: String,
        txt_outputs: Vec<String>,
    }

    impl RecordingRunner {
        fn new(stdout: &str) -> Self {
            Self { calls: Mutex::new(Vec::new()), stdout: stdout.into(), txt_outputs: Vec::new() }
        }

        fn with_batch(outputs: Vec<&str>) -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                stdout: String::new(),
                txt_outputs: outputs.into_iter().map(str::to_string).collect(),
            }
        }
    }

    impl ProcessRunner for RecordingRunner {
        fn run(&self, spec: &ProcessSpec<'_>) -> Result<ProcessOutput, SttError> {
            self.calls.lock().unwrap().push(spec.args.to_vec());
            let wavs: Vec<&str> = spec.args.iter().filter(|a| a.ends_with(".wav")).map(String::as_str).collect();
            if spec.args.iter().any(|a| a == "-otxt") {
                for (wav, text) in wavs.iter().zip(&self.txt_outputs) {
                    fs::write(append_txt_extension(Path::new(wav)), text).unwrap();
                }
            }
            Ok(ProcessOutput { stdout: self.stdout.as_bytes().to_vec(), stderr: Vec::new(), exit_code: 0 })
        }
    }

    #[test]
    fn whisper_output_cleaning() {
        let raw = "[00:00.000 --> 00:02.500]  [музика] Привіт, світе! (сміх) <|endoftext|> \n[00:02 --> 00:04] Як справи?";
        assert_eq!(clean_whisper_output(raw), "Привіт, світе!   \n Як справи?");
        assert_eq!(clean_whisper_output("[unclosed (tag <ok>"), "[unclosed (tag");
    }

    #[test]
    fn whisper_args_and_default_language() {
        let runner = Arc::new(RecordingRunner::new("[00:00.000 --> 00:01.000] [music] Hello world (applause)"));
        let stt = WhisperCliStt::with_runner("whisper-cli.exe", "model.bin", "", runner.clone());
        assert_eq!(stt.language(), "en");

        let pcm = primer_test_signal(1.0, 1.0, 1.0);
        let text = stt.transcribe(&pcm, &CancelToken::new()).unwrap();
        assert_eq!(text, "Hello world");

        let calls = runner.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let args = &calls[0];
        assert!(args.windows(2).any(|w| w == ["-l", "en"]));
        assert!(args.contains(&"-fa".to_string()));
        assert!(args.contains(&"-sns".to_string()));
        let f_idx = args.iter().position(|a| a == "-f").unwrap();
        assert!(!Path::new(&args[f_idx + 1]).exists());
    }

    #[test]
    fn whisper_silence_and_hallucination_guards() {
        let runner = Arc::new(RecordingRunner::new("Дякую за перегляд!"));
        let stt = WhisperCliStt::with_runner("whisper-cli.exe", "model.bin", "uk", runner.clone());

        assert_eq!(stt.transcribe(&[], &CancelToken::new()).unwrap(), "");
        assert_eq!(stt.transcribe(&vec![0.0_f32; 16_000], &CancelToken::new()).unwrap(), "");
        assert_eq!(runner.calls.lock().unwrap().len(), 0);

        let short_speech = primer_test_signal(0.5, 0.5, 0.5);
        assert_eq!(stt.transcribe(&short_speech, &CancelToken::new()).unwrap(), "");
        assert_eq!(runner.calls.lock().unwrap().len(), 1);

        let long_speech = primer_test_signal(0.2, 2.5, 0.2);
        assert_eq!(stt.transcribe(&long_speech, &CancelToken::new()).unwrap(), "Дякую за перегляд!");
    }

    #[test]
    fn whisper_batch_skips_silent_wavs_and_filters_hallucinations() {
        let dir = std::env::temp_dir().join(format!("echo-whisper-batch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let silent_path = dir.join("silent.wav");
        let speech_path = dir.join("speech.wav");
        let hallu_path = dir.join("hallu.wav");
        fs::write(&silent_path, encode_wav_f32_mono(&vec![0.0_f32; 16_000], 16_000)).unwrap();
        fs::write(&speech_path, encode_wav_f32_mono(&primer_test_signal(0.0, 1.0, 0.0), 16_000)).unwrap();
        fs::write(&hallu_path, encode_wav_f32_mono(&primer_test_signal(0.0, 0.6, 0.0), 16_000)).unwrap();

        let runner = Arc::new(RecordingRunner::with_batch(vec![
            "\u{feff}[00:00.000 --> 00:01.000] Привіт",
            "Субтитри зроблено спільнотою",
        ]));
        let stt = WhisperCliStt::with_runner("whisper-cli.exe", "model.bin", "uk", runner.clone());
        let got = stt
            .transcribe_files(&[silent_path.clone(), speech_path.clone(), hallu_path.clone()], &CancelToken::new())
            .unwrap();
        assert_eq!(got, vec!["", "Привіт", ""]);
        let calls = runner.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(!calls[0].iter().any(|a| a.contains("silent.wav")));
        drop(calls);

        let all_silent = stt.transcribe_files(&[silent_path], &CancelToken::new()).unwrap();
        assert_eq!(all_silent, vec![""]);
        assert_eq!(runner.calls.lock().unwrap().len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
