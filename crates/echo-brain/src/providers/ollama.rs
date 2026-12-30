//! Ollama native API: `/api/chat` with NDJSON streaming and `/api/tags`.

use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::call::{clean_base, HttpCall, Secret};
use super::error::ProviderError;
use super::types::{ChatEvent, ChatRequest, ModelInfo, Part, Provider, Role};
use crate::http::{CancelToken, HttpClient, HttpConfig, HttpError};
use crate::stream::{StreamEvent, Usage, Wire};

pub const OLLAMA_URL: &str = "http://localhost:11434";
/// One NDJSON line is far below this; a larger one means a broken server.
const LINE_MAX: u64 = 8 * 1024 * 1024;

pub struct OllamaProvider {
    base: String,
    key: Secret,
    http: HttpConfig,
}

impl OllamaProvider {
    /// `endpoint` may carry a `/v1` suffix (the Go settings stored one); it is dropped.
    pub fn new(endpoint: &str) -> Self {
        let base = clean_base(endpoint, OLLAMA_URL);
        let base = base.strip_suffix("/v1").map_or(base.clone(), str::to_string);
        // The first token of a cold model can take minutes.
        let http = HttpConfig { idle_timeout: Duration::from_secs(300), ..HttpConfig::streaming() };
        Self { base, key: Secret::default(), http }
    }

    /// Waits this long for an answer to begin or go on, unless it already waits longer.
    pub fn waiting(mut self, secs: i32) -> Self {
        self.http.wait_at_least(secs);
        self
    }

    /// For Ollama behind an authenticating proxy.
    pub fn with_key(mut self, key: &str) -> Self {
        self.key = Secret::new(key);
        self
    }

    fn headers(&self) -> Vec<(String, String)> {
        if self.key.is_empty() {
            Vec::new()
        } else {
            vec![("Authorization".into(), format!("Bearer {}", self.key.expose()))]
        }
    }

    pub fn build_call(&self, req: &ChatRequest) -> Result<HttpCall, ProviderError> {
        if req.model.trim().is_empty() {
            return Err(ProviderError::BadRequest("model is not set".into()));
        }
        let mut messages = Vec::new();
        if let Some(sys) = req.system.as_deref().filter(|s| !s.trim().is_empty()) {
            messages.push(json!({"role": "system", "content": sys}));
        }
        for m in &req.messages {
            match m.role {
                Role::User => {
                    for p in &m.parts {
                        if let Part::ToolResult { name, content, .. } = p {
                            messages.push(json!({"role": "tool", "tool_name": name, "content": content}));
                        }
                    }
                    let images: Vec<&str> = m
                        .parts
                        .iter()
                        .filter_map(|p| if let Part::Image { data, .. } = p { Some(data.as_str()) } else { None })
                        .collect();
                    let text = m.text();
                    if !text.is_empty() || !images.is_empty() {
                        let mut msg = json!({"role": "user", "content": text});
                        if !images.is_empty() {
                            msg["images"] = json!(images);
                        }
                        messages.push(msg);
                    }
                }
                Role::Assistant => {
                    let calls: Vec<Value> = m
                        .parts
                        .iter()
                        .filter_map(|p| match p {
                            Part::ToolUse { name, arguments, .. } => {
                                Some(json!({"function": {"name": name, "arguments": arguments}}))
                            }
                            _ => None,
                        })
                        .collect();
                    let mut msg = json!({"role": "assistant", "content": m.text()});
                    if !calls.is_empty() {
                        msg["tool_calls"] = Value::Array(calls);
                    }
                    messages.push(msg);
                }
            }
        }
        let mut body = Map::new();
        body.insert("model".into(), json!(req.model));
        body.insert("messages".into(), Value::Array(messages));
        body.insert("stream".into(), json!(true));
        if !req.tools.is_empty() {
            let tools: Vec<Value> = req
                .tools
                .iter()
                .map(|t| json!({"type": "function", "function": {"name": t.name, "description": t.description, "parameters": t.json_schema}}))
                .collect();
            body.insert("tools".into(), Value::Array(tools));
        }
        let mut options = Map::new();
        if let Some(t) = req.temperature {
            options.insert("temperature".into(), json!((f64::from(t) * 1000.0).round() / 1000.0));
        }
        if let Some(n) = req.max_tokens {
            options.insert("num_predict".into(), json!(n));
        }
        if !options.is_empty() {
            body.insert("options".into(), Value::Object(options));
        }
        Ok(HttpCall {
            url: format!("{}/api/chat", self.base),
            headers: self.headers(),
            body: Value::Object(body),
            // Not SSE; the wire tag is unused by the NDJSON worker.
            wire: Wire::OpenAiChat,
        })
    }
}

/// State across lines (tool call numbering).
#[derive(Default)]
pub struct NdjsonState {
    tools: usize,
}

/// One NDJSON line → stream events. The terminal event, if any, is last.
pub fn parse_line(v: &Value, st: &mut NdjsonState) -> Vec<ChatEvent> {
    let mut out = Vec::new();
    if let Some(msg) = v["error"].as_str().filter(|m| !m.is_empty()) {
        out.push(StreamEvent::Error(HttpError::Protocol(msg.chars().take(500).collect())));
        return out;
    }
    if let Some(t) = v["message"]["content"].as_str().filter(|t| !t.is_empty()) {
        out.push(StreamEvent::Delta(t.to_string()));
    }
    for tc in v["message"]["tool_calls"].as_array().into_iter().flatten() {
        let f = &tc["function"];
        // Ollama sends the arguments as an object; the stream layer wants text.
        let args = if f["arguments"].is_null() { "{}".to_string() } else { f["arguments"].to_string() };
        out.push(StreamEvent::ToolCall {
            index: st.tools,
            id: tc["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
            name: f["name"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
            arguments: args,
        });
        st.tools += 1;
    }
    if v["done"] == true {
        let usage = Usage { input_tokens: v["prompt_eval_count"].as_u64(), output_tokens: v["eval_count"].as_u64() };
        let has = usage.input_tokens.is_some() || usage.output_tokens.is_some();
        out.push(StreamEvent::Done { usage: has.then_some(usage) });
    }
    out
}

fn run_ndjson(cfg: &HttpConfig, call: HttpCall, cancel: CancelToken, tx: Sender<ChatEvent>) {
    let client = HttpClient::with_token(cfg, cancel.clone());
    let headers: Vec<(&str, &str)> = call.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let reader = match client.post_json_stream(&call.url, &headers, &call.body) {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(StreamEvent::Error(e));
            return;
        }
    };
    let mut reader = BufReader::new(reader);
    let mut st = NdjsonState::default();
    let mut line = Vec::new();
    loop {
        if cancel.is_cancelled() {
            let _ = tx.send(StreamEvent::Error(HttpError::Cancelled));
            return;
        }
        line.clear();
        match (&mut reader).take(LINE_MAX).read_until(b'\n', &mut line) {
            Ok(0) => {
                let e = if cancel.is_cancelled() {
                    HttpError::Cancelled
                } else {
                    HttpError::Protocol("stream ended before completion".into())
                };
                let _ = tx.send(StreamEvent::Error(e));
                return;
            }
            Ok(_) => {
                let text = String::from_utf8_lossy(&line);
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                let v: Value = match serde_json::from_str(text) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = tx.send(StreamEvent::Error(HttpError::Protocol(format!("bad JSON in stream: {e}"))));
                        return;
                    }
                };
                for ev in parse_line(&v, &mut st) {
                    let terminal = ev.is_terminal();
                    if tx.send(ev).is_err() || terminal {
                        return;
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(StreamEvent::Error(client.map_io(&e)));
                return;
            }
        }
    }
}

/// One line of `/api/pull`: what Ollama is doing and, for a layer download, how far it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullProgress {
    pub status: String,
    pub completed: u64,
    pub total: u64,
}

impl OllamaProvider {
    /// Downloads `model` on the server, blocking until it says `success`. Cancelling closes the
    /// connection, which stops the pull; Ollama keeps the finished parts for the next try.
    pub fn pull(
        &self,
        model: &str,
        cancel: CancelToken,
        mut progress: impl FnMut(&PullProgress),
    ) -> Result<(), HttpError> {
        let client = HttpClient::with_token(&self.http, cancel.clone());
        let headers = self.headers();
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        // `name` is what older servers read.
        let body = json!({"model": model.trim(), "name": model.trim(), "stream": true});
        let reader = client.post_json_stream(&format!("{}/api/pull", self.base), &headers, &body)?;
        let mut reader = BufReader::new(reader);
        let mut line = Vec::new();
        loop {
            if cancel.is_cancelled() {
                return Err(HttpError::Cancelled);
            }
            line.clear();
            match (&mut reader).take(LINE_MAX).read_until(b'\n', &mut line) {
                Ok(0) if cancel.is_cancelled() => return Err(HttpError::Cancelled),
                Ok(0) => return Err(HttpError::Protocol("stream ended before completion".into())),
                Ok(_) => {}
                Err(e) => return Err(client.map_io(&e)),
            }
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let v: Value = serde_json::from_slice(&line)
                .map_err(|e| HttpError::Protocol(format!("bad JSON in stream: {e}")))?;
            if let Some(message) = v["error"].as_str().filter(|m| !m.is_empty()) {
                return Err(HttpError::Protocol(message.chars().take(500).collect()));
            }
            let p = PullProgress {
                status: v["status"].as_str().unwrap_or_default().to_string(),
                completed: v["completed"].as_u64().unwrap_or(0),
                total: v["total"].as_u64().unwrap_or(0),
            };
            progress(&p);
            if p.status == "success" {
                return Ok(());
            }
        }
    }
}

impl Provider for OllamaProvider {
    fn id(&self) -> &str {
        "ollama"
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        let (tx, rx) = channel();
        match self.build_call(req) {
            Err(e) => {
                let _ = tx.send(StreamEvent::Error(e.to_http()));
            }
            Ok(call) => {
                let cfg = self.http.clone();
                let spawned = std::thread::Builder::new()
                    .name("echo-ollama".into())
                    .spawn(move || run_ndjson(&cfg, call, cancel, tx));
                // Out of threads is out of memory territory; the receiver then reports a closed stream.
                drop(spawned);
            }
        }
        rx
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let http = HttpConfig { total_timeout: Some(Duration::from_secs(5)), ..self.http.clone() };
        let client = HttpClient::new(&http);
        let headers = self.headers();
        let hdrs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let v: Value =
            client.get_json(&format!("{}/api/tags", self.base), &hdrs).map_err(|e| ProviderError::from_http(&e))?;
        Ok(parse_tags(&v))
    }
}

/// `{"models":[{"name":"qwen2.5:7b","size":..}]}`
pub fn parse_tags(v: &Value) -> Vec<ModelInfo> {
    v["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str().or_else(|| m["model"].as_str()).filter(|s| !s.is_empty()))
        .map(ModelInfo::new)
        .collect()
}

#[cfg(test)]
mod pull_tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    /// One request: answers `head` + `body`, then either closes or waits for the client to.
    fn serve(status: &'static str, body: &'static str, hang: bool) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            // Head and the small JSON body; the body ends with the closing brace.
            while !request.ends_with(b"}") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                }
            }
            write!(stream, "HTTP/1.1 {status}\r\nConnection: close\r\n\r\n{body}").unwrap();
            stream.flush().unwrap();
            if hang {
                let _ = std::io::copy(&mut stream, &mut std::io::sink());
            } else {
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let _ = std::io::copy(&mut stream, &mut std::io::sink());
            }
            String::from_utf8_lossy(&request).into_owned()
        });
        (base, handle)
    }

    fn pull(base: &str, cancel: CancelToken, seen: &mut Vec<PullProgress>) -> Result<(), HttpError> {
        let stop = cancel.clone();
        OllamaProvider::new(&format!("{base}/v1")).pull(" qwen ", cancel, |p| {
            seen.push(p.clone());
            if p.status == "stop here" {
                stop.cancel();
            }
        })
    }

    #[test]
    fn progress_is_streamed_until_success() {
        let body = "{\"status\":\"pulling manifest\"}\n{\"status\":\"pulling a\",\"total\":10,\"completed\":4}\n{\"status\":\"success\"}\n";
        let (base, server) = serve("200 OK", body, false);
        let mut seen = Vec::new();
        pull(&base, CancelToken::new(), &mut seen).unwrap();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[1], PullProgress { status: "pulling a".into(), completed: 4, total: 10 });
        let request = server.join().unwrap();
        assert!(request.starts_with("POST /api/pull "), "{request}");
        assert!(request.contains("\"model\":\"qwen\""), "{request}");
    }

    #[test]
    fn errors_carry_the_servers_text() {
        let (base, _server) = serve("200 OK", "{\"error\":\"file does not exist\"}\n", false);
        let err = pull(&base, CancelToken::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(err, HttpError::Protocol("file does not exist".into()));

        let (base, _server) = serve("500 Internal Server Error", "disk full", false);
        let err = pull(&base, CancelToken::new(), &mut Vec::new()).unwrap_err();
        assert!(err.to_string().contains("disk full"), "{err}");

        let (base, _server) = serve("200 OK", "{\"status\":\"pulling a\"}\n", false);
        let err = pull(&base, CancelToken::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(err, HttpError::Protocol("stream ended before completion".into()));
    }

    #[test]
    fn cancel_closes_the_connection() {
        let (base, server) = serve("200 OK", "{\"status\":\"stop here\"}\n", true);
        let err = pull(&base, CancelToken::new(), &mut Vec::new()).unwrap_err();
        assert_eq!(err, HttpError::Cancelled);
        server.join().unwrap();
    }
}
