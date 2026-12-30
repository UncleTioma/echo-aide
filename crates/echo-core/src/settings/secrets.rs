//! One-time migration of separated secrets into a credential store (e.g. Windows Credential Manager).

use super::import::ImportedSecrets;
use serde_json::{Map, Value};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Platform-agnostic secret storage backend (implemented by Windows Credential Manager).
pub trait SecretStore {
    fn get(&self, provider: &str) -> Result<Option<String>, String>;
    fn set(&mut self, provider: &str, value: &str) -> Result<(), String>;
    fn delete(&mut self, provider: &str) -> Result<(), String>;
}

/// Abstract read/write access to the persisted secrets file.
pub trait SecretsFileStore {
    fn read_text(&self) -> Result<Option<String>, String>;
    fn write_text(&mut self, text: &str) -> Result<(), String>;
}

/// Real filesystem backend for [`SecretsFileStore`].
#[derive(Clone, Debug)]
pub struct FsSecretsFile {
    path: PathBuf,
}

impl FsSecretsFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl SecretsFileStore for FsSecretsFile {
    fn read_text(&self) -> Result<Option<String>, String> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(Some(text)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("read secrets file: {err}")),
        }
    }

    fn write_text(&mut self, text: &str) -> Result<(), String> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|err| format!("create secrets dir: {err}"))?;
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, text.as_bytes()).map_err(|err| format!("write temp secrets file: {err}"))?;
        if let Err(err) = fs::rename(&tmp, &self.path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("replace secrets file: {err}"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// Number of non-empty secrets written to the credential store.
    pub moved: usize,
    /// Number of secrets already present in the credential store and left untouched.
    pub skipped_existing: usize,
    /// Number of secret entries stripped from the secrets file.
    pub removed_from_file: usize,
    /// Whether the secrets file was rewritten.
    pub file_updated: bool,
}

struct SecretEntry {
    provider: String,
    value: String,
}

impl fmt::Debug for SecretEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SecretEntry").field("provider", &self.provider).field("value", &"<redacted>").finish()
    }
}

fn provider_for_top_key(key: &str) -> Option<&'static str> {
    match key.to_ascii_lowercase().as_str() {
        "gemini_api_key" | "gemini" => Some("gemini"),
        "openai_api_key" | "openai" => Some("openai"),
        "claude_api_key" | "anthropic_api_key" | "claude" => Some("claude"),
        "chatgpt_token" | "chatgpt" => Some("chatgpt"),
        _ => None,
    }
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "api_key"
            | "apikey"
            | "secret"
            | "password"
            | "token"
            | "access_token"
            | "refresh_token"
            | "client_secret"
            | "authorization"
            | "gemini"
            | "openai"
            | "claude"
            | "chatgpt"
    ) || lower.ends_with("_api_key")
        || lower.ends_with("_secret")
        || lower.ends_with("_token")
}

fn extract_from_object(object: &mut Map<String, Value>, prefix: &str, out: &mut Vec<SecretEntry>) -> usize {
    let mut removed = 0usize;
    let keys: Vec<String> = object.keys().cloned().collect();
    for key in keys {
        let full_path = if prefix.is_empty() { key.clone() } else { format!("{prefix}.{key}") };
        if prefix.is_empty() && key == "additional" {
            let mut drop_additional = false;
            if let Some(Value::Object(extra)) = object.get_mut(&key) {
                let extra_keys: Vec<String> = extra.keys().cloned().collect();
                for ek in extra_keys {
                    if let Some(val) = extra.remove(&ek) {
                        removed += 1;
                        if let Some(text) = val.as_str() {
                            let provider = provider_for_top_key(&ek).map(str::to_string).unwrap_or(ek);
                            out.push(SecretEntry { provider, value: text.to_string() });
                        }
                    }
                }
                drop_additional = extra.is_empty();
            }
            if drop_additional {
                object.remove(&key);
            }
            continue;
        }
        let item_ids = prefix == "items" || prefix.ends_with(".items");
        if !item_ids && is_secret_key(&key) {
            if let Some(val) = object.remove(&key) {
                removed += 1;
                if let Some(text) = val.as_str() {
                    let provider = if prefix.is_empty() {
                        provider_for_top_key(&key).map(str::to_string).unwrap_or(full_path)
                    } else {
                        full_path
                    };
                    out.push(SecretEntry { provider, value: text.to_string() });
                }
            }
            continue;
        }
        if let Some(Value::Object(child)) = object.get_mut(&key) {
            removed += extract_from_object(child, &full_path, out);
        }
    }
    removed
}

/// Moves secrets from the secrets file into `store` once, then rewrites the file without them.
/// Any failure writing to `store` aborts before the file is modified.
pub fn migrate_secrets(
    file: &mut impl SecretsFileStore,
    store: &mut impl SecretStore,
) -> Result<MigrationReport, String> {
    let Some(raw) = file.read_text()? else {
        return Ok(MigrationReport::default());
    };
    if raw.trim().is_empty() {
        return Ok(MigrationReport::default());
    }
    let mut doc: Value = serde_json::from_str(&raw).map_err(|err| format!("parse secrets file: {err}"))?;
    let Some(object) = doc.as_object_mut() else {
        return Err("secrets file must be a JSON object".into());
    };
    let mut entries = Vec::new();
    let removed = extract_from_object(object, "", &mut entries);
    if removed == 0 {
        return Ok(MigrationReport::default());
    }

    let mut report = MigrationReport { removed_from_file: removed, ..MigrationReport::default() };
    for entry in entries {
        let trimmed = entry.value.trim();
        if trimmed.is_empty() {
            continue;
        }
        match store.get(&entry.provider)? {
            Some(existing) if !existing.trim().is_empty() => {
                report.skipped_existing += 1;
            }
            _ => {
                store.set(&entry.provider, trimmed)?;
                report.moved += 1;
            }
        }
    }

    let cleaned = serde_json::to_string_pretty(&doc).map_err(|err| format!("encode cleaned secrets: {err}"))? + "\n";
    file.write_text(&cleaned)?;
    report.file_updated = true;
    Ok(report)
}

/// Convenience wrapper for [`migrate_secrets`] backed by a file on disk.
pub fn migrate_secrets_file(path: &Path, store: &mut impl SecretStore) -> Result<MigrationReport, String> {
    let mut file = FsSecretsFile::new(path);
    migrate_secrets(&mut file, store)
}

/// Moves already-extracted [`ImportedSecrets`] into `store` without overwriting existing entries.
pub fn migrate_imported_secrets(
    secrets: &ImportedSecrets,
    store: &mut impl SecretStore,
) -> Result<MigrationReport, String> {
    let mut items = vec![
        ("gemini", secrets.gemini_api_key.as_str()),
        ("openai", secrets.openai_api_key.as_str()),
        ("claude", secrets.claude_api_key.as_str()),
    ];
    for (k, v) in &secrets.additional {
        items.push((k.as_str(), v.as_str()));
    }
    let mut report = MigrationReport::default();
    for (provider, value) in items {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        match store.get(provider)? {
            Some(existing) if !existing.trim().is_empty() => {
                report.skipped_existing += 1;
            }
            _ => {
                store.set(provider, trimmed)?;
                report.moved += 1;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct FakeSecretStore {
        items: BTreeMap<String, String>,
        fail_on_set: Option<String>,
    }

    impl SecretStore for FakeSecretStore {
        fn get(&self, provider: &str) -> Result<Option<String>, String> {
            Ok(self.items.get(provider).cloned())
        }

        fn set(&mut self, provider: &str, value: &str) -> Result<(), String> {
            if self.fail_on_set.as_deref() == Some(provider) {
                return Err(format!("simulated store failure for {provider}"));
            }
            self.items.insert(provider.to_string(), value.to_string());
            Ok(())
        }

        fn delete(&mut self, provider: &str) -> Result<(), String> {
            self.items.remove(provider);
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeFileStore {
        content: Option<String>,
        writes: usize,
    }

    impl SecretsFileStore for FakeFileStore {
        fn read_text(&self) -> Result<Option<String>, String> {
            Ok(self.content.clone())
        }

        fn write_text(&mut self, text: &str) -> Result<(), String> {
            self.writes += 1;
            self.content = Some(text.to_string());
            Ok(())
        }
    }

    #[test]
    fn migrates_secrets_once_and_cleans_file() {
        let raw = r#"{
  "gemini_api_key": "gem-secret-1",
  "openai_api_key": "oai-secret-2",
  "claude_api_key": "   ",
  "additional": {
    "custom.api_key": "extra-secret-3"
  }
}"#;
        let mut file = FakeFileStore { content: Some(raw.to_string()), writes: 0 };
        let mut store = FakeSecretStore::default();

        let first = migrate_secrets(&mut file, &mut store).unwrap();
        assert_eq!(first, MigrationReport { moved: 3, skipped_existing: 0, removed_from_file: 4, file_updated: true });
        assert_eq!(store.items.get("gemini").map(String::as_str), Some("gem-secret-1"));
        assert_eq!(store.items.get("openai").map(String::as_str), Some("oai-secret-2"));
        assert_eq!(store.items.get("custom.api_key").map(String::as_str), Some("extra-secret-3"));
        assert!(!store.items.contains_key("claude"));
        assert_eq!(file.content.as_deref(), Some("{}\n"));
        assert_eq!(file.writes, 1);

        // Second run is a no-op and does not rewrite the file.
        let second = migrate_secrets(&mut file, &mut store).unwrap();
        assert_eq!(second, MigrationReport::default());
        assert_eq!(file.writes, 1);
    }

    #[test]
    fn does_not_overwrite_existing_credentials_and_keeps_non_secret_fields() {
        let raw = r#"{
  "language": "uk",
  "gemini_api_key": "old-key",
  "openai_api_key": "new-key"
}"#;
        let mut file = FakeFileStore { content: Some(raw.to_string()), writes: 0 };
        let mut store = FakeSecretStore::default();
        store.items.insert("gemini".into(), "current-key".into());

        let report = migrate_secrets(&mut file, &mut store).unwrap();
        assert_eq!(report, MigrationReport { moved: 1, skipped_existing: 1, removed_from_file: 2, file_updated: true });
        assert_eq!(store.items.get("gemini").map(String::as_str), Some("current-key"));
        assert_eq!(store.items.get("openai").map(String::as_str), Some("new-key"));
        let cleaned = file.content.as_deref().unwrap();
        assert!(cleaned.contains("\"language\": \"uk\""));
        assert!(!cleaned.contains("old-key"));
        assert!(!cleaned.contains("new-key"));
        assert!(!cleaned.contains("gemini_api_key"));
    }

    #[test]
    fn store_failure_leaves_secrets_file_untouched() {
        let raw = r#"{"gemini_api_key":"g1","openai_api_key":"o1"}"#;
        let mut file = FakeFileStore { content: Some(raw.to_string()), writes: 0 };
        let mut store = FakeSecretStore { fail_on_set: Some("openai".into()), ..Default::default() };

        let err = migrate_secrets(&mut file, &mut store).unwrap_err();
        assert!(err.contains("openai"));
        assert_eq!(file.writes, 0);
        assert_eq!(file.content.as_deref(), Some(raw));
    }

    #[test]
    fn missing_and_broken_files_are_handled_safely() {
        let mut missing = FakeFileStore::default();
        let mut store = FakeSecretStore::default();
        assert_eq!(migrate_secrets(&mut missing, &mut store).unwrap(), MigrationReport::default());

        let mut broken = FakeFileStore { content: Some("{bad json".into()), writes: 0 };
        assert!(migrate_secrets(&mut broken, &mut store).is_err());
        assert_eq!(broken.writes, 0);
    }

    #[test]
    fn fs_migration_roundtrip() {
        let dir = std::env::temp_dir().join(format!("echo-secrets-mig-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secrets.json");
        fs::write(&path, r#"{"claude_api_key":"sk-ant-1"}"#).unwrap();

        let mut store = FakeSecretStore::default();
        let report = migrate_secrets_file(&path, &mut store).unwrap();
        assert_eq!(report.moved, 1);
        assert_eq!(store.items.get("claude").map(String::as_str), Some("sk-ant-1"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_imported_secrets_struct() {
        let mut secrets = ImportedSecrets {
            gemini_api_key: "g".into(),
            openai_api_key: String::new(),
            claude_api_key: "c".into(),
            additional: BTreeMap::from([("deepseek_api_key".into(), "d".into())]),
        };
        let mut store = FakeSecretStore::default();
        store.items.insert("claude".into(), "existing".into());
        let report = migrate_imported_secrets(&secrets, &mut store).unwrap();
        assert_eq!(report.moved, 2);
        assert_eq!(report.skipped_existing, 1);
        assert_eq!(store.items["gemini"], "g");
        assert_eq!(store.items["claude"], "existing");
        assert_eq!(store.items["deepseek_api_key"], "d");
        secrets.gemini_api_key.clear();
    }
}
