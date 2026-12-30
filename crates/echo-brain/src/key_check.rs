//! Online check of what the first-run wizard was given, ported from the Go
//! `ValidateProviderKey`: a model list request, so nothing is spent.
//! Errors carry no text from the request, so a key cannot leak into them.

use std::time::Duration;

use crate::http::{CancelToken, HttpClient, HttpConfig, HttpError};
use crate::providers::{ollama::OllamaProvider, openai::OpenAiProvider, Provider as _};

const TIMEOUT: Duration = Duration::from_secs(10);

/// What to check. No `Debug`: it holds the key.
#[derive(Clone)]
pub struct Target {
    /// `gemini`, `openai`, `claude`, `ollama` or `lmstudio`; others pass.
    pub provider: String,
    pub key: String,
    /// API base for the cloud providers, server address for the local ones.
    pub base: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckError {
    BadKey,
    /// The service answered with an error that is not about the key.
    Status(u16),
    /// Nothing answered in time.
    Offline,
    /// The local server did not answer.
    ServerDown,
    NoModels,
}

pub fn check(target: &Target, cancel: CancelToken) -> Result<(), CheckError> {
    let base = target.base.trim().trim_end_matches('/');
    let key = target.key.trim();
    match target.provider.as_str() {
        "gemini" | "openai" | "claude" => {
            let headers: Vec<(&str, String)> = match target.provider.as_str() {
                "gemini" => vec![("x-goog-api-key", key.into())],
                "openai" => vec![("Authorization", format!("Bearer {key}"))],
                _ => vec![("x-api-key", key.into()), ("anthropic-version", "2023-06-01".into())],
            };
            let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
            let http = HttpConfig { connect_timeout: TIMEOUT, total_timeout: Some(TIMEOUT), ..HttpConfig::default() };
            let answer = HttpClient::with_token(&http, cancel).get_bytes(&format!("{base}/models"), &headers);
            judge(&target.provider, answer.err())
        }
        "ollama" => local(OllamaProvider::new(base).list_models().map(|m| m.len())),
        "lmstudio" => local(OpenAiProvider::lm_studio(base).list_models().map(|m| m.len())),
        _ => Ok(()),
    }
}

fn local<E>(models: Result<usize, E>) -> Result<(), CheckError> {
    match models {
        Ok(0) => Err(CheckError::NoModels),
        Ok(_) => Ok(()),
        Err(_) => Err(CheckError::ServerDown),
    }
}

/// Which answers block the wizard, per provider, as the old app decided.
fn judge(provider: &str, error: Option<HttpError>) -> Result<(), CheckError> {
    let (status, body) = match error {
        None => return Ok(()),
        Some(HttpError::Status { status, body, .. }) => (status, body.to_lowercase()),
        Some(_) => return Err(CheckError::Offline),
    };
    match (provider, status) {
        (_, 401) => Err(CheckError::BadKey),
        // Restricted keys may not list models.
        ("openai", 403) | ("claude", _) => Ok(()),
        ("gemini", 403) => Err(CheckError::BadKey),
        ("gemini", 400) if body.contains("api_key_invalid") || body.contains("api key not valid") => {
            Err(CheckError::BadKey)
        }
        _ => Err(CheckError::Status(status)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;

    /// Answers one request on a local port and reports what it got.
    fn serve(status: &'static str, body: &'static str) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && conn.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let _ = write!(
                conn,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = tx.send(String::from_utf8_lossy(&head).to_lowercase());
        });
        (base, rx)
    }

    fn run(provider: &str, status: &'static str, body: &'static str) -> Result<(), CheckError> {
        let (base, _rx) = serve(status, body);
        check(&Target { provider: provider.into(), key: "k".into(), base }, CancelToken::new())
    }

    #[test]
    fn each_provider_sends_its_key_header_to_the_model_list() {
        for (provider, header) in
            [("gemini", "x-goog-api-key: sk-1"), ("openai", "authorization: bearer sk-1"), ("claude", "x-api-key: sk-1")]
        {
            let (base, rx) = serve("200 OK", "{}");
            let target = Target { provider: provider.into(), key: " sk-1 ".into(), base: format!("{base}/v1/") };
            assert_eq!(check(&target, CancelToken::new()), Ok(()));
            let head = rx.recv().unwrap();
            assert!(head.starts_with("get /v1/models http"), "{head}");
            assert!(head.contains(header), "{head}");
        }
    }

    #[test]
    fn answers_are_judged_like_the_old_app() {
        assert_eq!(run("openai", "401 Unauthorized", ""), Err(CheckError::BadKey));
        assert_eq!(run("openai", "403 Forbidden", ""), Ok(()));
        assert_eq!(run("openai", "404 Not Found", ""), Err(CheckError::Status(404)));
        assert_eq!(run("claude", "401 Unauthorized", ""), Err(CheckError::BadKey));
        assert_eq!(run("claude", "500 Oops", ""), Ok(()));
        assert_eq!(run("gemini", "400 Bad Request", "API_KEY_INVALID"), Err(CheckError::BadKey));
        assert_eq!(run("gemini", "429 Too Many Requests", ""), Err(CheckError::Status(429)));
    }

    #[test]
    fn nothing_listening_is_offline_and_local_servers_need_a_model() {
        let base = {
            let free = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://127.0.0.1:{}", free.local_addr().unwrap().port())
        };
        let gone = Target { provider: "openai".into(), key: "k".into(), base };
        assert_eq!(check(&gone, CancelToken::new()), Err(CheckError::Offline));
        assert_eq!(run("ollama", "200 OK", r#"{"models":[]}"#), Err(CheckError::NoModels));
        assert_eq!(run("ollama", "200 OK", r#"{"models":[{"name":"m","model":"m"}]}"#), Ok(()));
        assert_eq!(run("ollama", "500 Oops", ""), Err(CheckError::ServerDown));
    }

    #[test]
    fn a_cancelled_check_sends_nothing() {
        let cancel = CancelToken::new();
        cancel.cancel();
        let target = Target { provider: "openai".into(), key: "k".into(), base: "http://127.0.0.1:9".into() };
        assert_eq!(check(&target, cancel), Err(CheckError::Offline));
    }
}
