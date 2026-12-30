use std::sync::mpsc::Receiver;

use serde_json::{json, Map, Value};

use super::call::collect;
use super::error::ProviderError;
use crate::http::CancelToken;
use crate::stream::{StreamEvent, Usage};

/// What a stream yields. Same type as the transport's, so nothing is translated twice.
pub type ChatEvent = StreamEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    /// `data` is base64 (no `data:` prefix).
    Image {
        mime: String,
        data: String,
    },
    /// PDF and similar. `data` is base64.
    Document {
        mime: String,
        name: String,
        data: String,
    },
    /// A tool call the assistant made earlier (history of a tool loop).
    ToolUse {
        id: String,
        name: String,
        arguments: Value,
    },
    /// The answer to a tool call; goes in a `User` message. `name` is needed
    /// by Gemini and Ollama, which match results by name.
    ToolResult {
        id: String,
        name: String,
        content: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub role: Role,
    pub parts: Vec<Part>,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Self {
        Self { role: Role::User, parts: vec![Part::Text(text.into())] }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self { role: Role::Assistant, parts: vec![Part::Text(text.into())] }
    }

    /// The text parts joined with newlines.
    pub fn text(&self) -> String {
        let texts: Vec<&str> = self
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        texts.join("\n")
    }

    pub(crate) fn only_text(&self) -> bool {
        self.parts.iter().all(|p| matches!(p, Part::Text(_)))
    }
}

/// A function the model may call. `json_schema` is the JSON Schema of the
/// arguments (`{"type":"object","properties":{..},"required":[..]}`).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub json_schema: Value,
}

impl ToolSpec {
    /// Port of Go `buildJSONSchemaProperties`: `params` maps a parameter name
    /// to a type word (`int|integer`, `number|float|double`, `bool|boolean`,
    /// anything else is a string). A trailing `?` marks it optional.
    /// Parameters are sorted by their raw name, like the Go code did.
    pub fn from_params(name: &str, description: &str, params: &[(&str, &str)]) -> Self {
        let mut sorted: Vec<&(&str, &str)> = params.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        let mut props = Map::new();
        let mut required = Vec::new();
        for (raw, ty) in sorted {
            let optional = raw.ends_with('?');
            let clean = raw.trim_end_matches('?');
            let desc = if clean == "date" {
                "Дата або день для прогнозу (today, tomorrow або YYYY-MM-DD)"
            } else {
                clean
            };
            props.insert(clean.to_string(), json!({"type": json_type(ty), "description": desc}));
            if !optional {
                required.push(Value::String(clean.to_string()));
            }
        }
        Self {
            name: name.to_string(),
            description: description.to_string(),
            json_schema: json!({"type": "object", "properties": props, "required": required}),
        }
    }
}

fn json_type(t: &str) -> &'static str {
    match t.trim().to_lowercase().as_str() {
        "int" | "integer" => "integer",
        "number" | "float" | "double" => "number",
        "bool" | "boolean" => "boolean",
        _ => "string",
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatRequest {
    pub model: String,
    pub system: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    /// Extra top-level fields for OpenAI-compatible bodies (for example
    /// llama.cpp's `repeat_penalty`). Ignored by the other providers.
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: String,
    pub input_token_limit: Option<u64>,
    pub output_token_limit: Option<u64>,
}

impl ModelInfo {
    pub fn new(id: impl Into<String>) -> Self {
        let id = id.into();
        Self { display_name: id.clone(), id, input_token_limit: None, output_token_limit: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// Empty when the provider has no call ids (Gemini, Ollama).
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

/// A whole answer, assembled from the stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Response {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Option<Usage>,
}

pub trait Provider: Send + Sync {
    fn id(&self) -> &str;

    /// Start the request on a worker thread. Exactly one terminal event
    /// (`Done` or `Error`) ends the stream; dropping the receiver or firing
    /// `cancel` stops the worker.
    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent>;

    /// Blocking whole answer (the stream, collected).
    fn complete(&self, req: &ChatRequest, cancel: CancelToken) -> Result<Response, ProviderError> {
        collect(&self.stream(req, cancel))
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError>;

    /// The models worth offering in a menu. A provider may spend quota to find out, so call it
    /// only when the user asks; `refresh` drops what was found before.
    fn available_models(&self, _refresh: bool) -> Result<Vec<ModelInfo>, ProviderError> {
        self.list_models()
    }

    /// [`Provider::available_models`], but `partial` hears of the models known to work while the
    /// rest are checked; `current` is among them until it fails.
    fn available_models_live(
        &self,
        refresh: bool,
        _current: &str,
        _partial: &mut dyn FnMut(Vec<ModelInfo>),
    ) -> Result<Vec<ModelInfo>, ProviderError> {
        self.available_models(refresh)
    }
}

/// `data:<mime>;base64,<data>`
pub(crate) fn data_url(mime: &str, data: &str) -> String {
    format!("data:{mime};base64,{data}")
}
