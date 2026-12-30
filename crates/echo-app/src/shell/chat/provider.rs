//! Which providers exist and how one is built.

use crate::shell::fetch::local_files;
use echo_brain::{
    llama::{LlamaConfig, LlamaServer, ROUTER_MODEL_Q4},
    providers::{
        anthropic::AnthropicProvider,
        chatgpt::{plan_problem, ChatGptAuth, ChatGptProvider, MemoryTokenStore, PlanProblem},
        claude_code::ClaudeCodeProvider,
        gemini::GeminiProvider,
        ollama::OllamaProvider,
        openai::OpenAiConfig,
        openai::OpenAiProvider,
        Provider,
    },
};
use echo_core::{i18n::tr, settings::Settings};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

/// Providers offered by the model pill, with their display names.
pub const PROVIDERS: [(&str, &str); 7] = [
    ("gemini", "Gemini"),
    ("chatgpt", "ChatGPT"),
    ("claude", "Claude"),
    ("claude_code", "Claude Code"),
    ("openai", "OpenAI"),
    ("ollama", "Ollama"),
    ("lmstudio", "LM Studio"),
];

pub fn model_of(settings: &Settings, provider: &str) -> String {
    match provider {
        "gemini" => settings.gemini_model.clone(),
        "openai" => settings.openai_model.clone(),
        "claude" => settings.claude_model.clone(),
        "claude_code" => settings.claude_code_model.clone(),
        "ollama" => settings.ollama_model.clone(),
        "lmstudio" => settings.lmstudio_model.clone(),
        "chatgpt" => settings.chatgpt_model.clone(),
        _ => String::new(),
    }
}

static CHATGPT_AUTH: OnceLock<Arc<ChatGptAuth>> = OnceLock::new();

/// Unit tests and `ECHO_TEST` runs never read real credentials, open the browser or run `claude`.
pub fn offline() -> bool {
    cfg!(test) || std::env::var_os("ECHO_TEST").is_some()
}

/// A sign-in that lives only in memory, for renders and tests.
pub fn memory_auth() -> Arc<ChatGptAuth> {
    Arc::new(ChatGptAuth::new(Arc::new(MemoryTokenStore::default())))
}

/// The one ChatGPT sign-in of the process.
pub fn chatgpt_auth() -> Arc<ChatGptAuth> {
    CHATGPT_AUTH.get_or_init(|| if offline() { memory_auth() } else { ChatGptAuth::system() }).clone()
}

pub fn label(provider: &str) -> &str {
    if provider == "local" {
        return tr("Built-in model");
    }
    PROVIDERS.iter().find(|p| p.0 == provider).map_or(provider, |p| p.1)
}

pub const PLAN_LIMIT: &str = "Your ChatGPT plan's usage limit is used up.";

/// What a failed provider is said to have failed with.
pub fn failure(provider: &str, error: &str) -> String {
    let clear = plan_problem(error).filter(|_| provider == "chatgpt").map(|problem| match problem {
        PlanProblem::UsageLimit => tr(PLAN_LIMIT),
        PlanProblem::NotEligible => {
            tr("This account cannot use its ChatGPT plan in Echo. Choose another provider or an API key.")
        }
        PlanProblem::Unsupported => {
            tr("Your ChatGPT plan does not support this request. Try another model or no attachments.")
        }
        PlanProblem::NoModels => tr("Your ChatGPT plan offers no models now. Try later or choose another provider."),
    });
    format!("{}: {}", label(provider), clear.unwrap_or(error))
}

/// Builds a provider for one request (on the worker), and tells the chat which one can answer.
pub type Factory = Arc<dyn Fn(&str, &Settings) -> Result<Arc<dyn Provider>, String> + Send + Sync>;

fn key(provider: &str) -> Result<String, String> {
    match echo_platform::credentials::read(provider) {
        Ok(Some(key)) => Ok(key.into_string()),
        Ok(None) => Err(tr("No API key is saved for this provider.").into()),
        Err(e) => Err(e.to_string()),
    }
}

static SERVER: OnceLock<Arc<LlamaServer>> = OnceLock::new();

/// True until the built-in server has answered its health check (it starts on demand).
pub fn local_starting() -> bool {
    SERVER.get().is_none_or(|s| s.endpoint().is_none())
}

const MODEL_FILE: &str = ROUTER_MODEL_Q4;

/// Checks that the built-in model may run and is on disk, then lets `make` build its provider.
/// Nothing starts here: the server starts with the first request and stops when idle.
fn local_with(
    s: &Settings,
    has_gpu: bool,
    dir: Option<&Path>,
    make: impl FnOnce(PathBuf, PathBuf) -> Arc<dyn Provider>,
) -> Result<Arc<dyn Provider>, String> {
    if !s.local_model_enabled {
        return Err(tr("The built-in model is turned off. Turn it on in Settings, AI.").into());
    }
    if !s.should_run_local_model(has_gpu) {
        return Err(tr("The built-in model needs an NVIDIA GPU. Allow it to run without one in Settings, AI.").into());
    }
    let dir = dir.ok_or_else(|| tr("The built-in model files are missing.").to_string())?;
    let voice = (!s.voice_dir.trim().is_empty()).then(|| Path::new(s.voice_dir.trim()));
    let (server, model) = local_files(dir, voice, has_gpu);
    let mut missing = Vec::new();
    if server.is_none() {
        missing.push(dir.join("bin").join("llama").join("llama-server.exe").display().to_string());
    }
    if model.is_none() {
        missing.push(dir.join("models").join(MODEL_FILE).display().to_string());
    }
    let (Some(server), Some(model)) = (server, model) else {
        return Err(format!(
            "{} {}\n{}",
            tr("The built-in model files are missing:"),
            missing.join(", "),
            tr("Download them in Settings, AI, or pick another model.")
        ));
    };
    Ok(make(server, model))
}

fn local(s: &Settings) -> Result<Arc<dyn Provider>, String> {
    let dir = echo_core::paths::data_dir_from_env();
    local_with(s, echo_voice::stt::choice::has_nvidia_gpu(), dir.as_deref(), |server, model| {
        SERVER.get_or_init(|| Arc::new(LlamaServer::new(LlamaConfig::new(server, model)))).clone()
    })
}

/// The built-in model's server for the anonymizer; it starts with its first request.
pub fn local_server(s: &Settings) -> Result<Arc<LlamaServer>, String> {
    let down = || tr("The built-in model is not running").to_string();
    if offline() {
        return Err(down());
    }
    local(s)?;
    SERVER.get().cloned().ok_or_else(down)
}

pub fn system_factory() -> Factory {
    Arc::new(|provider, s| {
        let wait = s.request_timeout_sec;
        Ok(match provider {
            "gemini" => Arc::new(GeminiProvider::new(&key("gemini")?).waiting(wait)),
            "openai" => {
                let cfg = OpenAiConfig::custom("openai", &s.openai_base_url, &key("openai")?);
                Arc::new(OpenAiProvider::new(cfg).waiting(wait))
            }
            "claude" => Arc::new(AnthropicProvider::new(&key("claude")?).waiting(wait)),
            "claude_code" => Arc::new(ClaudeCodeProvider::new()),
            "chatgpt" => Arc::new(ChatGptProvider::new(chatgpt_auth()).waiting(wait)),
            "ollama" => Arc::new(OllamaProvider::new(&s.ollama_endpoint).waiting(wait)),
            "lmstudio" => Arc::new(OpenAiProvider::lm_studio(&s.lmstudio_endpoint).waiting(wait)),
            "local" => local(s)?,
            _ => return Err(tr("This provider is not available in chat yet.").into()),
        })
    })
}

/// Offline provider for tests: nothing reaches the network.
#[cfg(test)]
pub mod fake {
    use echo_brain::{
        http::{CancelToken, HttpError},
        providers::{ChatEvent, ChatRequest, ModelInfo, Provider, ProviderError},
        stream::StreamEvent,
    };
    use std::{
        sync::mpsc::{self, Receiver},
        time::Duration,
    };

    pub struct FakeProvider {
        pub chunks: Vec<String>,
        pub delay: Duration,
        pub fail: Option<String>,
    }

    impl Provider for FakeProvider {
        fn id(&self) -> &str {
            "fake"
        }
        fn stream(&self, _req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
            let (tx, rx) = mpsc::channel();
            let (chunks, delay, fail) = (self.chunks.clone(), self.delay, self.fail.clone());
            std::thread::spawn(move || {
                for chunk in chunks {
                    std::thread::sleep(delay);
                    if cancel.is_cancelled() || tx.send(StreamEvent::Delta(chunk)).is_err() {
                        return;
                    }
                }
                let _ = tx.send(match fail {
                    Some(e) => StreamEvent::Error(HttpError::Protocol(e)),
                    None => StreamEvent::Done { usage: None },
                });
            });
            rx
        }
        fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
            Ok(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runner(_: PathBuf, _: PathBuf) -> Arc<dyn Provider> {
        Arc::new(fake::FakeProvider { chunks: Vec::new(), delay: Default::default(), fail: None })
    }

    #[test]
    fn the_built_in_model_says_why_it_cannot_run() {
        let dir = std::env::temp_dir().join(format!("echo-local-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin").join("llama")).unwrap();
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let s = Settings { local_model_enabled: true, local_model_allow_cpu: true, ..Settings::default() };
        let error = |s: &Settings, gpu| local_with(s, gpu, Some(&dir), runner).err().unwrap_or_default();
        assert!(error(&Settings { local_model_enabled: false, ..s.clone() }, true).contains("turned off"));
        assert!(error(&Settings { local_model_allow_cpu: false, ..s.clone() }, false).contains("NVIDIA"));
        assert!(error(&s, false).contains(MODEL_FILE));
        assert!(!error(&s, false).contains("cannot download"));
        std::fs::write(dir.join("bin").join("llama").join("llama-server.exe"), b"fake").unwrap();
        std::fs::write(dir.join("models").join(MODEL_FILE), b"fake").unwrap();
        assert!(local_with(&s, false, Some(&dir), runner).is_ok());
        std::fs::remove_file(dir.join("models").join(MODEL_FILE)).unwrap();
        std::fs::write(dir.join("models").join(echo_brain::llama::ROUTER_MODEL_Q3), b"fake-q3").unwrap();
        assert!(local_with(&s, false, Some(&dir), runner).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn system_factory_creates_chatgpt_and_claude_code() {
        let factory = system_factory();
        let s = Settings::default();
        let chatgpt = factory("chatgpt", &s).unwrap();
        assert_eq!(chatgpt.id(), "chatgpt");
        let claude_code = factory("claude_code", &s).unwrap();
        assert_eq!(claude_code.id(), "claude_code");
    }
}
