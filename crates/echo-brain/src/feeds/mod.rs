//! Caller-scheduled widget feeds. Times are Unix seconds supplied by the caller.
pub mod cache;
pub mod currency;
pub mod ical;
pub mod input;
pub mod news;
pub mod rates;
pub mod shared;
pub mod system;
pub mod weather;

use crate::http::HttpError;
use serde::de::DeserializeOwned;

pub type Result<T> = std::result::Result<T, HttpError>;
pub(crate) fn invalid(message: &str) -> HttpError {
    HttpError::Protocol(message.into())
}
pub(crate) fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|e| invalid(&e.to_string()))
}
pub(crate) fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
pub(crate) fn pick<'a>(lang: &str, en: &'a str, uk: &'a str) -> &'a str {
    if language(lang) == "uk" {
        uk
    } else {
        en
    }
}

/// Matches the Go widget language aliases; English is the default.
pub fn language(lang: &str) -> &'static str {
    let lang = lang.trim().to_lowercase();
    if lang.starts_with("uk") || ["ua", "ukrainian", "українська"].contains(&lang.as_str()) {
        "uk"
    } else {
        "en"
    }
}
