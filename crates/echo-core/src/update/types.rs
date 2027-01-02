use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub release_date: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size_bytes: u64,
    /// Published for the format's sake: the old Echo never looked at it, and neither do we.
    #[serde(default)]
    pub min_version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_uk: Option<String>,
    #[serde(default)]
    pub mandatory: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub signature: String,
}

impl UpdateManifest {
    pub fn notes_for_lang(&self, lang: &str) -> &str {
        if is_ukrainian(lang) {
            if let Some(uk) = self.notes_uk.as_deref() {
                if !uk.trim().is_empty() {
                    return uk;
                }
            }
            if !self.notes.trim().is_empty() {
                return &self.notes;
            }
        }
        if let Some(en) = self.notes_en.as_deref() {
            if !en.trim().is_empty() {
                return en;
            }
        }
        &self.notes
    }
}

fn is_ukrainian(lang: &str) -> bool {
    let lower = lang.trim().to_ascii_lowercase();
    lower == "uk" || lower == "ua" || lower.starts_with("uk-") || lower.starts_with("uk_")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub available: bool,
    pub current_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<UpdateManifest>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct UpdateProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percentage: f64,
    pub speed_bytes_sec: u64,
}

pub(super) fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    EmptyUrl,
    /// Neither HTTPS nor this PC.
    BadUrl(String),
    InvalidManifest(String),
    InvalidSignature(String),
    Http(String),
    Io(String),
    Cancelled,
    ChecksumMismatch {
        expected: String,
        actual: String,
    },
    SizeMismatch {
        expected: u64,
        actual: u64,
    },
    VersionCheckFailed(String),
    SwapFailed {
        reason: String,
        rolled_back: bool,
    },
    NotFound(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyUrl => f.write_str("update URL is empty"),
            Self::BadUrl(url) => write!(f, "the update address must be HTTPS: {url}"),
            Self::InvalidManifest(msg) => write!(f, "invalid update manifest: {msg}"),
            Self::InvalidSignature(msg) => write!(f, "invalid update signature: {msg}"),
            Self::Http(msg) => write!(f, "HTTP error: {msg}"),
            Self::Io(msg) => write!(f, "I/O error: {msg}"),
            Self::Cancelled => f.write_str("update cancelled"),
            Self::ChecksumMismatch { expected, actual } => {
                write!(f, "checksum mismatch: expected {expected}, got {actual}")
            }
            Self::SizeMismatch { expected, actual } => {
                write!(f, "size mismatch: expected {expected} bytes, got {actual}")
            }
            Self::VersionCheckFailed(msg) => write!(f, "version check failed: {msg}"),
            Self::SwapFailed { reason, rolled_back } => {
                write!(f, "failed to replace executable ({reason}); rolled_back={rolled_back}")
            }
            Self::NotFound(msg) => write!(f, "not found: {msg}"),
        }
    }
}

impl std::error::Error for UpdateError {}

pub trait UpdateTransport {
    fn get_bytes(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, UpdateError>;

    fn download(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &mut dyn Write,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Option<u64>, UpdateError>;
}

pub trait BinaryVerifier {
    fn verify_version(&self, exe: &Path, expected_version: &str) -> Result<(), UpdateError>;
}

pub trait SignatureVerifier {
    fn verify_p256(&self, public_key: &[u8; 64], digest: &[u8; 32], signature: &[u8; 64]) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatePlan {
    pub new_exe: PathBuf,
    pub target_exe: PathBuf,
    pub backup_exe: Option<PathBuf>,
    pub installed_exe: Option<PathBuf>,
    pub expected_version: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_notes_for_lang() {
        let manifest = UpdateManifest {
            version: "0.47.0".into(),
            url: "https://example.com/echo_v0.47.0.exe".into(),
            notes: "Fallback notes".into(),
            notes_en: Some("English release notes".into()),
            notes_uk: Some("Український список змін".into()),
            ..Default::default()
        };

        assert_eq!(manifest.notes_for_lang("en"), "English release notes");
        assert_eq!(manifest.notes_for_lang("uk"), "Український список змін");
        assert_eq!(manifest.notes_for_lang("uk-UA"), "Український список змін");
        assert_eq!(manifest.notes_for_lang("ua"), "Український список змін");

        let legacy = UpdateManifest { notes: "Legacy notes".into(), ..Default::default() };
        assert_eq!(legacy.notes_for_lang("uk"), "Legacy notes");
        assert_eq!(legacy.notes_for_lang("en"), "Legacy notes");

        let english =
            UpdateManifest { notes_en: Some("English only".into()), notes_uk: Some(" ".into()), ..Default::default() };
        assert_eq!(english.notes_for_lang("uk"), "English only");
    }
}
