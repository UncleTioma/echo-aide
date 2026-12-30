use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::process::{ProcessRunner, ProcessSpec};
use super::SttError;

pub fn append_txt_extension(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".txt");
    PathBuf::from(os)
}

struct TempTxtGuard(Vec<PathBuf>);

impl Drop for TempTxtGuard {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = fs::remove_file(p);
        }
    }
}

pub fn batch_files<F>(
    spec: &ProcessSpec<'_>,
    wavs: &[PathBuf],
    runner: &dyn ProcessRunner,
    clean: F,
) -> Result<Vec<String>, SttError>
where
    F: Fn(&str) -> String,
{
    if wavs.is_empty() {
        return Ok(Vec::new());
    }

    let mut txt_paths = Vec::with_capacity(wavs.len());
    for wav in wavs {
        let txt = append_txt_extension(wav);
        if let Err(err) = fs::remove_file(&txt) {
            if err.kind() != io::ErrorKind::NotFound {
                return Err(SttError::Io(err.to_string()));
            }
        }
        txt_paths.push(txt);
    }
    let _cleanup = TempTxtGuard(txt_paths.clone());

    runner.run(spec)?;
    if spec.cancel.is_cancelled() {
        return Err(SttError::Cancelled);
    }

    let mut out = Vec::with_capacity(wavs.len());
    for (wav, txt) in wavs.iter().zip(&txt_paths) {
        let raw = fs::read_to_string(txt).map_err(|e| SttError::Io(format!("{}: {e}", wav.display())))?;
        let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        out.push(clean(trimmed));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::process::{CancelToken, ProcessOutput};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct FakeBatchRunner {
        calls: AtomicUsize,
        outputs: Vec<String>,
        fail: bool,
    }

    impl ProcessRunner for FakeBatchRunner {
        fn run(&self, spec: &ProcessSpec<'_>) -> Result<ProcessOutput, SttError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if self.fail {
                return Err(SttError::ProcessFailed { message: "boom".into(), stderr: "err".into() });
            }
            let wavs: Vec<&str> = spec.args.iter().filter(|a| a.ends_with(".wav")).map(String::as_str).collect();
            for (wav, text) in wavs.iter().zip(&self.outputs) {
                fs::write(append_txt_extension(Path::new(wav)), text).unwrap();
            }
            Ok(ProcessOutput { stdout: Vec::new(), stderr: Vec::new(), exit_code: 0 })
        }
    }

    #[test]
    fn batch_files_empty_does_not_spawn() {
        let runner = FakeBatchRunner { calls: AtomicUsize::new(0), outputs: Vec::new(), fail: false };
        let cancel = CancelToken::new();
        let spec = ProcessSpec {
            program: Path::new("whisper-cli.exe"),
            args: &[],
            timeout: Duration::from_secs(10),
            cancel: &cancel,
        };
        let res = batch_files(&spec, &[], &runner, |s| s.to_string()).unwrap();
        assert!(res.is_empty());
        assert_eq!(runner.calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn batch_files_removes_stale_txt_strips_bom_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("echo-stt-batch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.wav");
        let b = dir.join("b.wav");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        fs::write(append_txt_extension(&a), "stale").unwrap();

        let runner = FakeBatchRunner {
            calls: AtomicUsize::new(0),
            outputs: vec!["\u{feff} Перше ".into(), "Друге".into()],
            fail: false,
        };
        let args = vec![a.to_string_lossy().into_owned(), b.to_string_lossy().into_owned()];
        let cancel = CancelToken::new();
        let spec = ProcessSpec {
            program: Path::new("cli.exe"),
            args: &args,
            timeout: Duration::from_secs(10),
            cancel: &cancel,
        };
        let out = batch_files(&spec, &[a.clone(), b.clone()], &runner, |s| s.trim().to_string()).unwrap();
        assert_eq!(out, vec!["Перше", "Друге"]);
        assert!(!append_txt_extension(&a).exists());
        assert!(!append_txt_extension(&b).exists());

        fs::write(append_txt_extension(&a), "stale").unwrap();
        let failing = FakeBatchRunner { calls: AtomicUsize::new(0), outputs: Vec::new(), fail: true };
        assert!(batch_files(&spec, &[a.clone(), b.clone()], &failing, |s| s.to_string()).is_err());
        assert!(!append_txt_extension(&a).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
