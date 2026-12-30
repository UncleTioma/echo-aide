//! Provider-agnostic chat API and the concrete AI providers.
//!
//! One request type ([`ChatRequest`]), one event type ([`ChatEvent`] = the
//! transport's `StreamEvent`), one error type ([`ProviderError`]). Each provider
//! turns the request into its wire JSON (`build_call`, pure and golden-tested)
//! and reuses the SSE stream layer to read the answer.

mod call;
mod error;
mod types;

pub mod anthropic;
pub mod chatgpt;
pub mod claude_code;
pub mod gemini;
pub mod ollama;
pub mod openai;

pub use call::{collect, HttpCall, Secret};
pub use error::{parse_quota, ProviderError, QuotaInfo};
pub use types::{ChatEvent, ChatRequest, Message, ModelInfo, Part, Provider, Response, Role, ToolCall, ToolSpec};
