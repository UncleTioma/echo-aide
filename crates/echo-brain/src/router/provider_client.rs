use crate::http::CancelToken;
use crate::llama::LOCAL_MODEL_ID;
use crate::providers::{ChatRequest, Message, Part, Provider, ProviderError, Role, ToolSpec};
use crate::router::prompts::{clean_generated_title, current_prompt_date_utc, no_tools_instruction, system_instruction, title_prompt};
use crate::router::tools::{build_tool_specs, select_tools};
use crate::router::{BrainResponse, LlmClient, RawAttachment};
use echo_core::chat::{provider_history_limits, trim_chat_history, ChatMessage, HistoryLimits};
use echo_core::commands::CommandsConfig;
use echo_core::i18n::Language;
use serde_json::{json, Map, Value};
use std::sync::{Arc, RwLock};

pub type ProviderFactory = Arc<dyn Fn() -> Arc<dyn Provider> + Send + Sync>;
pub type DateGetter = Arc<dyn Fn() -> String + Send + Sync>;

pub struct ProviderClient {
    factory: ProviderFactory,
    provider_id: String,
    model: String,
    commands: RwLock<Option<CommandsConfig>>,
    history_limits: HistoryLimits,
    temperature: Option<f32>,
    max_tokens: Option<u32>,
    extra: Map<String, Value>,
    append_no_tools_hint: bool,
    now_fn: DateGetter,
}

impl ProviderClient {
    pub fn new(provider: Arc<dyn Provider>, model: impl Into<String>) -> Self {
        let provider_id = provider.id().to_string();
        let history_limits = provider_history_limits(&provider_id, 0);
        Self {
            factory: Arc::new(move || provider.clone()),
            provider_id,
            model: model.into(),
            commands: RwLock::new(None),
            history_limits,
            temperature: Some(0.2),
            max_tokens: None,
            extra: Map::new(),
            append_no_tools_hint: false,
            now_fn: Arc::new(current_prompt_date_utc),
        }
    }

    pub fn from_factory(provider_id: impl Into<String>, model: impl Into<String>, factory: ProviderFactory) -> Self {
        let provider_id = provider_id.into();
        let history_limits = provider_history_limits(&provider_id, 0);
        Self {
            factory,
            provider_id,
            model: model.into(),
            commands: RwLock::new(None),
            history_limits,
            temperature: Some(0.2),
            max_tokens: None,
            extra: Map::new(),
            append_no_tools_hint: false,
            now_fn: Arc::new(current_prompt_date_utc),
        }
    }

    pub fn local_builtin(factory: ProviderFactory) -> Self {
        let mut extra = Map::new();
        extra.insert("repeat_penalty".into(), json!(1.15));
        Self {
            factory,
            provider_id: "local".into(),
            model: LOCAL_MODEL_ID.into(),
            commands: RwLock::new(None),
            history_limits: provider_history_limits("local", 0),
            temperature: Some(0.2),
            max_tokens: Some(400),
            extra,
            append_no_tools_hint: true,
            now_fn: Arc::new(current_prompt_date_utc),
        }
    }

    pub fn with_commands(self, cfg: CommandsConfig) -> Self {
        *self.commands.write().unwrap_or_else(|e| e.into_inner()) = Some(cfg);
        self
    }

    pub fn with_history_limit(mut self, limit: i32) -> Self {
        self.history_limits = provider_history_limits(&self.provider_id, limit);
        self
    }

    pub fn with_temperature(mut self, temperature: Option<f32>) -> Self {
        self.temperature = temperature;
        self
    }

    pub fn with_max_tokens(mut self, max_tokens: Option<u32>) -> Self {
        self.max_tokens = max_tokens;
        self
    }

    pub fn with_no_tools_hint(mut self, enabled: bool) -> Self {
        self.append_no_tools_hint = enabled;
        self
    }

    pub fn with_date_getter(mut self, now_fn: DateGetter) -> Self {
        self.now_fn = now_fn;
        self
    }

    fn selected_tools(&self, hints: &[String], lang: Language) -> Vec<ToolSpec> {
        let guard = self.commands.read().unwrap_or_else(|e| e.into_inner());
        let Some(cfg) = guard.as_ref() else {
            return Vec::new();
        };
        let all = build_tool_specs(cfg, lang);
        select_tools(&all, hints)
    }
}

impl LlmClient for ProviderClient {
    fn generate(
        &self,
        prompt: &str,
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        self.generate_with_attachments(&[], prompt, &[], hints, lang, cancel)
    }

    fn generate_with_history(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        self.generate_with_attachments(history, prompt, &[], hints, lang, cancel)
    }

    fn generate_with_attachments(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        attachments: &[RawAttachment],
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError> {
        let tools = self.selected_tools(hints, lang);
        let now = (self.now_fn)();
        let mut system = system_instruction(&now, lang);
        if self.append_no_tools_hint && tools.is_empty() {
            system.push_str(no_tools_instruction(lang));
        }

        let trimmed_history = trim_chat_history(history, self.history_limits);
        let mut messages = Vec::with_capacity(trimmed_history.len() + 1);
        for msg in &trimmed_history {
            let role = if msg.role == "assistant" { Role::Assistant } else { Role::User };
            messages.push(Message { role, parts: vec![Part::Text(msg.content.clone())] });
        }

        let mut parts = Vec::new();
        for att in attachments {
            if att.data.is_empty() {
                continue;
            }
            let mime = resolve_mime_type(att);
            let b64 = encode_base64(&att.data);
            if mime.starts_with("image/") {
                parts.push(Part::Image { mime, data: b64 });
            } else {
                parts.push(Part::Document { mime, name: att.name.clone(), data: b64 });
            }
        }
        parts.push(Part::Text(prompt.to_string()));
        messages.push(Message { role: Role::User, parts });

        let req = ChatRequest {
            model: self.model.clone(),
            system: Some(system),
            messages,
            tools,
            temperature: self.temperature,
            max_tokens: self.max_tokens,
            extra: self.extra.clone(),
        };

        let provider = (self.factory)();
        let resp = provider.complete(&req, cancel.clone())?;
        if let Some(tc) = resp.tool_calls.into_iter().next() {
            return Ok(BrainResponse {
                has_function_call: true,
                function_name: tc.name,
                arguments: tc.arguments,
                ..Default::default()
            });
        }
        Ok(BrainResponse {
            has_function_call: false,
            text_response: resp.text,
            ..Default::default()
        })
    }

    fn generate_title(&self, prompt: &str, lang: Language, cancel: &CancelToken) -> Result<String, ProviderError> {
        let req = ChatRequest {
            model: self.model.clone(),
            system: None,
            messages: vec![Message::user(title_prompt(lang, prompt))],
            tools: Vec::new(),
            temperature: Some(0.3),
            max_tokens: None,
            extra: Map::new(),
        };
        let provider = (self.factory)();
        let resp = provider.complete(&req, cancel.clone())?;
        Ok(clean_generated_title(&resp.text).unwrap_or_else(|| "Новий діалог".into()))
    }

    fn update_tools(&self, cfg: Option<&CommandsConfig>) {
        *self.commands.write().unwrap_or_else(|e| e.into_inner()) = cfg.cloned();
    }
}

fn resolve_mime_type(att: &RawAttachment) -> String {
    if !att.mime_type.trim().is_empty() {
        return att.mime_type.trim().to_string();
    }
    let ext = att
        .name
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .or_else(|| att.path.rsplit_once('.').map(|(_, ext)| ext))
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
    .to_string()
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
