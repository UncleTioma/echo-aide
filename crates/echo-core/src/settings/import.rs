//! One-shot conversion of caller-provided Go settings JSON. Never reads old files.

use super::{model::normalize_language, theme, Settings, Value, Warning};
use std::{collections::BTreeMap, fmt};

/// Deliberately has neither Serialize nor a credential-revealing Debug implementation.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ImportedSecrets {
    pub gemini_api_key: String,
    pub openai_api_key: String,
    pub claude_api_key: String,
    /// Secret-bearing extension fields, indexed by their original JSON path.
    pub additional: BTreeMap<String, String>,
}

impl fmt::Debug for ImportedSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ImportedSecrets { <redacted> }")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedSettings {
    pub settings: Settings,
    pub secrets: ImportedSecrets,
    pub warnings: Vec<Warning>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ImportContext {
    /// None reproduces Go's unavailable-Windows-theme migration behavior.
    pub windows_dark: Option<bool>,
    pub experimental_themes: bool,
}

pub fn parse(json: &str) -> ImportedSettings {
    with_context(json, ImportContext::default())
}

pub fn with_context(json: &str, context: ImportContext) -> ImportedSettings {
    let Ok(mut value) = serde_json::from_str::<Value>(json) else {
        return broken();
    };
    if !value.is_object() {
        return broken();
    }
    let mut warnings = Vec::new();
    let secrets = extract_secrets(&mut value, &mut warnings);
    if let Some(object) = value.as_object_mut() {
        for (old, new) in
            [("fast_router_enabled", "local_model_enabled"), ("fast_router_allow_cpu", "local_model_allow_cpu")]
        {
            if let Some(old_value) = object.remove(old) {
                if !object.contains_key(new) {
                    object.insert(new.into(), old_value);
                }
                warnings.push(Warning::MigratedField { from: old.into(), to: new.into() });
            }
        }
        if object.get("tts_voice").and_then(Value::as_str) == Some("en_US-amy-medium") {
            object.insert("tts_voice".into(), Value::String("en_US-kristin-medium".into()));
            warnings.push(Warning::MigratedField {
                from: "tts_voice:en_US-amy-medium".into(),
                to: "tts_voice:en_US-kristin-medium".into(),
            });
        }
        // Go kept the call prompt off whatever the file said. Only the import does: here the user
        // can turn it on.
        for key in ["recorder_call_prompt", "recorder_call_prompt_browsers"] {
            if object.remove(key).is_some_and(|v| v != Value::Bool(false)) {
                warnings.push(Warning::InvalidField { path: key.into() });
            }
        }
        // Go clamps recorder bounds; the new parser falls back to defaults instead.
        for (key, min, max) in [("recorder_max_minutes", 5, 600), ("recorder_keep_audio_days", 0, 3650)] {
            if let Some(number) = object.get(key).and_then(Value::as_i64) {
                let clamped = number.clamp(min, max);
                if number != clamped {
                    object.insert(key.into(), Value::from(clamped));
                    warnings.push(Warning::InvalidField { path: key.into() });
                }
            }
        }
        if object.get("default_city").is_none_or(|v| v.as_str() == Some("")) {
            let language = object.get("language").and_then(Value::as_str).and_then(normalize_language);
            if language.as_deref() == Some("uk") {
                object.insert("default_city".into(), Value::String("Київ".into()));
            }
        }
        if object.get("currency_pairs").is_none()
            && (object.contains_key("currency_base") || object.contains_key("currency_quote"))
        {
            let base = object
                .get("currency_base")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_uppercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "USD".into());
            let quote = object
                .get("currency_quote")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_uppercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "UAH".into());
            object.insert("currency_pairs".into(), Value::Array(vec![Value::String(format!("{base}/{quote}"))]));
        }
        if object.get("crypto_coins").is_none() && object.contains_key("crypto_coin") {
            if let Some(coin) = object
                .get("crypto_coin")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_uppercase())
                .filter(|s| !s.is_empty())
            {
                object.insert("crypto_coins".into(), Value::Array(vec![Value::String(coin)]));
            }
        }
        if let Some(layout) = object.get_mut("bar_layout").and_then(Value::as_object_mut) {
            layout.entry("version").or_insert(Value::from(0));
            layout.entry("main_screen").or_insert(Value::from(0));
            // Migration accepts Go's clamping rules for persisted coordinates.
            if let Some(length) = layout.get("length").and_then(Value::as_f64) {
                layout.insert("length".into(), Value::from(super::bar::normalize_bar_length(length)));
            }
            if let Some(entries) = layout.get_mut("entries").and_then(Value::as_array_mut) {
                for entry in entries {
                    if let Some(entry) = entry.as_object_mut() {
                        if let Some(at) = entry.get("at").and_then(Value::as_f64) {
                            entry.insert("at".into(), Value::from(at.clamp(0.0, 1.0)));
                        }
                        if let Some(offset) = entry.get("offset").and_then(Value::as_i64) {
                            entry.insert(
                                "offset".into(),
                                Value::from(offset.clamp(0, i64::from(super::bar::MAX_OFFSET))),
                            );
                        }
                    }
                }
            }
        }
        let theme = object.get("theme").and_then(Value::as_str).unwrap_or("dark").trim().to_lowercase();
        if object.get("theme").is_some_and(|value| !value.is_string()) {
            warnings.push(Warning::InvalidField { path: "theme".into() });
        }
        let theme = if theme::theme_by_id(&theme).is_some_and(|t| !t.experimental || context.experimental_themes) {
            theme
        } else {
            "dark".into()
        };
        if object.get("theme").and_then(Value::as_str).is_some_and(|raw| raw.trim().to_lowercase() != theme) {
            warnings.push(Warning::InvalidField { path: "theme".into() });
        }
        object.insert("theme".into(), Value::String(theme.clone()));
        if object.get("follow_windows_theme").is_none_or(Value::is_null) {
            let follows = context.windows_dark.is_some_and(|dark| theme == theme::theme_for_windows(dark));
            object.insert("follow_windows_theme".into(), Value::Bool(follows));
        }
    }
    let (settings, parsed_warnings) = super::from_value(value);
    warnings.extend(parsed_warnings);
    ImportedSettings { settings, secrets, warnings }
}

fn broken() -> ImportedSettings {
    ImportedSettings {
        settings: Settings::default(),
        secrets: ImportedSecrets::default(),
        warnings: vec![Warning::BrokenDocument],
    }
}

fn is_secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    matches!(
        key.as_str(),
        "api_key"
            | "apikey"
            | "secret"
            | "password"
            | "token"
            | "access_token"
            | "refresh_token"
            | "client_secret"
            | "authorization"
    ) || key.ends_with("_api_key")
        || key.ends_with("_secret")
        || key.ends_with("_token")
}

pub(super) fn extract_secrets(value: &mut Value, warnings: &mut Vec<Warning>) -> ImportedSecrets {
    fn visit(value: &mut Value, path: &str, output: &mut ImportedSecrets, warnings: &mut Vec<Warning>) {
        match value {
            Value::Object(object) => {
                // Item keys are widget IDs (including "password"), not setting names.
                let item_ids = path == "items" || path.ends_with(".items");
                let keys: Vec<_> = object.keys().filter(|key| !item_ids && is_secret(key)).cloned().collect();
                for key in keys {
                    let key_path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
                    if let Some(value) = object.remove(&key) {
                        let text = value.as_str().map(str::to_owned);
                        if let Some(text) = text {
                            match (path, key.as_str()) {
                                ("", "gemini_api_key") => output.gemini_api_key = text,
                                ("", "openai_api_key") => output.openai_api_key = text,
                                ("", "claude_api_key") => output.claude_api_key = text,
                                _ => {
                                    output.additional.insert(key_path.clone(), text);
                                }
                            }
                        } else {
                            warnings.push(Warning::InvalidField { path: key_path.clone() });
                        }
                        warnings.push(Warning::SecretRemoved { path: key_path });
                    }
                }
                for (key, value) in object {
                    let path = if path.is_empty() { key.clone() } else { format!("{path}.{key}") };
                    visit(value, &path, output, warnings);
                }
            }
            Value::Array(values) => {
                for (index, value) in values.iter_mut().enumerate() {
                    visit(value, &format!("{path}[{index}]"), output, warnings);
                }
            }
            _ => {}
        }
    }
    let mut output = ImportedSecrets::default();
    visit(value, "", &mut output, warnings);
    output
}
