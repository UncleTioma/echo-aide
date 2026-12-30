//! Anthropic Messages API (API key).

use std::sync::mpsc::Receiver;

use serde_json::{json, Map, Value};

use super::call::{clean_base, start_stream, HttpCall, Secret};
use super::error::ProviderError;
use super::types::{ChatEvent, ChatRequest, Message, ModelInfo, Part, Provider, Role};
use crate::http::{CancelToken, HttpClient, HttpConfig};
use crate::stream::Wire;

pub const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1";
const VERSION: &str = "2023-06-01";
/// `max_tokens` is mandatory in this API.
const DEFAULT_MAX_TOKENS: u32 = 4096;

pub struct AnthropicProvider {
    base: String,
    key: Secret,
    http: HttpConfig,
}

impl AnthropicProvider {
    pub fn new(api_key: &str) -> Self {
        Self::with_base(ANTHROPIC_URL, api_key)
    }

    /// Waits this long for an answer to begin or go on, unless it already waits longer.
    pub fn waiting(mut self, secs: i32) -> Self {
        self.http.wait_at_least(secs);
        self
    }

    /// For a proxy or a test server.
    pub fn with_base(base_url: &str, api_key: &str) -> Self {
        Self { base: clean_base(base_url, ANTHROPIC_URL), key: Secret::new(api_key), http: HttpConfig::streaming() }
    }

    fn headers(&self) -> Vec<(String, String)> {
        vec![("x-api-key".into(), self.key.expose().to_string()), ("anthropic-version".into(), VERSION.into())]
    }

    pub fn build_call(&self, req: &ChatRequest) -> Result<HttpCall, ProviderError> {
        if self.key.is_empty() {
            return Err(ProviderError::Auth("Anthropic API key is empty".into()));
        }
        if req.model.trim().is_empty() {
            return Err(ProviderError::BadRequest("model is not set".into()));
        }
        let mut body = Map::new();
        body.insert("model".into(), json!(req.model));
        body.insert("max_tokens".into(), json!(req.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS)));
        if let Some(sys) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            body.insert("system".into(), json!(sys));
        }
        let messages: Vec<Value> = req.messages.iter().filter_map(message).collect();
        body.insert("messages".into(), Value::Array(messages));
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| json!({"name": t.name, "description": t.description, "input_schema": t.json_schema}))
                .collect();
            body.insert("tools".into(), Value::Array(tools));
        }
        if let Some(t) = req.temperature {
            body.insert("temperature".into(), json!((f64::from(t) * 1000.0).round() / 1000.0));
        }
        body.insert("stream".into(), json!(true));
        let mut headers = self.headers();
        headers.push(("Accept".into(), "text/event-stream".into()));
        Ok(HttpCall {
            url: format!("{}/messages", self.base),
            headers,
            body: Value::Object(body),
            wire: Wire::Anthropic,
        })
    }
}

fn message(m: &Message) -> Option<Value> {
    if m.parts.is_empty() {
        return None;
    }
    let role = if m.role == Role::User { "user" } else { "assistant" };
    // A lone text part stays a plain string, like the Go client sent it.
    if let [Part::Text(t)] = m.parts.as_slice() {
        return Some(json!({"role": role, "content": t}));
    }
    let blocks: Vec<Value> = m
        .parts
        .iter()
        .map(|p| match p {
            Part::Text(t) => json!({"type": "text", "text": t}),
            Part::Image { mime, data } => {
                json!({"type": "image", "source": {"type": "base64", "media_type": mime, "data": data}})
            }
            Part::Document { mime, data, .. } => {
                json!({"type": "document", "source": {"type": "base64", "media_type": mime, "data": data}})
            }
            Part::ToolUse { id, name, arguments } => {
                json!({"type": "tool_use", "id": id, "name": name, "input": arguments})
            }
            Part::ToolResult { id, content, is_error, .. } => {
                let mut b = json!({"type": "tool_result", "tool_use_id": id, "content": content});
                if *is_error {
                    b["is_error"] = json!(true);
                }
                b
            }
        })
        .collect();
    Some(json!({"role": role, "content": blocks}))
}

impl Provider for AnthropicProvider {
    fn id(&self) -> &str {
        "claude"
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        start_stream(self.id(), &self.http, self.build_call(req), cancel)
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        if self.key.is_empty() {
            return Err(ProviderError::Auth("API key is missing".into()));
        }
        let http = HttpConfig { total_timeout: Some(std::time::Duration::from_secs(10)), ..self.http.clone() };
        let client = HttpClient::new(&http);
        let headers = self.headers();
        let hdrs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let v: Value = client
            .get_json(&format!("{}/models?limit=100", self.base), &hdrs)
            .map_err(|e| ProviderError::from_http(&e))?;
        Ok(parse_models(&v))
    }
}

/// `{"data":[{"id":"claude-..","display_name":".."}]}`
pub fn parse_models(v: &Value) -> Vec<ModelInfo> {
    v["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m["id"].as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let mut info = ModelInfo::new(id);
            if let Some(n) = m["display_name"].as_str().filter(|n| !n.is_empty()) {
                info.display_name = n.to_string();
            }
            Some(info)
        })
        .collect()
}
