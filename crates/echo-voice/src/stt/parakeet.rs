use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::wav::encode_wav_f32_mono;

use super::batch::batch_files;
use super::primer::{build_primed_pcm, parse_parakeet_tokens, strip_primer_echo, text_after_cutoff};
use super::process::{
    CancelToken, ProcessOutput, ProcessRunner, ProcessSpec, SystemProcessRunner, DEFAULT_STT_TIMEOUT,
};
use super::{BatchTranscriber, SttEngine, SttError, TempWavFile};

#[derive(Clone)]
pub struct ParakeetCliStt {
    cli_path: PathBuf,
    model_path: PathBuf,
    use_gpu: bool,
    primer: Option<Vec<f32>>,
    timeout: Duration,
    runner: Arc<dyn ProcessRunner>,
}

impl ParakeetCliStt {
    pub fn new(
        cli_path: impl Into<PathBuf>,
        model_path: impl Into<PathBuf>,
        use_gpu: bool,
        primer: Option<Vec<f32>>,
    ) -> Self {
        Self::with_runner(cli_path, model_path, use_gpu, primer, Arc::new(SystemProcessRunner::new()))
    }

    pub fn with_runner(
        cli_path: impl Into<PathBuf>,
        model_path: impl Into<PathBuf>,
        use_gpu: bool,
        primer: Option<Vec<f32>>,
        runner: Arc<dyn ProcessRunner>,
    ) -> Self {
        Self {
            cli_path: cli_path.into(),
            model_path: model_path.into(),
            use_gpu,
            primer,
            timeout: DEFAULT_STT_TIMEOUT,
            runner,
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn has_primer(&self) -> bool {
        self.primer.is_some()
    }

    pub fn cli_path(&self) -> &Path {
        &self.cli_path
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    pub fn build_args(&self, wav: &Path) -> Vec<String> {
        let mut args = vec![
            "-m".into(),
            self.model_path.to_string_lossy().into_owned(),
            "-np".into(),
            "-f".into(),
            wav.to_string_lossy().into_owned(),
        ];
        if !self.use_gpu {
            args.push("-ng".into());
        }
        args
    }

    pub fn batch_args(&self, wavs: &[PathBuf]) -> Vec<String> {
        let mut args = vec!["-m".into(), self.model_path.to_string_lossy().into_owned(), "-np".into(), "-otxt".into()];
        if !self.use_gpu {
            args.push("-ng".into());
        }
        args.extend(wavs.iter().map(|p| p.to_string_lossy().into_owned()));
        args
    }

    fn transcribe_plain(&self, pcm: &[f32], cancel: &CancelToken) -> Result<String, SttError> {
        let out = self.transcribe_pcm(pcm, false, cancel)?;
        Ok(clean_parakeet_output(&String::from_utf8_lossy(&out.stdout)))
    }

    fn transcribe_pcm(&self, pcm: &[f32], primed: bool, cancel: &CancelToken) -> Result<ProcessOutput, SttError> {
        let wav_bytes = encode_wav_f32_mono(pcm, 16_000);
        let tmp = TempWavFile::create("echo_parakeet", &wav_bytes)?;
        let mut args = self.build_args(tmp.path());
        if primed {
            args.push("-ps".into());
        }
        self.runner.run(&ProcessSpec { program: &self.cli_path, args: &args, timeout: self.timeout, cancel })
    }
}

pub fn clean_parakeet_output(raw: &str) -> String {
    let mut lines = Vec::new();
    for line in raw.split('\n') {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with("ggml_")
            || line.starts_with("Device ")
            || line.starts_with("load_backend")
        {
            continue;
        }
        lines.push(line);
    }
    lines.join(" ")
}

impl SttEngine for ParakeetCliStt {
    fn transcribe(&self, pcm: &[f32], cancel: &CancelToken) -> Result<String, SttError> {
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }
        if pcm.is_empty() {
            return Ok(String::new());
        }
        if let Some((primed, cutoff_cs)) = self.primer.as_deref().and_then(|p| build_primed_pcm(p, pcm)) {
            match self.transcribe_pcm(&primed, true, cancel) {
                Ok(out) => {
                    if cancel.is_cancelled() {
                        return Err(SttError::Cancelled);
                    }
                    if let Some(tokens) = parse_parakeet_tokens(&String::from_utf8_lossy(&out.stderr)) {
                        let text = strip_primer_echo(&text_after_cutoff(&tokens, cutoff_cs));
                        if !text.is_empty() {
                            return Ok(text);
                        }
                    }
                }
                Err(SttError::Cancelled) => return Err(SttError::Cancelled),
                Err(SttError::Timeout) => return Err(SttError::Timeout),
                Err(SttError::RuntimeMissing) => return Err(SttError::RuntimeMissing),
                Err(_) => {
                    if cancel.is_cancelled() {
                        return Err(SttError::Cancelled);
                    }
                }
            }
        }
        self.transcribe_plain(pcm, cancel)
    }
}

impl BatchTranscriber for ParakeetCliStt {
    fn transcribe_files(&self, wavs: &[PathBuf], cancel: &CancelToken) -> Result<Vec<String>, SttError> {
        if cancel.is_cancelled() {
            return Err(SttError::Cancelled);
        }
        let args = self.batch_args(wavs);
        let spec = ProcessSpec { program: &self.cli_path, args: &args, timeout: self.timeout, cancel };
        batch_files(&spec, wavs, self.runner.as_ref(), clean_parakeet_output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::primer::tests::primer_test_signal;
    use crate::stt::primer::{decode_wav_mono_16k, PRIMER_TEXT};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn parakeet_args_and_output() {
        for use_gpu in [false, true] {
            let p = ParakeetCliStt::new("parakeet-cli.exe", "model.bin", use_gpu, None);
            let args = p.build_args(Path::new("input.wav")).join(" ");
            assert!(!args.contains("-l"), "{args}");
            assert!(args.contains("-np"), "{args}");
            assert_eq!(args.contains("-ng"), !use_gpu, "{args}");
        }
        for (raw, want) in [
            ("", ""),
            ("ggml_cuda_init: found device\nDevice 0: NVIDIA\nload_backend: CUDA\nПривіт світе\n", "Привіт світе"),
            ("  Привіт\nсвіте  ", "Привіт світе"),
        ] {
            assert_eq!(clean_parakeet_output(raw), want);
        }
    }

    struct PrimerTestRunner {
        primer: Vec<f32>,
        expected_pcm: Vec<f32>,
        nil_primer: bool,
        name: &'static str,
        cancel_on_call: bool,
        fail_first: bool,
        stderr: &'static str,
        calls: AtomicUsize,
        seen_files: std::sync::Mutex<Vec<PathBuf>>,
    }

    impl ProcessRunner for PrimerTestRunner {
        fn run(&self, spec: &ProcessSpec<'_>) -> Result<ProcessOutput, SttError> {
            let call = self.calls.fetch_add(1, Ordering::Relaxed) + 1;
            let is_primed = spec.args.iter().any(|a| a == "-ps");
            let want_primed = call == 1 && !self.nil_primer && self.name != "long" && self.name != "silence";
            assert_eq!(is_primed, want_primed, "case={} args={:?}", self.name, spec.args);

            let idx = spec.args.iter().position(|a| a == "-f").unwrap();
            let file = PathBuf::from(&spec.args[idx + 1]);
            self.seen_files.lock().unwrap().push(file.clone());

            let bytes = std::fs::read(&file).unwrap();
            let pcm = decode_wav_mono_16k(&bytes).unwrap();
            let want_pcm = if is_primed {
                build_primed_pcm(&self.primer, &self.expected_pcm).unwrap().0
            } else {
                self.expected_pcm.clone()
            };
            assert_eq!(pcm.len(), want_pcm.len(), "case={}", self.name);
            for (i, (&got_s, &raw_want)) in pcm.iter().zip(&want_pcm).enumerate() {
                let want_s = f32::from((raw_want.clamp(-1.0, 1.0) * 32767.0) as i16) / 32768.0;
                assert_eq!(got_s, want_s, "case={} sample {i}", self.name);
            }

            if self.cancel_on_call {
                spec.cancel.cancel();
                return Err(SttError::Cancelled);
            }
            if self.fail_first && call == 1 {
                return Err(SttError::ProcessFailed { message: "CLI failed".into(), stderr: "failed".into() });
            }
            if is_primed {
                Ok(ProcessOutput {
                    stdout: PRIMER_TEXT.as_bytes().to_vec(),
                    stderr: self.stderr.as_bytes().to_vec(),
                    exit_code: 0,
                })
            } else {
                Ok(ProcessOutput {
                    stdout: "ggml_log\nЗвичайний текст\n".as_bytes().to_vec(),
                    stderr: Vec::new(),
                    exit_code: 0,
                })
            }
        }
    }

    #[test]
    fn parakeet_primer_transcribe_cases() {
        let primer = primer_test_signal(0.0, 1.0, 0.0);
        let short = primer_test_signal(1.0, 1.0, 1.0);
        let good_tokens = "[0] t0=0 t1=10 word_start=true \"▁Привіт\"\n[1] t0=160 t1=180 word_start=true \"▁тихіше\"";
        let decreasing_tokens = "[0] t0=0 t1=10 word_start=true \"▁Привіт\"\n[1] t0=160 t1=180 word_start=true \"▁тихіше\"\n[2] t0=10 t1=20 word_start=true \"▁ехо\"";
        let echo_only =
            "[0] t0=160 t1=170 word_start=true \"▁команда\"\n[1] t0=180 t1=190 word_start=true \"▁українською\"";
        let echo_stripped = "[0] t0=160 t1=170 word_start=true \"▁команда\"\n[1] t0=180 t1=190 word_start=true \"▁українською\"\n[2] t0=200 t1=210 word_start=true \"▁тихіше\"";

        struct Case<'a> {
            name: &'a str,
            pcm: Vec<f32>,
            nil_primer: bool,
            cancel_on_call: bool,
            fail_first: bool,
            stderr: &'a str,
            want_calls: usize,
            want: &'a str,
        }

        let cases = [
            Case {
                name: "primed",
                pcm: short.clone(),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: good_tokens,
                want_calls: 1,
                want: "Тихіше",
            },
            Case {
                name: "no tokens",
                pcm: short.clone(),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: "logs",
                want_calls: 2,
                want: "Звичайний текст",
            },
            Case {
                name: "all before cutoff",
                pcm: short.clone(),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: "[0] t0=0 t1=10 word_start=true \"▁Привіт\"",
                want_calls: 2,
                want: "Звичайний текст",
            },
            Case {
                name: "decreasing timestamps",
                pcm: short.clone(),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: decreasing_tokens,
                want_calls: 2,
                want: "Звичайний текст",
            },
            Case {
                name: "echo only after cutoff",
                pcm: short.clone(),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: echo_only,
                want_calls: 2,
                want: "Звичайний текст",
            },
            Case {
                name: "echo stripped after cutoff",
                pcm: short.clone(),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: echo_stripped,
                want_calls: 1,
                want: "Тихіше",
            },
            Case {
                name: "long",
                pcm: primer_test_signal(1.0, 5.0, 1.0),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: "",
                want_calls: 1,
                want: "Звичайний текст",
            },
            Case {
                name: "disabled",
                pcm: short.clone(),
                nil_primer: true,
                cancel_on_call: false,
                fail_first: false,
                stderr: "",
                want_calls: 1,
                want: "Звичайний текст",
            },
            Case {
                name: "cancelled",
                pcm: short.clone(),
                nil_primer: false,
                cancel_on_call: true,
                fail_first: false,
                stderr: "",
                want_calls: 1,
                want: "",
            },
            Case {
                name: "failed run",
                pcm: short,
                nil_primer: false,
                cancel_on_call: false,
                fail_first: true,
                stderr: "",
                want_calls: 2,
                want: "Звичайний текст",
            },
            Case {
                name: "silence",
                pcm: vec![0.0_f32; 16_000],
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: "",
                want_calls: 1,
                want: "Звичайний текст",
            },
            Case {
                name: "empty",
                pcm: Vec::new(),
                nil_primer: false,
                cancel_on_call: false,
                fail_first: false,
                stderr: "",
                want_calls: 0,
                want: "",
            },
        ];

        for c in cases {
            let runner = Arc::new(PrimerTestRunner {
                primer: primer.clone(),
                expected_pcm: c.pcm.clone(),
                nil_primer: c.nil_primer,
                name: c.name,
                cancel_on_call: c.cancel_on_call,
                fail_first: c.fail_first,
                stderr: c.stderr,
                calls: AtomicUsize::new(0),
                seen_files: std::sync::Mutex::new(Vec::new()),
            });
            let stt = ParakeetCliStt::with_runner(
                "parakeet-cli.exe",
                "model.bin",
                false,
                (!c.nil_primer).then(|| primer.clone()),
                runner.clone(),
            );
            let cancel = CancelToken::new();
            let res = stt.transcribe(&c.pcm, &cancel);
            if c.cancel_on_call {
                assert_eq!(res.unwrap_err(), SttError::Cancelled, "case={}", c.name);
            } else {
                assert_eq!(res.unwrap(), c.want, "case={}", c.name);
            }
            assert_eq!(runner.calls.load(Ordering::Relaxed), c.want_calls, "case={}", c.name);
            for file in runner.seen_files.lock().unwrap().iter() {
                assert!(!file.exists(), "temp WAV not removed: {}", file.display());
            }
        }
    }

    #[test]
    fn primed_runtime_missing_stops_without_fallback() {
        struct RuntimeMissingRunner {
            calls: AtomicUsize,
        }
        impl ProcessRunner for RuntimeMissingRunner {
            fn run(&self, _spec: &ProcessSpec<'_>) -> Result<ProcessOutput, SttError> {
                self.calls.fetch_add(1, Ordering::Relaxed);
                Err(SttError::RuntimeMissing)
            }
        }

        let primer = primer_test_signal(0.0, 1.0, 0.0);
        let short = primer_test_signal(1.0, 1.0, 1.0);
        let runner = Arc::new(RuntimeMissingRunner { calls: AtomicUsize::new(0) });
        let stt = ParakeetCliStt::with_runner("parakeet-cli.exe", "model.bin", false, Some(primer), runner.clone());
        let err = stt.transcribe(&short, &CancelToken::new()).unwrap_err();
        assert_eq!(err, SttError::RuntimeMissing);
        assert_eq!(runner.calls.load(Ordering::Relaxed), 1);
    }
}
