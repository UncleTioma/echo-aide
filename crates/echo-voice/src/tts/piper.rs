//! Piper as a sidecar: one short-lived process per sentence, inside a kill-on-close job.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Everything that goes on piper's command line.
#[derive(Debug, Clone, PartialEq)]
pub struct PiperConfig {
    pub exe: PathBuf,
    pub model: PathBuf,
    /// Speech speed, 1.0 is normal.
    pub speed: f64,
    pub threads: usize,
    /// Pause after a sentence, seconds.
    pub sentence_silence: f64,
}

impl PiperConfig {
    pub fn new(exe: impl Into<PathBuf>, model: impl Into<PathBuf>, speed: f64) -> Self {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
        Self { exe: exe.into(), model: model.into(), speed, threads, sentence_silence: 0.1 }
    }

    pub fn args(&self, output: &Path) -> Vec<OsString> {
        let speed = if self.speed.is_finite() && self.speed > 0.0 { self.speed.clamp(0.5, 2.0) } else { 1.0 };
        let mut args: Vec<OsString> = vec![
            "--model".into(),
            self.model.clone().into(),
            "--output_file".into(),
            output.into(),
            "--length_scale".into(),
            format!("{:.2}", 1.0 / speed).into(),
        ];
        if self.threads > 0 {
            args.extend(["--threads".into(), self.threads.to_string().into()]);
        }
        if self.sentence_silence >= 0.0 {
            args.extend(["--sentence_silence".into(), format!("{:.2}", self.sentence_silence).into()]);
        }
        args
    }
}

#[cfg(windows)]
pub use win::PiperSynth;

#[cfg(windows)]
mod win {
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Mutex;

    use echo_platform::job::Job;

    use super::super::{Clip, Synthesizer, TtsError};
    use super::PiperConfig;
    use crate::wav::read_wav;

    /// The job and the lock that keeps `abort` from slipping between the cancel check and the spawn.
    struct Sidecar {
        job: Job,
        gate: Mutex<()>,
    }

    impl Sidecar {
        /// Runs `cmd` to the end with `input` on stdin; `None` if cancelled.
        fn run(&self, cmd: &mut Command, input: &str, cancel: &AtomicBool) -> io::Result<Option<Output>> {
            cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
            let mut child = {
                let _gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
                if cancel.load(Ordering::SeqCst) {
                    return Ok(None);
                }
                self.job.spawn_no_window(cmd)?
            };
            if let Some(mut stdin) = child.stdin.take() {
                // A piper that died early is reported by its exit status below.
                let _ = stdin.write_all(input.as_bytes()).and_then(|()| stdin.write_all(b"\n"));
            }
            let out = child.wait_with_output()?;
            Ok((!cancel.load(Ordering::SeqCst)).then_some(out))
        }

        fn kill(&self) {
            let _gate = self.gate.lock().unwrap_or_else(|e| e.into_inner());
            self.job.terminate();
        }
    }

    struct TempWav(PathBuf);

    impl TempWav {
        fn new() -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            Self(std::env::temp_dir().join(format!("echo_tts_{}_{n}.wav", std::process::id())))
        }
    }

    impl Drop for TempWav {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    pub struct PiperSynth {
        cfg: PiperConfig,
        sidecar: Sidecar,
    }

    impl PiperSynth {
        /// Fails with a clear error if the binary or the voice is not there.
        pub fn new(cfg: PiperConfig) -> Result<Self, TtsError> {
            if !cfg.exe.is_file() {
                return Err(TtsError::PiperMissing(cfg.exe));
            }
            if !cfg.model.is_file() {
                return Err(TtsError::VoiceMissing(cfg.model));
            }
            if echo_platform::vc_runtime::missing_for(&cfg.exe) {
                return Err(TtsError::RuntimeMissing);
            }
            let job = Job::new().map_err(|e| TtsError::Synthesis(e.to_string()))?;
            Ok(Self { cfg, sidecar: Sidecar { job, gate: Mutex::new(()) } })
        }
    }

    impl Synthesizer for PiperSynth {
        fn synthesize(&self, sentence: &str, cancel: &AtomicBool) -> Result<Clip, TtsError> {
            let wav = TempWav::new();
            let mut cmd = Command::new(&self.cfg.exe);
            cmd.args(self.cfg.args(&wav.0));
            // Piper looks for espeak-ng-data next to itself.
            if let Some(dir) = self.cfg.exe.parent().filter(|d| *d != Path::new("")) {
                cmd.current_dir(dir);
            }
            let failed = |e: io::Error| TtsError::Synthesis(e.to_string());
            let Some(out) = self.sidecar.run(&mut cmd, sentence, cancel).map_err(failed)? else {
                return Err(TtsError::Cancelled);
            };
            if !out.status.success() {
                // The tail holds the reason; the head is model loading noise.
                let err = String::from_utf8_lossy(&out.stderr);
                let tail = err.trim().lines().last().unwrap_or_default();
                return Err(TtsError::Synthesis(format!("{} {tail}", out.status)));
            }
            let audio = read_wav(&wav.0).map_err(failed)?;
            Ok(Clip { samples: audio.samples, rate: audio.sample_rate, channels: audio.channels })
        }

        fn abort(&self) {
            self.sidecar.kill();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::{Duration, Instant};

        fn ping() -> Command {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            let mut cmd = Command::new(PathBuf::from(root).join("System32").join("ping.exe"));
            cmd.args(["-n", "30", "127.0.0.1"]);
            cmd
        }

        #[test]
        fn kill_ends_a_real_sidecar_fast_and_the_job_stays_usable() {
            let s = Sidecar { job: Job::new().unwrap(), gate: Mutex::new(()) };
            for _ in 0..2 {
                let cancel = AtomicBool::new(false);
                std::thread::scope(|scope| {
                    let run = scope.spawn(|| s.run(&mut ping(), "text", &cancel).map(|o| o.is_none()));
                    std::thread::sleep(Duration::from_millis(300));
                    assert!(!run.is_finished(), "the sidecar should still be running");
                    let t = Instant::now();
                    cancel.store(true, Ordering::SeqCst);
                    s.kill();
                    assert!(run.join().unwrap().unwrap());
                    // ping lasts 29 s, so only the kill ends it this soon. A tighter limit times the
                    // scheduler: a loaded machine has taken 121 ms.
                    assert!(t.elapsed() <= Duration::from_secs(2), "{:?}", t.elapsed());
                });
            }
        }

        #[test]
        fn missing_binary_is_a_clear_error() {
            let cfg = PiperConfig::new(r"Z:\nowhere\piper.exe", r"Z:\nowhere\voice.onnx", 1.0);
            let Err(err) = PiperSynth::new(cfg) else { panic!("must fail") };
            assert!(matches!(err, TtsError::PiperMissing(_)), "{err}");
            assert!(err.to_string().contains(r"Z:\nowhere\piper.exe"));
        }

        #[test]
        fn fake_exe_with_vc_dlls_constructs_when_model_exists() {
            let dir = std::env::temp_dir().join(format!("echo-piper-new-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let exe = dir.join("piper.exe");
            let model = dir.join("voice.onnx");
            std::fs::write(&exe, b"").unwrap();
            std::fs::write(&model, b"").unwrap();
            for dll in ["MSVCP140.dll", "VCRUNTIME140.dll", "VCRUNTIME140_1.dll"] {
                std::fs::write(dir.join(dll), b"").unwrap();
            }
            let cfg = PiperConfig::new(exe, model, 1.0);
            assert!(PiperSynth::new(cfg).is_ok());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_match_the_old_echo() {
        let mut cfg = PiperConfig::new("piper.exe", "m dir/v.onnx", 1.25);
        cfg.threads = 4;
        let got = cfg.args(Path::new("o.wav"));
        let want = [
            "--model",
            "m dir/v.onnx",
            "--output_file",
            "o.wav",
            "--length_scale",
            "0.80",
            "--threads",
            "4",
            "--sentence_silence",
            "0.10",
        ];
        assert_eq!(got, want.map(OsString::from));
    }

    #[test]
    fn speed_is_clamped() {
        for (speed, scale) in [(9.0, "0.50"), (0.1, "2.00"), (0.0, "1.00"), (f64::NAN, "1.00")] {
            let args = PiperConfig::new("p", "m", speed).args(Path::new("o"));
            assert_eq!(args[5], OsString::from(scale), "speed {speed}");
        }
    }
}
