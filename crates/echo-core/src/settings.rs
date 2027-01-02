//! Pure settings model. No environment, file access, or atomic-write policy.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

mod decode;
use decode::{field, Decode};

macro_rules! model {
    ($name:ident { $($(#[$attr:meta])* $field:ident : $ty:ty = $default:expr),* $(,)? } $(, $validate:path)?) => {
        #[derive(Clone, Debug, PartialEq, Serialize)]
        pub struct $name {
            $($(#[$attr])* pub $field: $ty,)*
            /// Keys this version does not know (newer or older files), written back as they were.
            #[serde(flatten)]
            pub extra: BTreeMap<String, Value>,
        }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $default,)* extra: BTreeMap::new() } }
        }
        impl Decode for $name {
            const RECOVER_ELEMENTS: bool = true;
            fn decode(value: &Value, warnings: &mut Vec<Warning>, path: &str) -> Option<Self> {
                let object = value.as_object()?;
                let defaults = Self::default();
                let known = [$(stringify!($field).trim_start_matches("r#")),*];
                let extra = object
                    .iter()
                    .filter(|(key, _)| !known.contains(&key.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                Some(Self {
                    $($field: field(object, stringify!($field).trim_start_matches("r#"), defaults.$field, warnings, path),)*
                    extra,
                })
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let mut value = Value::deserialize(deserializer)?;
                // Credential-bearing extension maps must also be safe via serde directly.
                let _ = $crate::settings::import::extract_secrets(&mut value, &mut Vec::new());
                #[allow(unused_mut)]
                let mut result = Self::decode(&value, &mut Vec::new(), "").unwrap_or_default();
                $($validate(&mut result, &mut Vec::new());)?
                Ok(result)
            }
        }
    };
}

pub mod bar;
pub mod import;
mod model;
pub mod secrets;
pub mod theme;
pub use bar::{
    ensure_notifications_widget, groupable, known_widget, normalize_bar_layout, variants, BarBlock, BarEntry,
    BarLayout, BarZones, MAX_PAGE_BREAKS,
};
pub use model::Settings;
pub use secrets::SecretStore;

/// Diagnostics contain paths, never input values or parser error snippets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Warning {
    BrokenDocument,
    InvalidField { path: String },
    MigratedField { from: String, to: String },
    SecretRemoved { path: String },
}

impl Warning {
    /// The file owner should preserve the original bytes as `settings.broken.json`.
    /// I/O failures are handled by that owner, as this module only receives text.
    pub fn requires_broken_backup(&self) -> bool {
        matches!(self, Self::BrokenDocument)
    }
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).to_owned()).collect()
}

/// Unknown keys are kept in `extra`; invalid fields recover independently.
pub fn parse(json: &str) -> (Settings, Vec<Warning>) {
    match serde_json::from_str::<Value>(json) {
        Ok(value) if value.is_object() => from_value(value),
        _ => (Settings::default(), vec![Warning::BrokenDocument]),
    }
}

fn from_value(mut value: Value) -> (Settings, Vec<Warning>) {
    let mut warnings = Vec::new();
    let _ = import::extract_secrets(&mut value, &mut warnings);
    let mut settings = Settings::decode(&value, &mut warnings, "").unwrap_or_default();
    settings.validate(&mut warnings);
    (settings, warnings)
}

/// Encode a validated snapshot without writing files.
pub fn to_json(settings: &Settings) -> String {
    // Value converts non-finite caller-supplied floats to null for field fallback.
    let value = serde_json::to_value(settings).unwrap_or(Value::Null);
    let (normalized, _) = from_value(value);
    serde_json::to_string_pretty(&normalized).unwrap_or_else(|_| "{}".into()) + "\n"
}
