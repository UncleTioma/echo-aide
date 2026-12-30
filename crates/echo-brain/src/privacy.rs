//! HTTP for the local anonymization model (`echo_core::privacy`). Loopback addresses only
//! (the core validates them), no proxy, no redirects, bounded reads. Errors carry no text of
//! the request.

use std::{
    io::Read,
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

use echo_core::{
    i18n::tr,
    privacy::{LocalResponse, LocalTransport, ModelError, ModelRequest},
};

use crate::{http::CancelToken, llama::LlamaServer};

/// One inference at a time on the built-in model.
static EMBEDDED_SLOT: Mutex<()> = Mutex::new(());

pub struct HttpTransport {
    cancel: CancelToken,
    builtin: Option<Arc<LlamaServer>>,
}

impl HttpTransport {
    /// `builtin` is started only when the built-in model is asked.
    pub fn new(cancel: CancelToken, builtin: Option<Arc<LlamaServer>>) -> Self {
        Self { cancel, builtin }
    }

    /// Runs `job` aside, so a cancelled request does not wait for a slow model.
    fn wait<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> Result<T, ModelError> {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("echo-privacy-model".into())
            .spawn(move || {
                let _ = tx.send(job());
            })
            .map_err(|e| ModelError::Unavailable(e.to_string()))?;
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(value) => return Ok(value),
                Err(mpsc::RecvTimeoutError::Timeout) if self.cancel.is_cancelled() => {
                    return Err(ModelError::Cancelled)
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(ModelError::Unavailable(tr("The built-in model is not running").into()))
                }
            }
        }
    }
}

fn agent(timeout_ms: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(Duration::from_millis(timeout_ms)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent()
}

fn post(request: &ModelRequest, url: &str, key: Option<&str>, down: &str) -> Result<LocalResponse, ModelError> {
    let unreachable = || ModelError::Unavailable(down.to_string());
    let body = serde_json::to_vec(&request.body).map_err(|_| ModelError::InvalidJson)?;
    let mut call = agent(request.timeout_ms).post(url).header("content-type", "application/json");
    if let Some(key) = key {
        call = call.header("authorization", &format!("Bearer {key}"));
    }
    let mut response = call.send(&body[..]).map_err(|_| unreachable())?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    let limit = request.max_response_bytes as u64 + 1;
    response.body_mut().as_reader().take(limit).read_to_end(&mut bytes).map_err(|_| unreachable())?;
    Ok(LocalResponse { status, bytes })
}

impl LocalTransport for HttpTransport {
    fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    fn probe(&mut self, endpoint: &str, timeout_ms: u64) -> Result<(), ModelError> {
        let url = endpoint.to_string();
        // Any answer will do: a TCP-only probe would accept a hung server.
        self.wait(move || agent(timeout_ms).get(&url).call().is_ok())?
            .then_some(())
            .ok_or_else(|| ModelError::Unavailable("probe".into()))
    }

    fn yield_to_voice(&mut self) -> Result<(), ModelError> {
        Ok(())
    }

    fn infer(&mut self, provider: &str, request: &ModelRequest) -> Result<LocalResponse, ModelError> {
        let request = request.clone();
        let down = match provider {
            "ollama" => tr("Ollama is not running"),
            "lmstudio" => tr("LM Studio is not running"),
            _ => tr("The built-in model is not running"),
        };
        if provider != "local" {
            return self.wait(move || post(&request, &request.url, None, down))?;
        }
        let server = self.builtin.clone().ok_or_else(|| ModelError::Unavailable(down.into()))?;
        let cancel = self.cancel.clone();
        self.wait(move || {
            let _slot = EMBEDDED_SLOT.lock().unwrap_or_else(|e| e.into_inner());
            // Starts the server if it is idle-stopped; its port and key are known only now.
            let lease = server.acquire(&cancel).map_err(|_| ModelError::Unavailable(server.unavailable_reason()))?;
            let url = format!("{}/v1/chat/completions", lease.endpoint());
            post(&request, &url, Some(lease.api_key()), down)
        })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::privacy::{detect_local, Endpoint, LocalConfig};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Instant,
    };

    /// A loopback server answering every request with `status` and `body`, or never.
    fn server(answer: Option<(&'static str, String)>) -> (String, mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut head, mut length) = (String::new(), 0);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(n) = lower.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let _ = tx.send(head);
                match &answer {
                    Some((status, body)) => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                    }
                    None => held.push(stream),
                }
            }
        });
        (url, rx)
    }

    fn config(provider: &str, url: &str) -> LocalConfig {
        let endpoint = Endpoint { url: url.into(), model: "local-test".into(), unavailable_reason: None };
        LocalConfig {
            provider: provider.into(),
            ollama: endpoint.clone(),
            lmstudio: endpoint,
            ..LocalConfig::default()
        }
    }

    fn run(config: &LocalConfig, cancel: CancelToken) -> Result<Vec<echo_core::privacy::Entity>, ModelError> {
        detect_local(config, "private words", &mut HttpTransport::new(cancel, None))
    }

    #[test]
    fn a_local_answer_is_read_over_http() {
        let content = r#"{\"entities\":[{\"text\":\"private\",\"type\":\"OTHER\"}]}"#;
        let (url, seen) = server(Some(("200 OK", format!(r#"{{"message":{{"content":"{content}"}}}}"#))));
        let found = run(&config("ollama", &url), CancelToken::new()).unwrap();
        assert_eq!(found[0].text, "private");
        assert!(seen.recv().unwrap().starts_with("POST /api/chat "));
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let (target, forwarded) = server(Some(("200 OK", String::new())));
        let status: &'static str =
            Box::leak(format!("307 Temporary Redirect\r\nLocation: {target}/x").into_boxed_str());
        let (url, _) = server(Some((status, String::new())));
        let error = run(&config("ollama", &url), CancelToken::new()).unwrap_err();
        assert!(error.to_string().contains("307"), "{error}");
        assert!(forwarded.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_hung_server_is_skipped_by_the_probe_and_cancel_does_not_wait() {
        let (hung, _seen) = server(None);
        let started = Instant::now();
        // Auto: the probe gives up on both, then the missing built-in model is reported.
        assert!(run(&config("auto", &hung), CancelToken::new()).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
        let cancel = CancelToken::new();
        let stop = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        let started = Instant::now();
        assert_eq!(run(&config("ollama", &hung), cancel), Err(ModelError::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
