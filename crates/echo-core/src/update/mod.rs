//! Pure update logic: SemVer, the update manifest, SHA-256 verification, and exe swap.

pub mod desk;
pub mod flow;
pub mod restart;
pub mod semver;
pub mod sha256;
pub mod swap;
pub mod types;

pub use restart::{build_icon_refresh_restart_script, build_restart_script, icon_refresh_script};
pub use semver::{compare_versions, is_newer_version, parse_version_output, ParseVersionError, PreId, SemVer};
pub use sha256::{hash_bytes, hash_hex, Sha256};
pub use swap::{
    cleanup_old_executables_in, is_update_temp, make_temp_filename, move_or_copy_file, rollback_executable,
    swap_executable, SwapOutcome, TEMP_PREFIX_LEGACY, TEMP_PREFIX_NEW,
};
pub use types::{
    BinaryVerifier, CancelFlag, UpdateError, UpdateInfo, UpdateManifest, UpdatePlan, UpdateProgress, UpdateTransport,
};

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

struct HashingWriter<'a, W: Write> {
    inner: &'a mut W,
    hasher: &'a mut Sha256,
}

impl<W: Write> Write for HashingWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Updater;

impl Updater {
    pub fn new() -> Self {
        Self
    }

    pub fn check_for_update(
        &self,
        transport: &dyn UpdateTransport,
        current_version: &str,
        server_url: &str,
    ) -> Result<UpdateInfo, UpdateError> {
        let url = server_url.trim();
        if url.is_empty() {
            return Err(UpdateError::EmptyUrl);
        }

        let ua = format!("EchoAide-Updater/{current_version}");
        let headers = [("User-Agent", ua.as_str()), ("Cache-Control", "no-cache")];
        let body = transport.get_bytes(url, &headers)?;
        let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&body);

        let manifest: UpdateManifest =
            serde_json::from_slice(body).map_err(|e| UpdateError::InvalidManifest(e.to_string()))?;

        // "min_version" is ignored, as in the old Echo.
        let available = is_newer_version(&manifest.version, current_version);

        Ok(UpdateInfo {
            available,
            current_version: current_version.to_string(),
            manifest: Some(manifest),
        })
    }

    pub fn download_and_verify(
        &self,
        transport: &dyn UpdateTransport,
        manifest: &UpdateManifest,
        temp_dir: &Path,
        cancel: &CancelFlag,
        on_progress: &mut dyn FnMut(UpdateProgress),
    ) -> Result<PathBuf, UpdateError> {
        let url = manifest.url.trim();
        if url.is_empty() {
            return Err(UpdateError::EmptyUrl);
        }
        if cancel.is_cancelled() {
            return Err(UpdateError::Cancelled);
        }

        fs::create_dir_all(temp_dir)
            .map_err(|e| UpdateError::Io(format!("failed to create temp directory: {e}")))?;

        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let temp_path = temp_dir.join(make_temp_filename(&manifest.version, nanos));

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&temp_path)
            .map_err(|e| UpdateError::Io(format!("failed to create temp file: {e}")))?;

        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let started = Instant::now();
        let mut last_report: Option<Instant> = None;

        let headers = [("User-Agent", "EchoAide-Updater")];
        let download_res = {
            let mut tee = HashingWriter { inner: &mut file, hasher: &mut hasher };
            transport.download(url, &headers, &mut tee, cancel, &mut |chunk_bytes, content_len| {
                downloaded = downloaded.saturating_add(chunk_bytes);
                if last_report.is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL) {
                    let total = content_len
                        .filter(|&n| n > 0)
                        .or((manifest.size_bytes > 0).then_some(manifest.size_bytes))
                        .unwrap_or(0);
                    let pct = if total > 0 {
                        ((downloaded as f64 / total as f64) * 100.0).min(100.0)
                    } else {
                        0.0
                    };
                    let elapsed = started.elapsed().as_secs_f64();
                    let speed = if elapsed > 0.0 { (downloaded as f64 / elapsed) as u64 } else { 0 };
                    on_progress(UpdateProgress {
                        downloaded_bytes: downloaded,
                        total_bytes: total,
                        percentage: pct,
                        speed_bytes_sec: speed,
                    });
                    last_report = Some(Instant::now());
                }
            })
        };

        let content_len = match download_res {
            Ok(len) => len,
            Err(err) => {
                drop(file);
                let _ = fs::remove_file(&temp_path);
                return Err(err);
            }
        };

        if let Err(e) = file.sync_all() {
            drop(file);
            let _ = fs::remove_file(&temp_path);
            return Err(UpdateError::Io(format!("failed to flush temp file: {e}")));
        }
        drop(file);

        if cancel.is_cancelled() {
            let _ = fs::remove_file(&temp_path);
            return Err(UpdateError::Cancelled);
        }

        let total = content_len
            .filter(|&n| n > 0)
            .or((manifest.size_bytes > 0).then_some(manifest.size_bytes))
            .unwrap_or(downloaded);
        let elapsed = started.elapsed().as_secs_f64();
        let speed = if elapsed > 0.0 { (downloaded as f64 / elapsed) as u64 } else { 0 };
        on_progress(UpdateProgress {
            downloaded_bytes: downloaded,
            total_bytes: total,
            percentage: if total > 0 { ((downloaded as f64 / total as f64) * 100.0).min(100.0) } else { 100.0 },
            speed_bytes_sec: speed,
        });

        if manifest.size_bytes > 0 && downloaded != manifest.size_bytes {
            let _ = fs::remove_file(&temp_path);
            return Err(UpdateError::SizeMismatch { expected: manifest.size_bytes, actual: downloaded });
        }

        // Without a hash nothing can be trusted: an empty one never matches.
        let expected_hash = manifest.sha256.trim();
        let actual_hash = hasher.finalize_hex();
        if !actual_hash.eq_ignore_ascii_case(expected_hash) {
            let _ = fs::remove_file(&temp_path);
            return Err(UpdateError::ChecksumMismatch {
                expected: expected_hash.to_ascii_lowercase(),
                actual: actual_hash,
            });
        }

        Ok(temp_path)
    }

    pub fn apply_update_plan(
        &self,
        plan: &UpdatePlan,
        verifier: Option<&dyn BinaryVerifier>,
    ) -> Result<SwapOutcome, UpdateError> {
        if let (Some(ver), Some(expected)) = (verifier, plan.expected_version.as_deref()) {
            ver.verify_version(&plan.new_exe, expected)?;
        }

        let outcome = swap_executable(&plan.target_exe, &plan.new_exe, plan.backup_exe.as_deref())?;

        if let Some(installed) = plan.installed_exe.as_deref() {
            if !same_path(&outcome.target_exe, installed) {
                if let Ok(meta) = fs::metadata(installed) {
                    if meta.is_file() && meta.len() > 0 {
                        let _ = fs::copy(&outcome.target_exe, installed);
                    }
                }
            }
        }

        Ok(outcome)
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
    norm(a) == norm(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("echo-update-mod-{label}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct MockTransport {
        responses: HashMap<String, Vec<u8>>,
        content_length: Option<u64>,
    }

    impl MockTransport {
        fn new() -> Self {
            Self { responses: HashMap::new(), content_length: None }
        }
    }

    impl UpdateTransport for MockTransport {
        fn get_bytes(&self, url: &str, _headers: &[(&str, &str)]) -> Result<Vec<u8>, UpdateError> {
            self.responses.get(url).cloned().ok_or_else(|| UpdateError::Http(format!("404: {url}")))
        }

        fn download(
            &self,
            url: &str,
            _headers: &[(&str, &str)],
            dest: &mut dyn Write,
            cancel: &CancelFlag,
            on_chunk: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Option<u64>, UpdateError> {
            let data = self.responses.get(url).ok_or_else(|| UpdateError::Http(format!("404: {url}")))?;
            let total = self.content_length.or(Some(data.len() as u64));
            for chunk in data.chunks(16) {
                if cancel.is_cancelled() {
                    return Err(UpdateError::Cancelled);
                }
                dest.write_all(chunk).map_err(|e| UpdateError::Io(e.to_string()))?;
                on_chunk(chunk.len() as u64, total);
            }
            Ok(total)
        }
    }

    struct MockVerifier {
        fail: bool,
    }

    impl BinaryVerifier for MockVerifier {
        fn verify_version(&self, _exe: &Path, expected_version: &str) -> Result<(), UpdateError> {
            if self.fail {
                Err(UpdateError::VersionCheckFailed(format!("expected {expected_version}")))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn check_for_update() {
        let mut transport = MockTransport::new();
        let manifest = UpdateManifest {
            version: "0.13.0".into(),
            release_date: "2026-09-24T20:00:00Z".into(),
            url: "https://example.com/echo_v0.13.0.exe".into(),
            sha256: "abcd1234".into(),
            notes: "New release notes".into(),
            ..Default::default()
        };
        let mut bytes = b"\xef\xbb\xbf".to_vec();
        bytes.extend_from_slice(&serde_json::to_vec(&manifest).unwrap());
        transport.responses.insert("https://example.com/latest.json".into(), bytes);

        let updater = Updater::new();
        let info = updater.check_for_update(&transport, "0.12.5", "https://example.com/latest.json").unwrap();
        assert!(info.available);
        assert_eq!(info.manifest.unwrap().version, "0.13.0");
    }

    #[test]
    fn download_and_verify() {
        let content = b"dummy executable binary content for test";
        let correct_hash = hash_hex(content);

        let mut transport = MockTransport::new();
        transport.content_length = Some(40);
        transport.responses.insert("https://example.com/bin".into(), content.to_vec());

        let temp_dir = TempDir::new("dl");
        let updater = Updater::new();
        let manifest = UpdateManifest {
            version: "0.13.0".into(),
            url: "https://example.com/bin".into(),
            sha256: correct_hash,
            size_bytes: content.len() as u64,
            ..Default::default()
        };

        let mut progress_events = 0usize;
        let downloaded_path = updater
            .download_and_verify(&transport, &manifest, temp_dir.path(), &CancelFlag::new(), &mut |_| {
                progress_events += 1;
            })
            .unwrap();

        assert!(progress_events > 0);
        assert_eq!(fs::read(&downloaded_path).unwrap(), content);

        let wrong_hash = UpdateManifest {
            version: "0.13.0".into(),
            url: "https://example.com/bin".into(),
            sha256: "invalidhash12345".into(),
            ..Default::default()
        };
        let err = updater
            .download_and_verify(&transport, &wrong_hash, temp_dir.path(), &CancelFlag::new(), &mut |_| {})
            .unwrap_err();
        assert!(matches!(err, UpdateError::ChecksumMismatch { .. }));

        let wrong_size = UpdateManifest {
            version: "0.13.0".into(),
            url: "https://example.com/bin".into(),
            size_bytes: 999,
            ..Default::default()
        };
        let err = updater
            .download_and_verify(&transport, &wrong_size, temp_dir.path(), &CancelFlag::new(), &mut |_| {})
            .unwrap_err();
        assert!(matches!(err, UpdateError::SizeMismatch { expected: 999, .. }));
    }

    #[test]
    fn temp_file_allocation_prefix() {
        let content = b"binary payload for update prefix test";
        let mut transport = MockTransport::new();
        transport.responses.insert("https://example.com/bin".into(), content.to_vec());

        let temp_dir = TempDir::new("prefix");
        let updater = Updater::new();
        let manifest = UpdateManifest {
            version: "0.31.0".into(),
            url: "https://example.com/bin".into(),
            sha256: hash_hex(content),
            size_bytes: content.len() as u64,
            ..Default::default()
        };

        let path = updater
            .download_and_verify(&transport, &manifest, temp_dir.path(), &CancelFlag::new(), &mut |_| {})
            .unwrap();
        let base_name = path.file_name().unwrap().to_string_lossy();
        assert!(base_name.starts_with("echo-aide_update_"), "got {base_name}");
    }

    #[test]
    fn apply_update_plan_verifies_version_swaps_and_updates_installed_copy() {
        let dir = TempDir::new("apply");
        let target_exe = dir.path().join("portable.exe");
        let installed_exe = dir.path().join("Programs").join("EchoAide").join("echo-aide.exe");
        let new_exe = dir.path().join("echo-aide_update_v0.51.0_1.tmp");

        fs::create_dir_all(installed_exe.parent().unwrap()).unwrap();
        fs::write(&target_exe, b"old portable").unwrap();
        fs::write(&installed_exe, b"old installed").unwrap();
        fs::write(&new_exe, b"new v0.51.0").unwrap();

        let plan = UpdatePlan {
            new_exe: new_exe.clone(),
            target_exe: target_exe.clone(),
            backup_exe: None,
            installed_exe: Some(installed_exe.clone()),
            expected_version: Some("0.51.0".into()),
        };

        let updater = Updater::new();
        let err = updater.apply_update_plan(&plan, Some(&MockVerifier { fail: true })).unwrap_err();
        assert!(matches!(err, UpdateError::VersionCheckFailed(_)));
        assert_eq!(fs::read(&target_exe).unwrap(), b"old portable");

        let outcome = updater.apply_update_plan(&plan, Some(&MockVerifier { fail: false })).unwrap();
        assert_eq!(fs::read(&target_exe).unwrap(), b"new v0.51.0");
        assert_eq!(fs::read(&installed_exe).unwrap(), b"new v0.51.0");
        assert_eq!(fs::read(&outcome.backup_exe).unwrap(), b"old portable");
    }
}
