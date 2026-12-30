//! Go-compatible chat documents and a caller-backed store. No filesystem access.

pub mod attach;
pub mod export;
pub mod feed;
mod history;
pub mod panels;
pub mod prompts;
pub mod screen_tab;
mod store;
pub mod stream;
pub mod suggest;
pub mod window;
pub use history::*;
pub use store::*;

use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileAttachment {
    pub name: String,
    pub path: String,
    pub size: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub mime_type: String,
}

/// Roles remain strings so imported tool/system and future roles survive intact.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatMessage {
    pub id: String,
    pub role: String,
    pub content: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "is_false")]
    pub is_voice: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<FileAttachment>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub widget_type: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub widget_data: BTreeMap<String, serde_json::Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fallback_notice: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub answered_by: String,
    pub created_at: String,
    /// Preserve tool results and fields introduced by newer Go versions.
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatSession {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub recording_id: String,
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "is_false")]
    pub manual_title: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub favorite: bool,
    pub created_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "messages_or_empty")]
    pub messages: Vec<ChatMessage>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

fn messages_or_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<ChatMessage>, D::Error> {
    Ok(Option::<Vec<ChatMessage>>::deserialize(d)?.unwrap_or_default())
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatSessionHeader {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub recording_id: String,
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "is_false")]
    pub favorite: bool,
    pub updated_at: String,
    pub msg_count: usize,
}

pub fn heuristic_title(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let chars: Vec<_> = line.chars().collect();
    if chars.is_empty() {
        return tr("New chat").into();
    }
    if chars.len() <= 48 {
        return line;
    }
    let cut = chars[..=47].iter().rposition(|c| *c == ' ').filter(|i| *i > 0).unwrap_or(47);
    format!("{}…", chars[..cut].iter().collect::<String>().trim())
}
