//! OpenAI Chat Completions and Responses, plus every OpenAI-compatible
//! server (DeepSeek, LM Studio, llama.cpp, ...).

use std::sync::mpsc::Receiver;

use serde_json::{json, Map, Value};

use super::call::{clean_base, start_stream, HttpCall, Secret};
use super::error::ProviderError;
use super::types::{data_url, ChatEvent, ChatRequest, Message, ModelInfo, Part, Provider, Role, ToolSpec};
use crate::http::{CancelToken, HttpClient, HttpConfig};
use crate::stream::Wire;

pub const OPENAI_URL: &str = "https://api.openai.com/v1";
pub const DEEPSEEK_URL: &str = "https://api.deepseek.com/v1";
pub const LM_STUDIO_URL: &str = "http://localhost:1234/v1";

/// Base URL + headers + default model of a hosted OpenAI-compatible service
/// (port of the frontend `openaiPresets.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub base_url: &'static str,
    pub default_model: &'static str,
    /// Extra static headers (none of the current presets needs any).
    pub headers: &'static [(&'static str, &'static str)],
}

pub const PRESETS: [Preset; 2] = [
    Preset { id: "openai", label: "OpenAI", base_url: OPENAI_URL, default_model: "gpt-4o-mini", headers: &[] },
    Preset { id: "deepseek", label: "DeepSeek", base_url: DEEPSEEK_URL, default_model: "deepseek-chat", headers: &[] },
];

/// Port of `presetForURL`: which preset a base URL belongs to (by host).
pub fn preset_for_url(url: &str) -> Option<&'static Preset> {
    let u = url.to_lowercase();
    PRESETS.iter().find(|p| u.contains(host_of(p.base_url)))
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiApi {
    ChatCompletions,
    Responses,
}

#[derive(Debug, Clone)]
pub struct OpenAiConfig {
    pub id: String,
    pub base_url: String,
    pub api_key: Secret,
    pub headers: Vec<(String, String)>,
    pub api: OpenAiApi,
    pub http: HttpConfig,
    /// Ask for `usage` in the last stream chunk.
    pub stream_usage: bool,
    /// Try the several model-list URLs LM Studio and friends serve and accept
    /// any list shape (port of `CheckLMStudioStatus`).
    pub lenient_model_list: bool,
}

impl OpenAiConfig {
    pub fn from_preset(p: &Preset, api_key: &str) -> Self {
        Self {
            id: p.id.to_string(),
            base_url: p.base_url.to_string(),
            api_key: Secret::new(api_key),
            headers: p.headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            api: OpenAiApi::ChatCompletions,
            http: HttpConfig::streaming(),
            stream_usage: true,
            lenient_model_list: false,
        }
    }

    /// Any other OpenAI-compatible endpoint; the key may be empty.
    pub fn custom(id: &str, base_url: &str, api_key: &str) -> Self {
        Self {
            id: id.to_string(),
            base_url: base_url.to_string(),
            api_key: Secret::new(api_key),
            headers: Vec::new(),
            api: OpenAiApi::ChatCompletions,
            http: HttpConfig::streaming(),
            stream_usage: true,
            lenient_model_list: false,
        }
    }

    /// LM Studio: local, no key, long idle limit (the model may be loading).
    pub fn lm_studio(endpoint: &str) -> Self {
        let mut c = Self::custom("lmstudio", &clean_base(endpoint, LM_STUDIO_URL), "");
        c.http.idle_timeout = std::time::Duration::from_secs(300);
        c.lenient_model_list = true;
        c
    }
}

pub struct OpenAiProvider {
    cfg: OpenAiConfig,
    base: String,
}

impl OpenAiProvider {
    pub fn new(cfg: OpenAiConfig) -> Self {
        let base = clean_base(&cfg.base_url, OPENAI_URL);
        Self { cfg, base }
    }

    /// Waits this long for an answer to begin or go on, unless it already waits longer.
    pub fn waiting(mut self, secs: i32) -> Self {
        self.cfg.http.wait_at_least(secs);
        self
    }

    pub fn openai(api_key: &str) -> Self {
        Self::new(OpenAiConfig::from_preset(&PRESETS[0], api_key))
    }

    pub fn deepseek(api_key: &str) -> Self {
        Self::new(OpenAiConfig::from_preset(&PRESETS[1], api_key))
    }

    pub fn lm_studio(endpoint: &str) -> Self {
        Self::new(OpenAiConfig::lm_studio(endpoint))
    }

    fn official(&self) -> bool {
        self.base.starts_with(OPENAI_URL)
    }

    fn headers(&self) -> Vec<(String, String)> {
        let mut h = self.cfg.headers.clone();
        if !self.cfg.api_key.is_empty() {
            h.push(("Authorization".into(), format!("Bearer {}", self.cfg.api_key.expose())));
        }
        h
    }

    /// The request as it will go on the wire.
    pub fn build_call(&self, req: &ChatRequest) -> Result<HttpCall, ProviderError> {
        if req.model.trim().is_empty() {
            return Err(ProviderError::BadRequest("model is not set".into()));
        }
        let mut headers = self.headers();
        headers.push(("Accept".into(), "text/event-stream".into()));
        Ok(match self.cfg.api {
            OpenAiApi::ChatCompletions => HttpCall {
                url: format!("{}/chat/completions", self.base),
                headers,
                body: self.chat_body(req),
                wire: Wire::OpenAiChat,
            },
            OpenAiApi::Responses => HttpCall {
                url: format!("{}/responses", self.base),
                headers,
                body: responses_body(req, &ResponsesOptions { sampling: true, namespace: None }),
                wire: Wire::OpenAiResponses,
            },
        })
    }

    fn chat_body(&self, req: &ChatRequest) -> Value {
        let mut messages = Vec::new();
        if let Some(sys) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            messages.push(json!({"role": "system", "content": sys}));
        }
        for m in &req.messages {
            chat_messages(m, &mut messages);
        }
        let mut body = Map::new();
        body.insert("model".into(), json!(req.model));
        body.insert("messages".into(), Value::Array(messages));
        body.insert("stream".into(), json!(true));
        if self.cfg.stream_usage {
            body.insert("stream_options".into(), json!({"include_usage": true}));
        }
        if !req.tools.is_empty() {
            body.insert("tools".into(), Value::Array(req.tools.iter().map(chat_tool).collect()));
        }
        // Reasoning models reject a temperature.
        if let Some(t) = req.temperature.filter(|_| !(self.official() && is_reasoning_model(&req.model))) {
            body.insert("temperature".into(), json!(round(t)));
        }
        if let Some(n) = req.max_tokens {
            // OpenAI deprecated `max_tokens`; compatible servers still want it.
            let key = if self.official() { "max_completion_tokens" } else { "max_tokens" };
            body.insert(key.into(), json!(n));
        }
        for (k, v) in &req.extra {
            body.insert(k.clone(), v.clone());
        }
        Value::Object(body)
    }
}

fn round(t: f32) -> f64 {
    (f64::from(t) * 1000.0).round() / 1000.0
}

fn is_reasoning_model(model: &str) -> bool {
    let m = model.to_lowercase();
    ["o1", "o3", "o4", "gpt-5"].iter().any(|p| m.starts_with(p))
}

fn chat_tool(t: &ToolSpec) -> Value {
    json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.json_schema}})
}

fn chat_messages(m: &Message, out: &mut Vec<Value>) {
    match m.role {
        Role::User => {
            // Tool answers must directly follow the assistant's tool calls.
            for p in &m.parts {
                if let Part::ToolResult { id, content, .. } = p {
                    out.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
                }
            }
            let rest: Vec<&Part> = m.parts.iter().filter(|p| !matches!(p, Part::ToolResult { .. })).collect();
            if rest.is_empty() {
                return;
            }
            if rest.iter().all(|p| matches!(p, Part::Text(_))) {
                let text: Vec<&str> =
                    rest.iter().filter_map(|p| if let Part::Text(t) = p { Some(t.as_str()) } else { None }).collect();
                out.push(json!({"role": "user", "content": text.join("\n")}));
                return;
            }
            let parts: Vec<Value> = rest
                .iter()
                .filter_map(|p| match p {
                    Part::Text(t) => Some(json!({"type": "text", "text": t})),
                    Part::Image { mime, data } => {
                        Some(json!({"type": "image_url", "image_url": {"url": data_url(mime, data)}}))
                    }
                    Part::Document { mime, name, data } => {
                        Some(json!({"type": "file", "file": {"filename": name, "file_data": data_url(mime, data)}}))
                    }
                    _ => None,
                })
                .collect();
            out.push(json!({"role": "user", "content": parts}));
        }
        Role::Assistant => {
            let text = m.text();
            let calls: Vec<Value> = m
                .parts
                .iter()
                .filter_map(|p| match p {
                    Part::ToolUse { id, name, arguments } => Some(json!({
                        "id": id, "type": "function",
                        "function": {"name": name, "arguments": arguments.to_string()}
                    })),
                    _ => None,
                })
                .collect();
            let mut msg = Map::new();
            msg.insert("role".into(), json!("assistant"));
            msg.insert("content".into(), if text.is_empty() && !calls.is_empty() { Value::Null } else { json!(text) });
            if !calls.is_empty() {
                msg.insert("tool_calls".into(), Value::Array(calls));
            }
            out.push(Value::Object(msg));
        }
    }
}

/// How the Responses body differs between api.openai.com and the ChatGPT
/// sign-in backend.
pub(crate) struct ResponsesOptions<'a> {
    /// Send temperature / max_output_tokens (the sign-in backend rejects them).
    pub sampling: bool,
    /// Wrap the tools in a `namespace` tool with this name.
    pub namespace: Option<(&'a str, &'a str)>,
}

/// Responses API body (also used by the ChatGPT sign-in provider).
pub(crate) fn responses_body(req: &ChatRequest, o: &ResponsesOptions<'_>) -> Value {
    let mut input = Vec::new();
    for m in &req.messages {
        match m.role {
            Role::User => {
                for p in &m.parts {
                    if let Part::ToolResult { id, content, .. } = p {
                        input.push(json!({"type": "function_call_output", "call_id": id, "output": content}));
                    }
                }
                let rest: Vec<&Part> = m.parts.iter().filter(|p| !matches!(p, Part::ToolResult { .. })).collect();
                if rest.is_empty() {
                    continue;
                }
                if m.only_text() {
                    input.push(json!({"role": "user", "content": m.text()}));
                    continue;
                }
                let parts: Vec<Value> = rest
                    .iter()
                    .filter_map(|p| match p {
                        Part::Text(t) => Some(json!({"type": "input_text", "text": t})),
                        Part::Image { mime, data } => {
                            Some(json!({"type": "input_image", "image_url": data_url(mime, data)}))
                        }
                        Part::Document { mime, name, data } => {
                            Some(json!({"type": "input_file", "filename": name, "file_data": data_url(mime, data)}))
                        }
                        _ => None,
                    })
                    .collect();
                input.push(json!({"role": "user", "content": parts}));
            }
            Role::Assistant => {
                let text = m.text();
                if !text.is_empty() {
                    input.push(json!({"role": "assistant", "content": text}));
                }
                for p in &m.parts {
                    if let Part::ToolUse { id, name, arguments } = p {
                        input.push(json!({"type": "function_call", "call_id": id, "name": name, "arguments": arguments.to_string()}));
                    }
                }
            }
        }
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(req.model));
    if let Some(sys) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
        body.insert("instructions".into(), json!(sys));
    }
    body.insert("input".into(), Value::Array(input));
    body.insert("store".into(), json!(false));
    body.insert("stream".into(), json!(true));
    if !req.tools.is_empty() {
        let funcs: Vec<Value> = req
            .tools
            .iter()
            .map(|t| json!({"type": "function", "name": t.name, "description": t.description, "parameters": t.json_schema}))
            .collect();
        let tools = match o.namespace {
            Some((name, description)) => {
                json!([{"type": "namespace", "name": name, "description": description, "tools": funcs}])
            }
            None => Value::Array(funcs),
        };
        body.insert("tools".into(), tools);
    }
    if o.sampling {
        if let Some(t) = req.temperature.filter(|_| !is_reasoning_model(&req.model)) {
            body.insert("temperature".into(), json!(round(t)));
        }
        if let Some(n) = req.max_tokens {
            body.insert("max_output_tokens".into(), json!(n));
        }
    }
    Value::Object(body)
}

impl Provider for OpenAiProvider {
    fn id(&self) -> &str {
        &self.cfg.id
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        start_stream(self.id(), &self.cfg.http, self.build_call(req), cancel)
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let official = self.official();
        if official && self.cfg.api_key.is_empty() {
            return Err(ProviderError::Auth("API key is missing".into()));
        }
        let http = HttpConfig { total_timeout: Some(std::time::Duration::from_secs(10)), ..self.cfg.http.clone() };
        let client = HttpClient::new(&http);
        let headers = self.headers();
        let hdrs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let urls =
            if self.cfg.lenient_model_list { lenient_urls(&self.base) } else { vec![format!("{}/models", self.base)] };
        let mut last = ProviderError::Network("no model list URL".into());
        for url in urls {
            match client.get_json::<Value>(&url, &hdrs) {
                Ok(v) => return Ok(parse_models(&v, official, self.cfg.lenient_model_list)),
                Err(e) => last = ProviderError::from_http(&e),
            }
        }
        Err(last)
    }
}

/// Port of the URL order in `CheckLMStudioStatus`.
fn lenient_urls(base: &str) -> Vec<String> {
    match base.strip_suffix("/v1") {
        Some(root) => vec![format!("{base}/models"), format!("{root}/api/v0/models"), format!("{root}/models")],
        None => vec![format!("{base}/v1/models"), format!("{base}/models"), format!("{base}/api/v0/models")],
    }
}

/// `data[].id`, sorted. On the official API non-chat models are dropped
/// (port of `listOpenAIModels`). `lenient` also takes `models[]`, a bare
/// array and `name`/`model` as the id (port of `parseModelsList`).
pub fn parse_models(v: &Value, official: bool, lenient: bool) -> Vec<ModelInfo> {
    let mut ids: Vec<String> = Vec::new();
    let mut push = |id: &str| {
        let id = id.trim();
        if !id.is_empty() && !ids.iter().any(|x| x == id) {
            ids.push(id.to_string());
        }
    };
    let pick = |item: &Value| -> Option<String> {
        let keys: &[&str] = if lenient { &["id", "name", "model"] } else { &["id"] };
        keys.iter().find_map(|k| item[*k].as_str().filter(|s| !s.is_empty()).map(str::to_string))
    };
    let lists: Vec<&Value> = if lenient { vec![&v["data"], &v["models"], v] } else { vec![&v["data"]] };
    for list in lists {
        for item in list.as_array().into_iter().flatten() {
            if let Some(id) = pick(item) {
                push(&id);
            }
        }
    }
    if official {
        ids.retain(|id| is_chat_model_id(id));
    }
    if !lenient {
        ids.sort();
    }
    ids.into_iter().map(ModelInfo::new).collect()
}

/// Port of `isOpenAIChatModelID`.
pub fn is_chat_model_id(id: &str) -> bool {
    let id = id.to_lowercase();
    const BAD: [&str; 13] = [
        "embedding",
        "whisper",
        "tts",
        "dall-e",
        "moderation",
        "realtime",
        "audio",
        "transcribe",
        "image",
        "davinci",
        "babbage",
        "search",
        "instruct",
    ];
    if BAD.iter().any(|b| id.contains(b)) {
        return false;
    }
    ["gpt-", "chatgpt-", "o1", "o3", "o4"].iter().any(|g| id.starts_with(g))
}
