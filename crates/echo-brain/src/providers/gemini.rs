//! Google Gemini (generativelanguage REST). The key goes in the
//! `x-goog-api-key` header, never in the URL.

use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use super::call::{clean_base, start_stream, HttpCall, Secret};
use super::error::ProviderError;
use super::types::{ChatEvent, ChatRequest, ModelInfo, Part, Provider, Role};
use crate::http::{CancelToken, HttpClient, HttpConfig};
use crate::stream::Wire;

mod available;

pub const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
/// Recommended default: always the newest flash-lite.
pub const DEFAULT_MODEL: &str = "gemini-flash-lite-latest";
const MAX_MODEL_PAGES: usize = 20;
const PAGE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct GeminiProvider {
    base: String,
    key: Secret,
    http: HttpConfig,
}

impl GeminiProvider {
    pub fn new(api_key: &str) -> Self {
        Self::with_base(GEMINI_URL, api_key)
    }

    /// Waits this long for an answer to begin or go on, unless it already waits longer.
    pub fn waiting(mut self, secs: i32) -> Self {
        self.http.wait_at_least(secs);
        self
    }

    pub fn with_base(base_url: &str, api_key: &str) -> Self {
        Self { base: clean_base(base_url, GEMINI_URL), key: Secret::new(api_key), http: HttpConfig::streaming() }
    }

    fn headers(&self) -> Vec<(String, String)> {
        vec![("x-goog-api-key".into(), self.key.expose().to_string())]
    }

    pub fn build_call(&self, req: &ChatRequest) -> Result<HttpCall, ProviderError> {
        if self.key.is_empty() {
            return Err(ProviderError::Auth("Gemini API key cannot be empty".into()));
        }
        let model = req.model.trim().trim_start_matches("models/");
        let model = if model.is_empty() { DEFAULT_MODEL } else { model };
        // The id goes into the URL path.
        if !model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')) {
            return Err(ProviderError::BadRequest(format!("bad model id: {model}")));
        }
        let mut body = Map::new();
        if let Some(sys) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            body.insert("systemInstruction".into(), json!({"parts": [{"text": sys}]}));
        }
        let contents: Vec<Value> = req
            .messages
            .iter()
            .filter(|m| !m.parts.is_empty())
            .map(|m| {
                let role = if m.role == Role::User { "user" } else { "model" };
                json!({"role": role, "parts": m.parts.iter().map(part).collect::<Vec<_>>()})
            })
            .collect();
        body.insert("contents".into(), Value::Array(contents));
        if !req.tools.is_empty() {
            let decls: Vec<Value> = req.tools.iter().map(declaration).collect();
            body.insert("tools".into(), json!([{"functionDeclarations": decls}]));
        }
        let mut gen = Map::new();
        if let Some(t) = req.temperature {
            gen.insert("temperature".into(), json!((f64::from(t) * 1000.0).round() / 1000.0));
        }
        if let Some(n) = req.max_tokens {
            gen.insert("maxOutputTokens".into(), json!(n));
        }
        if !gen.is_empty() {
            body.insert("generationConfig".into(), Value::Object(gen));
        }
        Ok(HttpCall {
            url: format!("{}/models/{model}:streamGenerateContent?alt=sse", self.base),
            headers: self.headers(),
            body: Value::Object(body),
            wire: Wire::Gemini,
        })
    }
}

fn part(p: &Part) -> Value {
    match p {
        Part::Text(t) => json!({"text": t}),
        Part::Image { mime, data } | Part::Document { mime, data, .. } => {
            json!({"inlineData": {"mimeType": mime, "data": data}})
        }
        Part::ToolUse { name, arguments, .. } => json!({"functionCall": {"name": name, "args": arguments}}),
        Part::ToolResult { name, content, is_error, .. } => {
            // `response` must be an object.
            let response = match serde_json::from_str::<Value>(content) {
                Ok(v @ Value::Object(_)) => v,
                _ if *is_error => json!({"error": content}),
                _ => json!({"result": content}),
            };
            json!({"functionResponse": {"name": name, "response": response}})
        }
    }
}

/// A function declaration. Gemini takes an OpenAPI subset of JSON Schema:
/// `$schema` and `additionalProperties` are rejected, and an object without
/// properties is rejected too (so such a tool gets no `parameters`).
fn declaration(t: &super::types::ToolSpec) -> Value {
    let mut schema = t.json_schema.clone();
    strip_unsupported(&mut schema);
    let empty = schema["properties"].as_object().is_none_or(Map::is_empty);
    let mut d = json!({"name": t.name, "description": t.description});
    if !empty {
        d["parameters"] = schema;
    }
    d
}

fn strip_unsupported(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.remove("$schema");
            m.remove("additionalProperties");
            // Gemini rejects `required: []`.
            if m.get("required").and_then(Value::as_array).is_some_and(Vec::is_empty) {
                m.remove("required");
            }
            for child in m.values_mut() {
                strip_unsupported(child);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip_unsupported),
        _ => {}
    }
}

impl Provider for GeminiProvider {
    fn id(&self) -> &str {
        "gemini"
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        start_stream(self.id(), &self.http, self.build_call(req), cancel)
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.fetch_models(PAGE_TIMEOUT * MAX_MODEL_PAGES as u32)
    }

    fn available_models(&self, refresh: bool) -> Result<Vec<ModelInfo>, ProviderError> {
        self.check_models(refresh, "", &mut |_| {})
    }

    fn available_models_live(
        &self,
        refresh: bool,
        current: &str,
        partial: &mut dyn FnMut(Vec<ModelInfo>),
    ) -> Result<Vec<ModelInfo>, ProviderError> {
        self.check_models(refresh, current, partial)
    }
}

impl GeminiProvider {
    /// Chat-capable models, flash-lite first (port of `GeminiModelService`), within `limit`.
    fn fetch_models(&self, limit: Duration) -> Result<Vec<ModelInfo>, ProviderError> {
        if self.key.is_empty() {
            return Err(ProviderError::Auth("Enter the Gemini API key first".into()));
        }
        let started = Instant::now();
        let headers = self.headers();
        let hdrs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let mut models = Vec::new();
        let mut token = String::new();
        let mut seen: Vec<String> = Vec::new();
        for _ in 0..MAX_MODEL_PAGES {
            let url = if token.is_empty() {
                format!("{}/models", self.base)
            } else {
                format!("{}/models?pageToken={}", self.base, urlencode(&token))
            };
            let left = limit.saturating_sub(started.elapsed()).min(PAGE_TIMEOUT);
            if left.is_zero() {
                return Err(ProviderError::Timeout);
            }
            let client = HttpClient::new(&HttpConfig { total_timeout: Some(left), ..self.http.clone() });
            let v: Value = client.get_json(&url, &hdrs).map_err(|e| ProviderError::from_http(&e))?;
            models.extend(parse_models_page(&v));
            let next = v["nextPageToken"].as_str().unwrap_or_default().trim().to_string();
            if next.is_empty() || seen.contains(&next) {
                break;
            }
            seen.push(next.clone());
            token = next;
        }
        sort_models(&mut models);
        Ok(models)
    }
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// One page of `models.list`: only models that can `generateContent` and act
/// as a text assistant.
pub fn parse_models_page(v: &Value) -> Vec<ModelInfo> {
    v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| {
            m["supportedGenerationMethods"].as_array().is_some_and(|a| a.iter().any(|x| x == "generateContent"))
        })
        .filter_map(|m| {
            let id = m["name"].as_str()?.trim().trim_start_matches("models/").to_string();
            if id.is_empty() || !is_chat_model_id(&id) {
                return None;
            }
            let display = m["displayName"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&id).to_string();
            Some(ModelInfo {
                id,
                display_name: display,
                input_token_limit: m["inputTokenLimit"].as_u64(),
                output_token_limit: m["outputTokenLimit"].as_u64(),
            })
        })
        .collect()
}

/// Name fragments of models that list `generateContent` but are no text
/// assistant (speech, image, live, embeddings, Gemma without system prompt...).
const NON_CHAT: [&str; 11] =
    ["tts", "image", "imagen", "live", "audio", "embed", "robotics", "computer-use", "aqa", "veo", "gemma"];

pub fn is_chat_model_id(id: &str) -> bool {
    let l = id.to_lowercase();
    !NON_CHAT.iter().any(|m| l.contains(m))
}

fn rank(id: &str) -> u8 {
    let l = id.to_lowercase();
    if l == DEFAULT_MODEL {
        0
    } else if l.contains("flash-lite") {
        1
    } else if l.contains("flash") {
        2
    } else {
        3
    }
}

pub fn sort_models(models: &mut [ModelInfo]) {
    models.sort_by(|a, b| {
        rank(&a.id)
            .cmp(&rank(&b.id))
            .then_with(|| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });
}
