//! echo-brain: HTTP/SSE plumbing for AI providers.
//!
//! Blocking `ureq` on worker threads (no async runtime); TLS through the
//! Windows SChannel via `native-tls`.

pub mod download;
pub mod feeds;
pub mod http;
pub mod key_check;
pub mod limits;
pub mod llama;
pub mod privacy;
pub mod providers;
mod proxy;
pub mod quota;
pub mod router;
pub mod speedtest;
pub mod sse;
pub mod stream;
pub mod summary;
pub mod update_http;
