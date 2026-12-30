//! Responses API requests with the plan's access token.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use serde_json::Value;

use super::ChatGptAuth;
use crate::http::{CancelToken, HttpConfig, HttpError};
use crate::providers::call::HttpCall;
use crate::providers::error::ProviderError;
use crate::providers::openai::{responses_body, ResponsesOptions};
use crate::providers::types::{ChatEvent, ChatRequest, ModelInfo, Provider};
use crate::stream::{run_stream_blocking, StreamEvent, StreamRequest, Wire};

const NAMESPACE: &str = "echo";
const NAMESPACE_DESCRIPTION: &str = "Команди асистента Ехо";
const UNKNOWN_COMMAND: &str = "Модель запросила невідому команду";

pub struct ChatGptProvider {
    auth: Arc<ChatGptAuth>,
    responses_url: String,
    models_url: String,
    http: HttpConfig,
}

impl ChatGptProvider {
    pub fn new(auth: Arc<ChatGptAuth>) -> Self {
        let base = auth.api_base.clone();
        Self::with_base(auth, &base)
    }

    /// Waits this long for an answer to begin or go on, unless it already waits longer.
    pub fn waiting(mut self, secs: i32) -> Self {
        self.http.wait_at_least(secs);
        self
    }

    /// Every request, the model list included, goes to `base`.
    pub fn with_base(auth: Arc<ChatGptAuth>, base: &str) -> Self {
        let base = base.trim().trim_end_matches('/');
        Self {
            auth,
            responses_url: format!("{base}/responses"),
            models_url: format!("{base}/models"),
            http: HttpConfig::streaming(),
        }
    }

    pub fn build_call(&self, req: &ChatRequest) -> Result<HttpCall, ProviderError> {
        build_call(&self.responses_url, req)
    }
}

fn build_call(url: &str, req: &ChatRequest) -> Result<HttpCall, ProviderError> {
    if req.model.trim().is_empty() {
        return Err(ProviderError::BadRequest("model is not set".into()));
    }
    let opts = ResponsesOptions { sampling: false, namespace: Some((NAMESPACE, NAMESPACE_DESCRIPTION)) };
    Ok(HttpCall {
        url: url.to_string(),
        headers: vec![("Accept".into(), "text/event-stream".into())],
        body: responses_body(req, &opts),
        wire: Wire::OpenAiResponses,
    })
}

struct ToolFilter {
    known: Vec<String>,
    refused: Vec<usize>,
}

impl ToolFilter {
    fn apply(&mut self, ev: ChatEvent) -> Option<ChatEvent> {
        let StreamEvent::ToolCall { index, id, name, arguments } = ev else {
            return Some(ev);
        };
        if self.refused.contains(&index) {
            return None;
        }
        let name = name.map(|n| n.strip_prefix(&format!("{NAMESPACE}.")).map_or(n.clone(), str::to_string));
        if name.as_ref().is_some_and(|n| !self.known.contains(n)) {
            self.refused.push(index);
            return Some(StreamEvent::Delta(UNKNOWN_COMMAND.to_string()));
        }
        Some(StreamEvent::ToolCall { index, id, name, arguments })
    }
}

/// Why the plan does not answer, where asking or signing in again cannot help.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanProblem {
    /// The plan's limit is used up.
    UsageLimit,
    /// This account may not use its plan in other apps.
    NotEligible,
    /// The plan does not take a request of this kind.
    Unsupported,
    NoModels,
}

const PROBLEMS: [(&str, PlanProblem); 4] = [
    ("subscription_sharing_usage_limit_exceeded", PlanProblem::UsageLimit),
    ("subscription_sharing_user_not_eligible", PlanProblem::NotEligible),
    ("subscription_sharing_unsupported_capability", PlanProblem::Unsupported),
    (NO_MODELS, PlanProblem::NoModels),
];
const NO_MODELS: &str = "the ChatGPT plan lists no models";

/// Finds the problem in the text of an error.
pub fn plan_problem(message: &str) -> Option<PlanProblem> {
    PROBLEMS.iter().find(|(code, _)| message.contains(code)).map(|(_, problem)| *problem)
}

fn is_auth_failure(e: &HttpError) -> bool {
    match e {
        // A new token does not change what the plan allows.
        HttpError::Status { body, .. } if plan_problem(body).is_some() => false,
        HttpError::Status { status, body, .. } => *status == 401 || body.contains("subscription_sharing_invalid_user"),
        HttpError::Protocol(m) => m.contains("subscription_sharing_invalid_user"),
        _ => false,
    }
}

/// Runs on the worker: may list models and refresh the token.
fn run(
    auth: &ChatGptAuth,
    url: &str,
    models_url: &str,
    cfg: &HttpConfig,
    mut req: ChatRequest,
    cancel: &CancelToken,
    tx: &Sender<ChatEvent>,
) {
    let fail = |e: ProviderError| {
        let _ = tx.send(StreamEvent::Error(e.to_http()));
    };
    if req.model.trim().is_empty() {
        match auth.list_models_at(models_url) {
            Ok(models) => match pick_default_model(&models) {
                Some(model) => req.model = model.id.clone(),
                None => return fail(ProviderError::BadRequest(NO_MODELS.into())),
            },
            Err(e) => return fail(e),
        }
    }
    let call = match build_call(url, &req) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let mut filter = ToolFilter { known: req.tools.iter().map(|t| t.name.clone()).collect(), refused: Vec::new() };
    for attempt in 0..2 {
        let token = match if attempt == 0 { auth.access_token(cancel) } else { auth.force_refresh(cancel) } {
            Ok(t) => t,
            Err(e) => return fail(e),
        };
        let mut headers = call.headers.clone();
        headers.push(("Authorization".into(), format!("Bearer {token}")));
        let request = StreamRequest { url: call.url.clone(), headers, body: call.body.clone(), wire: call.wire };
        let mut retry = false;
        let mut sent_any = false;
        run_stream_blocking(cfg, request, cancel, &mut |ev| {
            if let StreamEvent::Error(e) = &ev {
                if attempt == 0 && !sent_any && is_auth_failure(e) {
                    retry = true;
                    return false;
                }
            }
            sent_any = true;
            match filter.apply(ev) {
                Some(ev) => {
                    crate::limits::note("chatgpt", &ev);
                    tx.send(ev).is_ok()
                }
                None => true,
            }
        });
        if !retry {
            return;
        }
    }
}

impl Provider for ChatGptProvider {
    fn id(&self) -> &str {
        "chatgpt"
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        let (tx, rx) = channel();
        let (auth, url, models_url) = (self.auth.clone(), self.responses_url.clone(), self.models_url.clone());
        let (cfg, req) = (self.http.clone(), req.clone());
        let failed = tx.clone();
        let spawned = std::thread::Builder::new()
            .name("echo-chatgpt".into())
            .spawn(move || run(&auth, &url, &models_url, &cfg, req, &cancel, &tx));
        if let Err(e) = spawned {
            let _ = failed.send(StreamEvent::Error(HttpError::Network(e.to_string())));
        }
        rx
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.auth.list_models_at(&self.models_url)
    }
}

pub fn parse_models(v: &Value) -> Vec<ModelInfo> {
    let raw = match v["data"].as_array() {
        Some(a) if !a.is_empty() => a,
        _ => match v["models"].as_array() {
            Some(a) => a,
            None => return Vec::new(),
        },
    };
    raw.iter()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let slug = m["slug"].as_str().or_else(|| m["id"].as_str()).map(str::trim).filter(|s| !s.is_empty())?;
            let mut info = ModelInfo::new(slug);
            if let Some(n) = m["display_name"].as_str().map(str::trim).filter(|n| !n.is_empty()) {
                info.display_name = n.to_string();
            }
            Some(info)
        })
        .collect()
}

pub fn pick_default_model(models: &[ModelInfo]) -> Option<&ModelInfo> {
    models.iter().find(|m| m.id.to_lowercase().contains("mini")).or_else(|| models.first())
}
