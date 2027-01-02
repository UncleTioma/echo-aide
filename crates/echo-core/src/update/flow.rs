//! The update flow without Windows: the manifest, staging the new exe, watching it start.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::key::UPDATE_PUBLIC_KEY;
use super::types::is_valid_sha256_hex;
use super::verify::verify_manifest_with_key;
use super::{
    swap_executable, BinaryVerifier, CancelFlag, SemVer, SignatureVerifier, SwapOutcome, UpdateError, UpdateManifest,
    UpdateTransport, Updater,
};
use crate::i18n::tr;

/// The file of the newest full release; GitHub never lets `latest` be a prerelease or a draft.
/// `update_server_url` in the settings replaces it.
pub const DEFAULT_URL: &str = "https://github.com/UncleTioma/echo-aide/releases/latest/download/latest.json";
/// Replaces both, for tests.
pub const URL_ENV: &str = "ECHO_UPDATE_URL";
/// How long the new copy must stay alive before it is trusted.
pub const WATCH_FOR: Duration = Duration::from_secs(20);
const WATCH_STEP: Duration = Duration::from_millis(250);
/// Written into the data folder when the new version was rolled back.
pub const ROLLBACK_MARKER: &str = "update-rollback.txt";

/// How far an installation is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Percent; said once per whole percent.
    Downloading(u8),
    Verifying,
    /// The program file is replaced when the listener returns, so it can hold that back.
    Ready,
}

/// True for the default address up to 0.51.0, which wrote it into every settings.json: nobody chose
/// it. Only its path tells, whatever the host.
pub fn is_old_default(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    let host_and_path = url.strip_prefix("https://").and_then(|rest| rest.split_once('/'));
    host_and_path.is_some_and(|(host, path)| !host.is_empty() && path == "echo/updates/latest.json")
}

/// Whether the update manifest must carry a valid signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustMode {
    /// Default GitHub feed and `update_server_url`: valid signature required.
    Signed,
    /// Test channel selected by `ECHO_UPDATE_URL`: no signature required.
    EnvOverride,
}

/// The address of the manifest: the environment, then the settings, then the default.
pub fn server_url(env: Option<&str>, setting: &str) -> String {
    let setting = if is_old_default(setting) { "" } else { setting };
    [env.unwrap_or_default(), setting].into_iter().map(str::trim).find(|u| !u.is_empty()).unwrap_or(DEFAULT_URL).into()
}

/// Resolves the update manifest address and whether a signature is required.
pub fn server_target(env: Option<&str>, setting: &str) -> (String, TrustMode) {
    let from_env = env.is_some_and(|u| !u.trim().is_empty());
    let trust = if from_env { TrustMode::EnvOverride } else { TrustMode::Signed };
    (server_url(env, setting), trust)
}

/// HTTPS only; plain HTTP is for a server on this PC.
pub fn is_allowed_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("https://") {
        return !rest.is_empty() && !rest.starts_with('/');
    }
    let Some(rest) = lower.strip_prefix("http://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // "http://127.0.0.1@example.com" goes to example.com.
    if host.contains('@') {
        return false;
    }
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

/// Checks manifest fields and (when `trust == TrustMode::Signed`) its ECDSA P-256 signature.
pub fn validate_manifest(
    m: &UpdateManifest,
    trust: TrustMode,
    sig_verifier: &dyn SignatureVerifier,
) -> Result<(), UpdateError> {
    validate_manifest_with_key(m, trust, sig_verifier, UPDATE_PUBLIC_KEY)
}

pub fn validate_manifest_with_key(
    m: &UpdateManifest,
    trust: TrustMode,
    sig_verifier: &dyn SignatureVerifier,
    public_key: &[u8],
) -> Result<(), UpdateError> {
    let bad = |why: &str| Err(UpdateError::InvalidManifest(format!("version \"{}\": {why}", m.version)));
    if m.version.is_empty()
        || m.version != m.version.trim()
        || m.version.contains(['\n', '\r'])
        || SemVer::parse(&m.version).is_err()
    {
        return bad("not a version");
    }
    if !is_valid_sha256_hex(m.sha256.trim()) {
        return bad("no SHA-256");
    }
    if !is_allowed_url(&m.url) {
        return bad("the file address is not HTTPS");
    }
    if trust == TrustMode::Signed {
        verify_manifest_with_key(m, public_key, sig_verifier)?;
    }
    Ok(())
}

/// The published version if it is above `current`, or `None`. A manifest that cannot be trusted whole is refused.
pub fn check(
    transport: &dyn UpdateTransport,
    sig_verifier: &dyn SignatureVerifier,
    current: &str,
    url: &str,
    trust: TrustMode,
) -> Result<Option<UpdateManifest>, UpdateError> {
    check_with_key(transport, sig_verifier, current, url, trust, UPDATE_PUBLIC_KEY)
}

pub fn check_with_key(
    transport: &dyn UpdateTransport,
    sig_verifier: &dyn SignatureVerifier,
    current: &str,
    url: &str,
    trust: TrustMode,
    public_key: &[u8],
) -> Result<Option<UpdateManifest>, UpdateError> {
    if !is_allowed_url(url) {
        return Err(UpdateError::BadUrl(url.into()));
    }
    let info = Updater::new().check_for_update(transport, current, url)?;
    let Some(m) = info.manifest else { return Ok(None) };
    if SemVer::parse(&m.version).is_err() {
        return Err(UpdateError::InvalidManifest(format!("version \"{}\": not a version", m.version)));
    }
    if !info.available {
        return Ok(None);
    }
    validate_manifest_with_key(&m, trust, sig_verifier, public_key)?;
    Ok(Some(m))
}

/// What the user reads about a failure; the details go to the log.
pub fn explain(e: &UpdateError) -> &'static str {
    match e {
        UpdateError::Http(_) | UpdateError::Cancelled => tr("the update server does not answer"),
        UpdateError::EmptyUrl | UpdateError::BadUrl(_) => {
            tr("the update address in the settings must start with https://")
        }
        UpdateError::InvalidManifest(_) => tr("the update information on the server is damaged"),
        UpdateError::InvalidSignature(_) => tr("the update signature could not be verified"),
        UpdateError::NotFound(_) => tr("the update file is not on the server"),
        UpdateError::ChecksumMismatch { .. } | UpdateError::SizeMismatch { .. } => {
            tr("the downloaded file is damaged, nothing was changed")
        }
        UpdateError::VersionCheckFailed(_) => tr("the downloaded version does not start, nothing was changed"),
        UpdateError::Io(_) | UpdateError::SwapFailed { .. } => tr("the program file could not be replaced"),
    }
}

/// Where the running exe goes: `echo-aide.old.exe`, or a unique name while that one is locked.
fn backup_path(target: &Path) -> PathBuf {
    let stem = target.file_stem().and_then(|s| s.to_str()).unwrap_or("echo-aide");
    let plain = target.with_file_name(format!("{stem}.old.exe"));
    if !plain.exists() || fs::remove_file(&plain).is_ok() {
        return plain;
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    target.with_file_name(format!("{stem}.old-{nanos}.exe"))
}

/// Downloads next to `target`, checks signature, hash and `--version`, then swaps. The target is untouched on error.
pub fn download_and_swap(
    transport: &dyn UpdateTransport,
    verifier: &dyn BinaryVerifier,
    sig_verifier: &dyn SignatureVerifier,
    manifest: &UpdateManifest,
    target: &Path,
    trust: TrustMode,
    on_step: &mut dyn FnMut(Step),
) -> Result<SwapOutcome, UpdateError> {
    download_and_swap_with_key(transport, verifier, sig_verifier, manifest, target, trust, UPDATE_PUBLIC_KEY, on_step)
}

#[allow(clippy::too_many_arguments)]
pub fn download_and_swap_with_key(
    transport: &dyn UpdateTransport,
    verifier: &dyn BinaryVerifier,
    sig_verifier: &dyn SignatureVerifier,
    manifest: &UpdateManifest,
    target: &Path,
    trust: TrustMode,
    public_key: &[u8],
    on_step: &mut dyn FnMut(Step),
) -> Result<SwapOutcome, UpdateError> {
    validate_manifest_with_key(manifest, trust, sig_verifier, public_key)?;
    let dir = target.parent().ok_or_else(|| UpdateError::Io("the program has no folder".into()))?;
    let mut said = None;
    let new = Updater::new().download_and_verify(transport, manifest, dir, &CancelFlag::new(), &mut |p| {
        let percent = p.percentage as u8;
        if said.replace(percent) != Some(percent) {
            on_step(Step::Downloading(percent));
        }
    })?;
    on_step(Step::Verifying);
    let swapped = verifier.verify_version(&new, &manifest.version).and_then(|()| {
        on_step(Step::Ready);
        swap_executable(target, &new, Some(&backup_path(target)))
    });
    if swapped.is_err() {
        let _ = fs::remove_file(&new);
    }
    swapped
}

/// Removes what earlier updates left next to the exe; locked files stay for the next start.
pub fn cleanup_leftovers(exe: &Path) -> usize {
    let (Some(dir), Some(stem)) = (exe.parent(), exe.file_stem().and_then(|s| s.to_str())) else {
        return 0;
    };
    let old = format!("{stem}.old").to_ascii_lowercase();
    let failed = format!("{stem}.exe.failed").to_ascii_lowercase();
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            (name.starts_with(&old) && name.ends_with(".exe")) || name == failed || super::is_update_temp(&name)
        })
        .filter(|e| fs::remove_file(e.path()).is_ok())
        .count()
}

/// The freshly started copy, as the handover sees it.
pub trait Probe {
    /// `Some(success)` once the process has ended.
    fn exited(&mut self) -> Option<bool>;
    fn has_window(&mut self) -> bool;
    fn sleep(&mut self, step: Duration);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Healthy,
    Died,
    NoWindow,
}

/// Watches for `limit` ([`WATCH_FOR`]). A clean exit (the user quit) is not a failure.
pub fn watch(probe: &mut dyn Probe, limit: Duration) -> Verdict {
    let mut waited = Duration::ZERO;
    loop {
        match probe.exited() {
            Some(true) => return Verdict::Healthy,
            Some(false) => return Verdict::Died,
            None => {}
        }
        if waited >= limit {
            return if probe.has_window() { Verdict::Healthy } else { Verdict::NoWindow };
        }
        probe.sleep(WATCH_STEP);
        waited += WATCH_STEP;
    }
}

#[cfg(test)]
mod tests {
    use super::super::verify::test_support::{sign_manifest, FakeVerifier, TEST_PUBLIC_KEY};
    use super::super::{hash_hex, rollback_executable};
    use super::*;
    use std::io::Write;

    const URL: &str = "https://example.com/latest.json";

    /// The manifest at [`URL`], the program at any other address.
    struct Server {
        manifest: Result<String, UpdateError>,
        program: Vec<u8>,
    }

    impl UpdateTransport for Server {
        fn get_bytes(&self, url: &str, _: &[(&str, &str)]) -> Result<Vec<u8>, UpdateError> {
            assert_eq!(url, URL);
            self.manifest.clone().map(String::into_bytes)
        }
        fn download(
            &self,
            url: &str,
            _: &[(&str, &str)],
            dest: &mut dyn Write,
            _: &CancelFlag,
            on_chunk: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Option<u64>, UpdateError> {
            assert_eq!(url, "https://example.com/echo-aide_v1.2.0.exe");
            dest.write_all(&self.program).map_err(|e| UpdateError::Io(e.to_string()))?;
            on_chunk(self.program.len() as u64, None);
            Ok(None)
        }
    }

    fn server() -> Server {
        let program = b"new program".to_vec();
        let mut manifest = UpdateManifest {
            version: "1.2.0".into(),
            release_date: "2026-12-28T10:00:00Z".into(),
            url: "https://example.com/echo-aide_v1.2.0.exe".into(),
            sha256: hash_hex(&program),
            size_bytes: program.len() as u64,
            min_version: "9.0.0".into(),
            notes: "n".into(),
            notes_en: Some("n".into()),
            notes_uk: Some("н".into()),
            mandatory: false,
            signature: String::new(),
        };
        sign_manifest(&mut manifest, &TEST_PUBLIC_KEY);
        Server { manifest: Ok(serde_json::to_string(&manifest).unwrap()), program }
    }

    fn edited(from: &str, to: &str) -> Server {
        let mut s = server();
        s.manifest = s.manifest.map(|m| {
            assert!(m.contains(from), "{from}");
            m.replace(from, to)
        });
        s
    }

    struct Verifier(bool);

    impl BinaryVerifier for Verifier {
        fn verify_version(&self, _: &Path, _: &str) -> Result<(), UpdateError> {
            self.0.then_some(()).ok_or_else(|| UpdateError::VersionCheckFailed("wrong version".into()))
        }
    }

    fn temp(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-flow-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn check_offers_only_newer_versions() {
        // "min_version" above ours does not matter: the old Echo ignored it too.
        let m = check_with_key(&server(), &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY)
            .unwrap()
            .unwrap();
        assert_eq!((m.version.as_str(), m.notes_for_lang("uk")), ("1.2.0", "н"));
        assert!(check_with_key(&server(), &FakeVerifier, "1.2.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY)
            .unwrap()
            .is_none());
        assert!(
            check_with_key(&server(), &FakeVerifier, "1.10.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY)
                .unwrap()
                .is_none(),
            "an old manifest is no news"
        );
    }

    #[test]
    fn a_damaged_manifest_is_refused() {
        let hash = hash_hex(b"new program");
        let sha = format!(r#""sha256":"{hash}","#);
        for (from, to) in [
            (sha.as_str(), ""),
            (hash.as_str(), "abc"),
            (r#""version":"1.2.0","#, ""),
            ("\"1.2.0\"", "\"soon\""),
            ("https://example.com/echo", "http://example.com/echo"),
            ("https://example.com/echo-aide_v1.2.0.exe", ""),
            (r#""mandatory":false,"#, r#""mandatory":"#),
            (r#""size_bytes":11"#, r#""size_bytes":"big""#),
        ] {
            let got =
                check_with_key(&edited(from, to), &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY);
            assert!(matches!(got, Err(UpdateError::InvalidManifest(_))), "{from} -> {to}: {got:?}");
        }
        let html = Server { manifest: Ok("<html>".into()), ..server() };
        assert!(matches!(
            check_with_key(&html, &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY),
            Err(UpdateError::InvalidManifest(_))
        ));
        let missing = Server { manifest: Err(UpdateError::NotFound("404".into())), ..server() };
        assert!(matches!(
            check_with_key(&missing, &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY),
            Err(UpdateError::NotFound(_))
        ));
    }

    #[test]
    fn addresses() {
        assert_eq!(server_url(None, " "), DEFAULT_URL);
        assert_eq!(server_url(None, " https://a/b "), "https://a/b");
        let old = "https://old.example/echo/updates/latest.json";
        assert_eq!(server_url(None, old), DEFAULT_URL, "written by an earlier version");
        assert_eq!(server_url(None, " HTTPS://Old.Example/Echo/updates/latest.json "), DEFAULT_URL);
        assert_eq!(server_url(Some(old), ""), old, "asked for in so many words");
        for typed in [
            "https://old.example/echo/updates/latest-test.json",
            "https://old.example/my/echo/updates/latest.json",
            "https://old.example/echo/updates/latest.json/x",
            "https://old.example/echo/updates/latest.json?a=1",
            "https:///echo/updates/latest.json",
            "http://localhost/echo/updates/latest.json",
            DEFAULT_URL,
        ] {
            assert!(!is_old_default(typed), "{typed}");
            assert_eq!(server_url(None, typed), typed);
        }
        assert_eq!(server_url(Some("http://localhost:1/x"), "https://a/b"), "http://localhost:1/x");
        assert_eq!(server_url(Some(""), "https://a/b"), "https://a/b");
        for ok in [DEFAULT_URL, "HTTPS://a/b", "http://127.0.0.1:8080/x", "http://localhost/x", "http://[::1]:9/x"] {
            assert!(is_allowed_url(ok), "{ok}");
        }
        for bad in [
            "",
            "https://",
            "https:///x",
            "http://example.com/x",
            "http://127.0.0.1.example.com/x",
            "http://127.0.0.1@example.com/x",
            "http://localhost:80@example.com/x",
            "file:///c:/x",
            "ftp://a/b",
        ] {
            assert!(!is_allowed_url(bad), "{bad}");
            assert!(matches!(
                check_with_key(&server(), &FakeVerifier, "1.1.0", bad, TrustMode::Signed, &TEST_PUBLIC_KEY),
                Err(UpdateError::BadUrl(_))
            ));
        }
        assert_eq!(server_target(None, "https://a/b"), ("https://a/b".into(), TrustMode::Signed));
        assert_eq!(server_target(Some(""), "https://a/b"), ("https://a/b".into(), TrustMode::Signed));
        assert_eq!(
            server_target(Some("https://test.example/latest.json"), "https://a/b"),
            ("https://test.example/latest.json".into(), TrustMode::EnvOverride)
        );
    }

    #[test]
    fn unsigned_and_tampered_manifests_are_refused_and_env_override_exempts() {
        let mut unsigned = serde_json::from_slice::<UpdateManifest>(&server().get_bytes(URL, &[]).unwrap()).unwrap();
        unsigned.signature.clear();
        let unsigned_server = Server { manifest: Ok(serde_json::to_string(&unsigned).unwrap()), ..server() };

        // Empty built-in key refuses even signed manifests.
        assert!(matches!(
            check(&server(), &FakeVerifier, "1.1.0", URL, TrustMode::Signed),
            Err(UpdateError::InvalidSignature(_))
        ));
        // Signed mode refuses unsigned, malformed, wrong key, and tampered fields.
        assert!(matches!(
            check_with_key(&unsigned_server, &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY),
            Err(UpdateError::InvalidSignature(_))
        ));
        assert!(matches!(
            check_with_key(&server(), &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &[0x11; 64]),
            Err(UpdateError::InvalidSignature(_))
        ));
        let valid_manifest = serde_json::from_slice::<UpdateManifest>(&server().get_bytes(URL, &[]).unwrap()).unwrap();
        for tampered in [
            UpdateManifest { version: "1.2.1".into(), ..valid_manifest.clone() },
            UpdateManifest { sha256: "00".repeat(32), ..valid_manifest.clone() },
            UpdateManifest { size_bytes: 99, ..valid_manifest.clone() },
            UpdateManifest { signature: "bad!".into(), ..valid_manifest },
        ] {
            let s = Server { manifest: Ok(serde_json::to_string(&tampered).unwrap()), ..server() };
            assert!(matches!(
                check_with_key(&s, &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY),
                Err(UpdateError::InvalidSignature(_))
            ));
        }

        // EnvOverride accepts unsigned manifests (even with empty built-in key).
        assert!(check(&unsigned_server, &FakeVerifier, "1.1.0", URL, TrustMode::EnvOverride).unwrap().is_some());

        // download_and_swap refuses unsigned manifests before touching network or disk.
        struct NoDownload;
        impl UpdateTransport for NoDownload {
            fn get_bytes(&self, _: &str, _: &[(&str, &str)]) -> Result<Vec<u8>, UpdateError> {
                unreachable!()
            }
            fn download(
                &self,
                _: &str,
                _: &[(&str, &str)],
                _: &mut dyn Write,
                _: &CancelFlag,
                _: &mut dyn FnMut(u64, Option<u64>),
            ) -> Result<Option<u64>, UpdateError> {
                panic!("download must not start for an unsigned manifest");
            }
        }
        let dir = temp("sig-refuse");
        let exe = dir.join("echo-aide.exe");
        fs::write(&exe, b"old program").unwrap();
        assert!(matches!(
            download_and_swap_with_key(
                &NoDownload,
                &Verifier(true),
                &FakeVerifier,
                &unsigned,
                &exe,
                TrustMode::Signed,
                &TEST_PUBLIC_KEY,
                &mut |_| {}
            ),
            Err(UpdateError::InvalidSignature(_))
        ));
        assert_eq!(fs::read(&exe).unwrap(), b"old program");
        assert_eq!(
            explain(&UpdateError::InvalidSignature("x".into())),
            tr("the update signature could not be verified")
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn swap_keeps_the_old_exe_and_rollback_brings_it_back() {
        let dir = temp("swap");
        let exe = dir.join("echo-aide.exe");
        fs::write(&exe, b"old program").unwrap();
        let t = server();
        let m = check_with_key(&t, &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY).unwrap().unwrap();

        assert!(download_and_swap_with_key(
            &t,
            &Verifier(false),
            &FakeVerifier,
            &m,
            &exe,
            TrustMode::Signed,
            &TEST_PUBLIC_KEY,
            &mut |_| {}
        )
        .is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old program");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        let mut steps = Vec::new();
        let out = download_and_swap_with_key(
            &t,
            &Verifier(true),
            &FakeVerifier,
            &m,
            &exe,
            TrustMode::Signed,
            &TEST_PUBLIC_KEY,
            &mut |s| {
                // Up to the last step nothing is replaced yet.
                assert_eq!(fs::read(&exe).unwrap(), b"old program");
                steps.push(s);
            },
        )
        .unwrap();
        assert_eq!(steps, [Step::Downloading(100), Step::Verifying, Step::Ready]);
        assert_eq!(out.backup_exe, dir.join("echo-aide.old.exe"));
        assert_eq!(fs::read(&exe).unwrap(), b"new program");

        rollback_executable(&exe, &out.backup_exe).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"old program");
        fs::write(dir.join("echo-aide.old-5.exe"), b"x").unwrap();
        fs::write(dir.join("echo-aide.exe.failed"), b"x").unwrap();
        fs::write(dir.join("keep.exe"), b"x").unwrap();
        assert_eq!(cleanup_leftovers(&exe), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wrong_download_is_refused() {
        let dir = temp("hash");
        let exe = dir.join("echo-aide.exe");
        fs::write(&exe, b"old program").unwrap();
        let mut t = server();
        let mut m =
            check_with_key(&t, &FakeVerifier, "1.1.0", URL, TrustMode::Signed, &TEST_PUBLIC_KEY).unwrap().unwrap();
        t.program = b"bad program".to_vec();
        assert!(matches!(
            download_and_swap_with_key(
                &t,
                &Verifier(true),
                &FakeVerifier,
                &m,
                &exe,
                TrustMode::Signed,
                &TEST_PUBLIC_KEY,
                &mut |_| {}
            ),
            Err(UpdateError::ChecksumMismatch { .. })
        ));
        t.program = b"new prog".to_vec();
        assert!(matches!(
            download_and_swap_with_key(
                &t,
                &Verifier(true),
                &FakeVerifier,
                &m,
                &exe,
                TrustMode::Signed,
                &TEST_PUBLIC_KEY,
                &mut |_| {}
            ),
            Err(UpdateError::SizeMismatch { .. })
        ));
        t.program = b"new program".to_vec();
        m.sha256.clear();
        assert!(
            download_and_swap_with_key(
                &t,
                &Verifier(true),
                &FakeVerifier,
                &m,
                &exe,
                TrustMode::Signed,
                &TEST_PUBLIC_KEY,
                &mut |_| {}
            )
            .is_err(),
            "no hash, no trust"
        );
        assert_eq!(fs::read(&exe).unwrap(), b"old program");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    struct Fake {
        time: Duration,
        dies_at: Option<(Duration, bool)>,
        window: bool,
    }

    impl Probe for Fake {
        fn exited(&mut self) -> Option<bool> {
            self.dies_at.filter(|(at, _)| self.time >= *at).map(|(_, ok)| ok)
        }
        fn has_window(&mut self) -> bool {
            self.window
        }
        fn sleep(&mut self, step: Duration) {
            self.time += step;
        }
    }

    #[test]
    fn watch_verdicts() {
        let run = |dies_at, window| watch(&mut Fake { time: Duration::ZERO, dies_at, window }, WATCH_FOR);
        let at = |s| Duration::from_secs(s);
        assert_eq!(run(None, true), Verdict::Healthy);
        assert_eq!(run(None, false), Verdict::NoWindow);
        assert_eq!(run(Some((at(5), false)), true), Verdict::Died);
        assert_eq!(run(Some((at(5), true)), false), Verdict::Healthy);
        assert_eq!(run(Some((at(60), false)), true), Verdict::Healthy);
    }
}
