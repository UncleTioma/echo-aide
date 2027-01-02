pub mod answer_policy;
pub mod executors;
pub mod fallback;
pub mod local_auth;
pub mod prompts;
pub mod provider_client;
pub mod tools;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_policy;
#[cfg(test)]
mod tests_qa;

pub use executors::{
    action_result_from_slash, widget_type_for_command, CoreCommandDispatcher, CoreSlashExecutor, EventSink,
};

use crate::http::CancelToken;
use crate::providers::ProviderError;
use answer_policy::{is_document_prompt, is_simple_question, looks_looped};
use echo_core::chat::{local_simple_history, ChatMessage};
use echo_core::commands::{ActionOrigin, CommandError, CommandsConfig, Validated};
use echo_core::i18n::Language;
use echo_core::resolve::{
    evaluate_calc, resolve, Action as ResolveAction, Candidate, Catalog, Kind as ResolveKind, Options as ResolveOptions,
};
use echo_core::slash::{Action as SlashAction, SlashError};
use prompts::pick;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::sync::{Arc, RwLock};
use tools::{extract_text_action, merge_tool_hints, parse_command_reply, safe_junk_fallback, CommandReply};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BrainResponse {
    pub has_function_call: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub function_name: String,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub arguments: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text_response: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fallback_notice: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub answered_by: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawAttachment {
    pub name: String,
    pub mime_type: String,
    pub data: Vec<u8>,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidgetPayload {
    pub widget_type: String,
    pub data: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionResult {
    pub command_name: String,
    pub kind: String,
    pub widget_type: String,
    pub widget_data: Value,
    pub message: String,
    pub is_app_launch: bool,
    pub slash_action: Option<SlashAction>,
    pub validated: Option<Validated>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteKind {
    Action,
    Text,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RouteResult {
    pub kind: RouteKind,
    pub action: Option<ActionResult>,
    pub text: String,
    pub response: Option<BrainResponse>,
    pub fallback_notice: String,
    pub answered_by: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RouterError {
    NotConfigured(String),
    Slash(SlashError),
    Command(CommandError),
    Provider(ProviderError),
    Dispatch(String),
}

impl fmt::Display for RouterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RouterError::NotConfigured(msg) | RouterError::Dispatch(msg) => f.write_str(msg),
            RouterError::Slash(err) => err.fmt(f),
            RouterError::Command(err) => err.fmt(f),
            RouterError::Provider(err) => write!(f, "ai error: {err}"),
        }
    }
}

impl std::error::Error for RouterError {}

impl From<SlashError> for RouterError {
    fn from(err: SlashError) -> Self {
        RouterError::Slash(err)
    }
}

impl From<CommandError> for RouterError {
    fn from(err: CommandError) -> Self {
        RouterError::Command(err)
    }
}

impl From<ProviderError> for RouterError {
    fn from(err: ProviderError) -> Self {
        RouterError::Provider(err)
    }
}

pub trait LlmClient: Send + Sync {
    fn generate(
        &self,
        prompt: &str,
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError>;

    fn generate_with_history(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError>;

    fn generate_with_attachments(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        attachments: &[RawAttachment],
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<BrainResponse, ProviderError>;

    fn generate_title(&self, prompt: &str, lang: Language, cancel: &CancelToken) -> Result<String, ProviderError>;

    fn update_tools(&self, _cfg: Option<&CommandsConfig>) {}
}

pub trait SlashExecutor: Send + Sync {
    fn execute(&self, input: &str, lang: Language) -> Result<ActionResult, RouterError>;
}

pub trait CommandDispatcher: Send + Sync {
    fn dispatch(
        &self,
        cmd_name: &str,
        args: &Value,
        lang: Language,
        origin: ActionOrigin,
    ) -> Result<ActionResult, RouterError>;
    fn update_commands(&self, _cfg: &CommandsConfig) {}
}

pub type BoolFn = Arc<dyn Fn() -> bool + Send + Sync>;
pub type CatalogFn = Arc<dyn Fn() -> Option<Catalog> + Send + Sync>;
pub type LangFn = Arc<dyn Fn() -> Language + Send + Sync>;
pub type ProviderNameFn = Arc<dyn Fn() -> String + Send + Sync>;

struct LocalAnswersSlot {
    client: Arc<dyn LlmClient>,
    ready: BoolFn,
    enabled: BoolFn,
}

pub struct BrainRouter {
    llm: RwLock<Option<Arc<dyn LlmClient>>>,
    primary_provider: RwLock<Option<ProviderNameFn>>,
    local_answers: RwLock<Option<LocalAnswersSlot>>,
    dispatcher: Option<Arc<dyn CommandDispatcher>>,
    slash_runner: RwLock<Option<Arc<dyn SlashExecutor>>>,
    catalog_fn: RwLock<Option<CatalogFn>>,
    lang_fn: RwLock<Option<LangFn>>,
    emit_event: Option<EventSink>,
}

impl BrainRouter {
    pub fn new(
        llm: Option<Arc<dyn LlmClient>>,
        dispatcher: Option<Arc<dyn CommandDispatcher>>,
        emit_event: Option<EventSink>,
    ) -> Self {
        Self {
            llm: RwLock::new(llm),
            primary_provider: RwLock::new(None),
            local_answers: RwLock::new(None),
            dispatcher,
            slash_runner: RwLock::new(None),
            catalog_fn: RwLock::new(None),
            lang_fn: RwLock::new(None),
            emit_event,
        }
    }

    pub fn set_lang_getter(&self, fn_get: LangFn) {
        *self.lang_fn.write().unwrap_or_else(|e| e.into_inner()) = Some(fn_get);
    }

    pub fn lang(&self) -> Language {
        let guard = self.lang_fn.read().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map_or(Language::En, |f| f())
    }

    pub fn set_slash_runner(&self, slash: Arc<dyn SlashExecutor>) {
        *self.slash_runner.write().unwrap_or_else(|e| e.into_inner()) = Some(slash);
    }

    pub fn set_catalog(&self, catalog_fn: CatalogFn) {
        *self.catalog_fn.write().unwrap_or_else(|e| e.into_inner()) = Some(catalog_fn);
    }

    pub fn set_llm(&self, llm: Option<Arc<dyn LlmClient>>) {
        *self.llm.write().unwrap_or_else(|e| e.into_inner()) = llm;
    }

    pub fn set_primary_provider(&self, fn_name: ProviderNameFn) {
        *self.primary_provider.write().unwrap_or_else(|e| e.into_inner()) = Some(fn_name);
    }

    fn primary_provider_name(&self) -> String {
        let guard = self.primary_provider.read().unwrap_or_else(|e| e.into_inner());
        guard.as_ref().map_or_else(String::new, |f| f().trim().to_string())
    }

    pub fn set_local_answers(&self, client: Arc<dyn LlmClient>, ready: BoolFn, enabled: BoolFn) {
        *self.local_answers.write().unwrap_or_else(|e| e.into_inner()) =
            Some(LocalAnswersSlot { client, ready, enabled });
    }

    pub fn update_tools(&self, cfg: Option<&CommandsConfig>) {
        if let Some(llm) = self.llm.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
            llm.update_tools(cfg);
        }
    }

    fn emit_text_widget(&self, markdown: &str) {
        if let Some(emit) = &self.emit_event {
            emit("widget:render", &WidgetPayload { widget_type: "text".into(), data: json!({ "markdown": markdown }) });
        }
    }

    pub fn process_input(
        &self,
        prompt: &str,
        is_voice: bool,
        cancel: &CancelToken,
    ) -> Result<RouteResult, RouterError> {
        self.process_input_with_history(&[], prompt, is_voice, cancel)
    }

    pub fn process_input_with_history(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        is_voice: bool,
        cancel: &CancelToken,
    ) -> Result<RouteResult, RouterError> {
        let lang = self.lang();
        if is_document_prompt(prompt) {
            return self.process_document_input_with_history(history, prompt, &[], cancel);
        }

        let trimmed = prompt.trim();
        if trimmed.starts_with('/') {
            let slash = self.slash_runner.read().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(slash_runner) = slash {
                let action = slash_runner.execute(trimmed, lang)?;
                return Ok(RouteResult {
                    kind: RouteKind::Action,
                    action: Some(action),
                    text: String::new(),
                    response: None,
                    fallback_notice: String::new(),
                    answered_by: String::new(),
                });
            }
        }

        let catalog = self.catalog_fn.read().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|f| f());
        let lang_code = match lang {
            Language::Uk => "uk",
            Language::En => "en",
        };
        let res = resolve(
            prompt,
            catalog.as_ref(),
            &ResolveOptions { voice: is_voice, run: true, limit: 8, lang: lang_code.into() },
        );
        let hints = merge_tool_hints(&res.hints, prompt);
        self.execute(history, prompt, &res.best, &hints, lang, cancel)
    }

    pub fn process_document_input_with_history(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        attachments: &[RawAttachment],
        cancel: &CancelToken,
    ) -> Result<RouteResult, RouterError> {
        let lang = self.lang();
        let llm = self.llm.read().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(llm) = llm else {
            let err_msg = pick(
                lang,
                "AI provider or API key is not configured. Please check Settings (Ctrl+,).",
                "Провайдер штучного інтелекту або API ключ не налаштовано. Будь ласка, перевірте налаштування (Ctrl+,).",
            )
            .to_string();
            self.emit_text_widget(&err_msg);
            return Ok(RouteResult {
                kind: RouteKind::Error,
                action: None,
                text: err_msg,
                response: None,
                fallback_notice: String::new(),
                answered_by: String::new(),
            });
        };

        let mut resp = llm.generate_with_attachments(history, prompt, attachments, &[], lang, cancel)?;
        if resp.answered_by.is_empty() {
            resp.answered_by = self.primary_provider_name();
        }
        let mut text = resp.text_response.clone();
        if text.is_empty() && resp.has_function_call {
            text = pick(lang, "Document processed.", "Опрацьовано документ.").into();
        }
        self.emit_text_widget(&text);
        let fallback_notice = resp.fallback_notice.clone();
        let answered_by = resp.answered_by.clone();
        Ok(RouteResult {
            kind: RouteKind::Text,
            action: None,
            text,
            response: Some(resp),
            fallback_notice,
            answered_by,
        })
    }

    pub fn process_choice(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        action: ResolveAction,
        cancel: &CancelToken,
    ) -> Result<RouteResult, RouterError> {
        let lang = self.lang();
        let cand = Candidate { action, ..Default::default() };
        self.execute(history, prompt, &cand, &[], lang, cancel)
    }

    fn execute(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        cand: &Candidate,
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<RouteResult, RouterError> {
        let action = &cand.action;
        if action.ui == "settings" {
            return Ok(RouteResult {
                kind: RouteKind::Action,
                action: Some(ActionResult {
                    command_name: "settings".into(),
                    kind: "ui".into(),
                    message: pick(lang, "Opened Settings", "Відкрито налаштування").into(),
                    slash_action: Some(SlashAction::OpenSettings),
                    ..Default::default()
                }),
                text: String::new(),
                response: None,
                fallback_notice: String::new(),
                answered_by: String::new(),
            });
        }

        if !action.slash.is_empty() {
            let slash = self.slash_runner.read().unwrap_or_else(|e| e.into_inner()).clone();
            let Some(slash_runner) = slash else {
                return Err(RouterError::NotConfigured("slash runner not initialized".into()));
            };
            let mut action_res = slash_runner.execute(&action.slash, lang)?;
            if action.slash.starts_with("/calc ") {
                if cand.kind == ResolveKind::Calc && !cand.subtitle.is_empty() && !cand.value.is_empty() {
                    action_res.message = format!("{} = {}", cand.subtitle, cand.value);
                } else {
                    let expr = action.slash.strip_prefix("/calc ").unwrap_or(&action.slash).trim();
                    if let Some((norm_expr, formatted, _)) = evaluate_calc(expr) {
                        action_res.message = format!("{norm_expr} = {formatted}");
                    }
                }
            }
            return Ok(RouteResult {
                kind: RouteKind::Action,
                action: Some(action_res),
                text: String::new(),
                response: None,
                fallback_notice: String::new(),
                answered_by: String::new(),
            });
        }

        if !action.dispatch.is_empty() {
            let Some(dispatcher) = &self.dispatcher else {
                return Err(RouterError::NotConfigured("dispatcher not initialized".into()));
            };
            let args = Value::Object(action.args.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect());
            let action_res = dispatcher.dispatch(&action.dispatch, &args, lang, ActionOrigin::User)?;
            return Ok(RouteResult {
                kind: RouteKind::Action,
                action: Some(action_res),
                text: String::new(),
                response: None,
                fallback_notice: String::new(),
                answered_by: String::new(),
            });
        }

        self.ask_ai(history, prompt, hints, lang, cancel)
    }

    fn ask_ai(
        &self,
        history: &[ChatMessage],
        prompt: &str,
        hints: &[String],
        lang: Language,
        cancel: &CancelToken,
    ) -> Result<RouteResult, RouterError> {
        let local_call = {
            let guard = self.local_answers.read().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().and_then(|slot| {
                if (slot.enabled)() && (slot.ready)() && is_simple_question(prompt, history, false, hints) {
                    Some(slot.client.clone())
                } else {
                    None
                }
            })
        };

        if let Some(local) = local_call {
            let local_hist = local_simple_history(history);
            match local.generate_with_history(&local_hist, prompt, &[], lang, cancel) {
                Ok(mut resp)
                    if !resp.has_function_call
                        && !resp.text_response.trim().is_empty()
                        && !looks_looped(&resp.text_response) =>
                {
                    resp.answered_by = "local".into();
                    let text = resp.text_response.clone();
                    self.emit_text_widget(&text);
                    return Ok(RouteResult {
                        kind: RouteKind::Text,
                        action: None,
                        text,
                        response: Some(resp),
                        fallback_notice: String::new(),
                        answered_by: "local".into(),
                    });
                }
                Err(ProviderError::Cancelled) => return Err(RouterError::Provider(ProviderError::Cancelled)),
                Err(_) | Ok(_) => {
                    if cancel.is_cancelled() {
                        return Err(RouterError::Provider(ProviderError::Cancelled));
                    }
                }
            }
        }

        let llm = self.llm.read().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(llm) = llm else {
            let err_msg = pick(
                lang,
                "AI provider or API key is not configured. Please check Settings (Ctrl+,).",
                "Провайдер штучного інтелекту або API ключ не налаштовано. Будь ласка, перевірте налаштування (Ctrl+,).",
            )
            .to_string();
            self.emit_text_widget(&err_msg);
            return Ok(RouteResult {
                kind: RouteKind::Error,
                action: None,
                text: err_msg,
                response: None,
                fallback_notice: String::new(),
                answered_by: String::new(),
            });
        };

        let mut resp = llm.generate_with_history(history, prompt, hints, lang, cancel)?;
        if resp.answered_by.is_empty() {
            resp.answered_by = self.primary_provider_name();
        }
        let fallback_notice = resp.fallback_notice.clone();
        let answered_by = resp.answered_by.clone();

        if resp.has_function_call {
            let Some(dispatcher) = &self.dispatcher else {
                return Err(RouterError::NotConfigured("dispatcher not initialized".into()));
            };
            let action_res = dispatcher.dispatch(&resp.function_name, &resp.arguments, lang, ActionOrigin::Model)?;
            return Ok(RouteResult {
                kind: RouteKind::Action,
                action: Some(action_res),
                text: String::new(),
                response: Some(resp),
                fallback_notice,
                answered_by,
            });
        }

        if let Some(dispatcher) = &self.dispatcher {
            let trimmed = resp.text_response.trim();
            if trimmed.starts_with('{') || trimmed.starts_with("```") {
                match parse_command_reply(trimmed) {
                    Ok(CommandReply::Command { name, arguments }) => {
                        match dispatcher.dispatch(&name, &arguments, lang, ActionOrigin::Model) {
                            Ok(action_res) => {
                                return Ok(RouteResult {
                                    kind: RouteKind::Action,
                                    action: Some(action_res),
                                    text: String::new(),
                                    response: Some(resp),
                                    fallback_notice,
                                    answered_by,
                                })
                            }
                            Err(error) if matches!(name.as_str(), "browser" | "open_browser") => return Err(error),
                            Err(_) => resp.text_response = safe_junk_fallback(trimmed, lang),
                        }
                    }
                    Ok(CommandReply::Answer { text }) => {
                        resp.text_response = text;
                    }
                    Err(_) => {
                        resp.text_response = safe_junk_fallback(trimmed, lang);
                    }
                }
            } else if let Some((cmd_name, args)) = extract_text_action(prompt, &resp.text_response) {
                match dispatcher.dispatch(&cmd_name, &args, lang, ActionOrigin::Model) {
                    Ok(action_res) => {
                        return Ok(RouteResult {
                            kind: RouteKind::Action,
                            action: Some(action_res),
                            text: String::new(),
                            response: Some(resp),
                            fallback_notice,
                            answered_by,
                        })
                    }
                    Err(error) if matches!(cmd_name.as_str(), "browser" | "open_browser") => return Err(error),
                    Err(_) => {}
                }
            }
        }

        let text = resp.text_response.clone();
        self.emit_text_widget(&text);
        Ok(RouteResult {
            kind: RouteKind::Text,
            action: None,
            text,
            response: Some(resp),
            fallback_notice,
            answered_by,
        })
    }

    pub fn generate_title(&self, prompt: &str, cancel: &CancelToken) -> Result<String, RouterError> {
        let lang = self.lang();
        let llm = self.llm.read().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(llm) = llm else {
            return Err(RouterError::NotConfigured("llm client not configured".into()));
        };
        Ok(llm.generate_title(prompt, lang, cancel)?)
    }
}
