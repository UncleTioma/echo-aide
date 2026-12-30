use crate::http::CancelToken;
use crate::providers::ProviderError;
use crate::router::answer_policy::drop_looped_tail;
use crate::router::{BrainResponse, LlmClient, RawAttachment};
use echo_core::chat::ChatMessage;
use echo_core::commands::CommandsConfig;
use echo_core::i18n::Language;
use std::sync::Arc;

pub type EnsureRunningFn = Arc<dyn Fn(&CancelToken) -> Result<(), ProviderError> + Send + Sync>;
pub type OnFallbackFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub struct FallbackClient {
    primary: Option<Arc<dyn LlmClient>>,
    fallback: Option<Arc<dyn LlmClient>>,
    primary_name: String,
    fallback_name: String,
    ensure_running: Option<EnsureRunningFn>,
    on_fallback: Option<OnFallbackFn>,
}

impl FallbackClient {
    pub fn new(
        primary: Option<Arc<dyn LlmClient>>,
        fallback: Option<Arc<dyn LlmClient>>,
        primary_name: impl Into<String>,
        fallback_name: impl Into<String>,
        ensure_running: Option<EnsureRunningFn>,
        on_fallback: Option<OnFallbackFn>,
    ) -> Self {
        let p_name = primary_name.into();
        let f_name = fallback_name.into();
        Self {
            primary,
            fallback,
            primary_name: if p_name.is_empty() { "Основна модель".into() } else { p_name },
            fallback_name: if f_name.is_empty() { "Qwen 2.5 (Локальна)".into() } else { f_name },
            ensure_running,
            on_fallback,
        }
    }

    pub fn primary(&self) -> Option<&Arc<dyn LlmClient>> {
        self.primary.as_ref()
    }
}

pub fn format_fallback_reason(err: &ProviderError) -> String {
    match err {
        ProviderError::RateLimited { .. } => "вичерпано ліміт запитів або квоту (429 Rate Limit)".into(),
        ProviderError::Auth(_) => "недійсний або непідтверджений API ключ".into(),
        ProviderError::Timeout => "таймаут відповіді сервера".into(),
        ProviderError::Network(_) => "відсутній зв'язок із сервером / мережею".into(),
        ProviderError::Server { status, .. } if matches!(*status, 502..=504) => {
            "сервіс провайдера тимчасово недоступний (503/502)".into()
        }
        other => {
            let msg = other.to_string().to_lowercase();
            if msg.contains("429")
                || msg.contains("rate limit")
                || msg.contains("quota")
                || msg.contains("resource exhausted")
            {
                "вичерпано ліміт запитів або квоту (429 Rate Limit)".into()
            } else if msg.contains("401")
                || msg.contains("unauthorized")
                || msg.contains("invalid api key")
                || msg.contains("api key not valid")
            {
                "недійсний або непідтверджений API ключ".into()
            } else if msg.contains("timeout") || msg.contains("timed out") || msg.contains("deadline exceeded") {
                "таймаут відповіді сервера".into()
            } else if msg.contains("connection refused") || msg.contains("no such host") || msg.contains("dial tcp") {
                "відсутній зв'язок із сервером / мережею".into()
            } else if msg.contains("503")
                || msg.contains("502")
                || msg.contains("504")
                || msg.contains("service unavailable")
            {
                "сервіс провайдера тимчасово недоступний (503/502)".into()
            } else {
                other.to_string()
            }
        }
    }
}

pub fn is_fallback_trigger(err: &ProviderError) -> bool {
    match err {
        ProviderError::Network(_)
        | ProviderError::Timeout
        | ProviderError::RateLimited { .. }
        | ProviderError::Unavailable(_) => true,
        ProviderError::Server { status, .. } if matches!(*status, 502..=504) => true,
        other => {
            let msg = other.to_string().to_lowercase();
            const TRIGGERS: &[&str] = &[
                "connection refused",
                "timeout",
                "timed out",
                "deadline exceeded",
                "no such host",
                "dial tcp",
                "i/o timeout",
                "429",
                "rate limit",
                "quota",
                "resource exhausted",
                "insufficient_quota",
                "service unavailable",
                "503",
                "502",
                "504",
                "handshake failure",
                "certificate",
            ];
            TRIGGERS.iter().any(|sub| msg.contains(sub))
        }
    }
}

impl LlmClient for FallbackClient {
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
        let Some(primary) = self.primary.as_ref() else {
            let Some(fallback) = self.fallback.as_ref() else {
                return Err(ProviderError::Unavailable("neither primary nor fallback LLM configured".into()));
            };
            if let Some(ensure) = &self.ensure_running {
                let _ = ensure(cancel);
            }
            let reason = format!("Основний провайдер ({}) не налаштовано", self.primary_name);
            if let Some(cb) = &self.on_fallback {
                cb(&reason, &self.fallback_name);
            }
            let mut resp = fallback.generate_with_attachments(history, prompt, attachments, hints, lang, cancel)?;
            resp.fallback_notice = format!(
                "⚠️ Модель {} не налаштована. Відповідь згенеровано локальною моделлю {}.",
                self.primary_name, self.fallback_name
            );
            drop_looped_tail(&mut resp);
            resp.answered_by = "local".into();
            return Ok(resp);
        };

        match primary.generate_with_attachments(history, prompt, attachments, hints, lang, cancel) {
            Ok(resp) => Ok(resp),
            Err(err) => {
                if cancel.is_cancelled() || matches!(err, ProviderError::Cancelled) {
                    return Err(err);
                }
                if let Some(fallback) = self.fallback.as_ref() {
                    if let Some(ensure) = &self.ensure_running {
                        let _ = ensure(cancel);
                    }
                    let reason_str = format_fallback_reason(&err);
                    if let Some(cb) = &self.on_fallback {
                        cb(&err.to_string(), &self.fallback_name);
                    }
                    if let Ok(mut fb_resp) =
                        fallback.generate_with_attachments(history, prompt, attachments, hints, lang, cancel)
                    {
                        fb_resp.fallback_notice = format!(
                            "⚠️ Модель {} тимчасово недоступна ({}). Відповідь згенеровано локальною моделлю {}.",
                            self.primary_name, reason_str, self.fallback_name
                        );
                        drop_looped_tail(&mut fb_resp);
                        fb_resp.answered_by = "local".into();
                        return Ok(fb_resp);
                    }
                }
                Err(err)
            }
        }
    }

    fn generate_title(&self, prompt: &str, lang: Language, cancel: &CancelToken) -> Result<String, ProviderError> {
        if let Some(primary) = self.primary.as_ref() {
            match primary.generate_title(prompt, lang, cancel) {
                Ok(title) => return Ok(title),
                Err(err) => {
                    if cancel.is_cancelled() || matches!(err, ProviderError::Cancelled) {
                        return Err(err);
                    }
                    if let Some(fallback) = self.fallback.as_ref() {
                        if let Some(ensure) = &self.ensure_running {
                            let _ = ensure(cancel);
                        }
                        return fallback.generate_title(prompt, lang, cancel);
                    }
                    return Err(err);
                }
            }
        }
        if let Some(fallback) = self.fallback.as_ref() {
            if let Some(ensure) = &self.ensure_running {
                let _ = ensure(cancel);
            }
            return fallback.generate_title(prompt, lang, cancel);
        }
        Ok("Новий діалог".into())
    }

    fn update_tools(&self, cfg: Option<&CommandsConfig>) {
        if let Some(primary) = self.primary.as_ref() {
            primary.update_tools(cfg);
        }
        if let Some(fallback) = self.fallback.as_ref() {
            fallback.update_tools(cfg);
        }
    }
}
