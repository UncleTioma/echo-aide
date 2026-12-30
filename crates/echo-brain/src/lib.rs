//! echo-brain: HTTP/SSE plumbing for AI providers.
//!
//! Blocking `ureq` on worker threads (no async runtime); TLS through the
//! Windows SChannel via `native-tls`.

pub mod http;
pub mod key_check;
pub mod providers;
mod proxy;
pub mod quota;
pub mod speedtest;
pub mod sse;
pub mod stream;
pub mod download;
pub mod feeds;
pub mod limits;
pub mod llama;
pub mod router;
pub mod summary;
pub mod update_http;
pub mod privacy;
