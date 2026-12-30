//! Streaming requests on a worker thread plus provider-agnostic delta
//! extraction for the wire formats we speak.

use std::thread::JoinHandle;

use serde_json::Value;

use crate::http::{classify_io, CancelToken, HttpClient, HttpConfig, HttpError};
use crate::sse::{SseEvent, SseReader};

/// Token counts as far as the provider reported them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    /// A piece of answer text.
    Delta(String),
    /// A tool call fragment. `name`/`id` arrive once (first fragment of an
    /// `index`); `arguments` is a JSON text piece to concatenate per index.
    ToolCall { index: usize, id: Option<String>, name: Option<String>, arguments: String },
    /// Terminal: finished normally.
    Done { usage: Option<Usage> },
    /// Terminal: failed or cancelled.
    Error(HttpError),
}

impl StreamEvent {
    pub fn is_terminal(&self) -> bool {
        matches!(self, StreamEvent::Done { .. } | StreamEvent::Error(_))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire {
    OpenAiChat,
    OpenAiResponses,
    Anthropic,
    Gemini,
}

/// Stateful per-stream extractor (usage and tool indexes span events).
pub struct Extractor {
    wire: Wire,
    usage: Usage,
    saw_finish: bool,
    gemini_tools: usize,
    /// Responses API: output indexes whose tool call was already streamed,
    /// and whether any text delta was (the final `response.completed` carries
    /// both again, and some backends send only that).
    resp_tools: Vec<usize>,
    resp_text: bool,
}

impl Extractor {
    pub fn new(wire: Wire) -> Self {
        Self {
            wire,
            usage: Usage::default(),
            saw_finish: false,
            gemini_tools: 0,
            resp_tools: Vec::new(),
            resp_text: false,
        }
    }

    /// Translate one SSE event into zero or more stream events. A terminal
    /// event, if any, is always last.
    pub fn feed(&mut self, ev: &SseEvent) -> Vec<StreamEvent> {
        let mut out = Vec::new();
        if ev.is_done() {
            out.push(self.done());
            return out;
        }
        let json: Value = match serde_json::from_str(&ev.data) {
            Ok(v) => v,
            Err(e) => {
                out.push(StreamEvent::Error(HttpError::Protocol(format!("bad JSON in stream: {e}"))));
                return out;
            }
        };
        if let Some(err) = provider_error(&json) {
            out.push(StreamEvent::Error(HttpError::Protocol(err)));
            return out;
        }
        match self.wire {
            Wire::OpenAiChat => self.openai_chat(&json, &mut out),
            Wire::OpenAiResponses => self.openai_responses(ev, &json, &mut out),
            Wire::Anthropic => self.anthropic(ev, &json, &mut out),
            Wire::Gemini => self.gemini(&json, &mut out),
        }
        out
    }

    /// Call at end of stream when no terminal event was produced.
    pub fn finish(&mut self) -> StreamEvent {
        let ok = match self.wire {
            // Many OpenAI-compatible servers skip [DONE]; a finish_reason is enough.
            Wire::OpenAiChat | Wire::Gemini => self.saw_finish,
            Wire::OpenAiResponses | Wire::Anthropic => false,
        };
        if ok {
            self.done()
        } else {
            StreamEvent::Error(HttpError::Protocol("stream ended before completion".into()))
        }
    }

    fn done(&mut self) -> StreamEvent {
        let u = self.usage;
        let usage = (u.input_tokens.is_some() || u.output_tokens.is_some()).then_some(u);
        StreamEvent::Done { usage }
    }

    fn openai_chat(&mut self, j: &Value, out: &mut Vec<StreamEvent>) {
        if let Some(u) = j.get("usage").filter(|u| u.is_object()) {
            self.usage.input_tokens = u["prompt_tokens"].as_u64().or(self.usage.input_tokens);
            self.usage.output_tokens = u["completion_tokens"].as_u64().or(self.usage.output_tokens);
        }
        for choice in j["choices"].as_array().into_iter().flatten() {
            let delta = &choice["delta"];
            if let Some(t) = delta["content"].as_str().filter(|t| !t.is_empty()) {
                out.push(StreamEvent::Delta(t.to_string()));
            }
            for tc in delta["tool_calls"].as_array().into_iter().flatten() {
                out.push(StreamEvent::ToolCall {
                    index: tc["index"].as_u64().unwrap_or(0) as usize,
                    id: non_empty(&tc["id"]),
                    name: non_empty(&tc["function"]["name"]),
                    arguments: tc["function"]["arguments"].as_str().unwrap_or_default().to_string(),
                });
            }
            if choice["finish_reason"].is_string() {
                self.saw_finish = true;
            }
        }
    }

    fn openai_responses(&mut self, ev: &SseEvent, j: &Value, out: &mut Vec<StreamEvent>) {
        let kind = j["type"].as_str().or(ev.event.as_deref()).unwrap_or("");
        match kind {
            "response.output_text.delta" => {
                if let Some(t) = j["delta"].as_str().filter(|t| !t.is_empty()) {
                    self.resp_text = true;
                    out.push(StreamEvent::Delta(t.to_string()));
                }
            }
            "response.output_item.added" if j["item"]["type"] == "function_call" => {
                let index = j["output_index"].as_u64().unwrap_or(0) as usize;
                self.resp_tools.push(index);
                out.push(StreamEvent::ToolCall {
                    index,
                    id: non_empty(&j["item"]["call_id"]).or_else(|| non_empty(&j["item"]["id"])),
                    name: responses_name(&j["item"]),
                    arguments: String::new(),
                });
            }
            "response.function_call_arguments.delta" => {
                out.push(StreamEvent::ToolCall {
                    index: j["output_index"].as_u64().unwrap_or(0) as usize,
                    id: None,
                    name: None,
                    arguments: j["delta"].as_str().unwrap_or_default().to_string(),
                });
            }
            "response.completed" | "response.incomplete" => {
                self.responses_leftovers(&j["response"]["output"], out);
                let u = &j["response"]["usage"];
                self.usage.input_tokens = u["input_tokens"].as_u64();
                self.usage.output_tokens = u["output_tokens"].as_u64();
                out.push(self.done());
            }
            "response.failed" => {
                let e = &j["response"]["error"];
                let msg = e["message"].as_str().unwrap_or("response failed");
                // The code ("subscription_sharing_usage_limit_exceeded") is what tells quota from a bug.
                let telling = |c: &&str| ["subscription_sharing", "limit", "quota"].iter().any(|k| c.contains(k));
                let text = match e["code"].as_str().filter(telling) {
                    Some(code) => format!("{code}: {msg}"),
                    None => msg.to_string(),
                };
                out.push(StreamEvent::Error(HttpError::Protocol(text)));
            }
            _ => {}
        }
    }

    /// Items of the final output that never streamed (ChatGPT sign-in sends
    /// only `response.completed` for a tool call).
    fn responses_leftovers(&mut self, output: &Value, out: &mut Vec<StreamEvent>) {
        let mut text = String::new();
        for (i, item) in output.as_array().into_iter().flatten().enumerate() {
            match item["type"].as_str() {
                Some("function_call") if !self.resp_tools.contains(&i) => out.push(StreamEvent::ToolCall {
                    index: i,
                    id: non_empty(&item["call_id"]).or_else(|| non_empty(&item["id"])),
                    name: responses_name(item),
                    arguments: item["arguments"].as_str().unwrap_or_default().to_string(),
                }),
                Some("message") if !self.resp_text => {
                    for part in item["content"].as_array().into_iter().flatten() {
                        if part["type"] == "output_text" {
                            text.push_str(part["text"].as_str().unwrap_or_default());
                        }
                    }
                }
                _ => {}
            }
        }
        if !text.is_empty() {
            out.push(StreamEvent::Delta(text));
        }
    }

    fn anthropic(&mut self, ev: &SseEvent, j: &Value, out: &mut Vec<StreamEvent>) {
        let kind = j["type"].as_str().or(ev.event.as_deref()).unwrap_or("");
        match kind {
            "message_start" => {
                let u = &j["message"]["usage"];
                self.usage.input_tokens = u["input_tokens"].as_u64();
                self.usage.output_tokens = u["output_tokens"].as_u64();
            }
            "content_block_start" if j["content_block"]["type"] == "tool_use" => {
                out.push(StreamEvent::ToolCall {
                    index: j["index"].as_u64().unwrap_or(0) as usize,
                    id: non_empty(&j["content_block"]["id"]),
                    name: non_empty(&j["content_block"]["name"]),
                    arguments: String::new(),
                });
            }
            "content_block_delta" => {
                let d = &j["delta"];
                match d["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(t) = d["text"].as_str().filter(|t| !t.is_empty()) {
                            out.push(StreamEvent::Delta(t.to_string()));
                        }
                    }
                    Some("input_json_delta") => out.push(StreamEvent::ToolCall {
                        index: j["index"].as_u64().unwrap_or(0) as usize,
                        id: None,
                        name: None,
                        arguments: d["partial_json"].as_str().unwrap_or_default().to_string(),
                    }),
                    // thinking_delta, signature_delta: not shown.
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(n) = j["usage"]["output_tokens"].as_u64() {
                    self.usage.output_tokens = Some(n);
                }
                if let Some(n) = j["usage"]["input_tokens"].as_u64() {
                    self.usage.input_tokens = Some(n);
                }
            }
            "message_stop" => out.push(self.done()),
            _ => {} // ping, content_block_stop
        }
    }

    fn gemini(&mut self, j: &Value, out: &mut Vec<StreamEvent>) {
        let u = &j["usageMetadata"];
        if u.is_object() {
            self.usage.input_tokens = u["promptTokenCount"].as_u64().or(self.usage.input_tokens);
            self.usage.output_tokens = u["candidatesTokenCount"].as_u64().or(self.usage.output_tokens);
        }
        for cand in j["candidates"].as_array().into_iter().flatten() {
            for part in cand["content"]["parts"].as_array().into_iter().flatten() {
                if part["thought"] == true {
                    continue;
                }
                if let Some(t) = part["text"].as_str().filter(|t| !t.is_empty()) {
                    out.push(StreamEvent::Delta(t.to_string()));
                } else if part["functionCall"].is_object() {
                    let fc = &part["functionCall"];
                    out.push(StreamEvent::ToolCall {
                        index: self.gemini_tools,
                        id: non_empty(&fc["id"]),
                        name: non_empty(&fc["name"]),
                        arguments: fc["args"].to_string(),
                    });
                    self.gemini_tools += 1;
                }
            }
            if cand["finishReason"].is_string() {
                self.saw_finish = true;
            }
        }
    }
}

/// Tool name of a Responses output item, without its `namespace.` prefix.
fn responses_name(item: &Value) -> Option<String> {
    let name = non_empty(&item["name"])?;
    let ns = item["namespace"].as_str().unwrap_or_default();
    Some(match name.strip_prefix(&format!("{ns}.")).filter(|_| !ns.is_empty()) {
        Some(rest) => rest.to_string(),
        None => name,
    })
}

fn non_empty(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// `{"error": {"message": ..}}` or `{"type":"error","error":{..}}`.
fn provider_error(j: &Value) -> Option<String> {
    let e = j.get("error").filter(|e| !e.is_null())?;
    let msg = e["message"].as_str().or_else(|| e.as_str())?;
    Some(msg.chars().take(2048).collect())
}

pub struct StreamRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub wire: Wire,
}

impl std::fmt::Debug for StreamRequest {
    // Deliberately omits URL query, headers and body: they can hold secrets.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamRequest").field("wire", &self.wire).finish_non_exhaustive()
    }
}

pub struct StreamHandle {
    token: CancelToken,
    join: JoinHandle<()>,
}

impl StreamHandle {
    /// Abort the request; the worker closes its socket and ends with
    /// `Error(Cancelled)` (unless it had already finished).
    pub fn cancel(&self) {
        self.token.cancel();
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.token.clone()
    }

    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }

    pub fn join(self) {
        let _ = self.join.join();
    }
}

/// Start a streaming request. `sink` gets every event on the worker thread;
/// returning `false` from it stops the stream (receiver gone). Exactly one
/// terminal event is delivered unless the sink stops first.
pub fn spawn_stream<F>(cfg: &HttpConfig, req: StreamRequest, sink: F) -> StreamHandle
where
    F: FnMut(StreamEvent) -> bool + Send + 'static,
{
    spawn_stream_with_token(cfg, req, CancelToken::new(), sink)
}

/// Like [`spawn_stream`] but cancelled by a token the caller owns.
pub fn spawn_stream_with_token<F>(cfg: &HttpConfig, req: StreamRequest, token: CancelToken, mut sink: F) -> StreamHandle
where
    F: FnMut(StreamEvent) -> bool + Send + 'static,
{
    let client = HttpClient::with_token(cfg, token.clone());
    let worker_token = token.clone();
    let join = std::thread::Builder::new()
        .name("echo-stream".into())
        .spawn(move || {
            run_stream(&client, &worker_token, req, &mut sink);
        })
        // Failing to create a thread is out of memory territory.
        .expect("spawn echo-stream thread");
    StreamHandle { token, join }
}

/// Convenience: deliver events through a channel.
pub fn spawn_stream_channel(
    cfg: &HttpConfig,
    req: StreamRequest,
    tx: std::sync::mpsc::Sender<StreamEvent>,
) -> StreamHandle {
    spawn_stream(cfg, req, move |e| tx.send(e).is_ok())
}

/// Run a stream on the calling thread (for providers that must do work, such
/// as a token refresh, on the worker before the request).
pub fn run_stream_blocking(
    cfg: &HttpConfig,
    req: StreamRequest,
    token: &CancelToken,
    sink: &mut dyn FnMut(StreamEvent) -> bool,
) {
    let client = HttpClient::with_token(cfg, token.clone());
    run_stream(&client, token, req, sink);
}

fn run_stream(client: &HttpClient, token: &CancelToken, req: StreamRequest, sink: &mut dyn FnMut(StreamEvent) -> bool) {
    let headers: Vec<(&str, &str)> = req.headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let reader = match client.post_json_stream(&req.url, &headers, &req.body) {
        Ok(r) => r,
        Err(e) => {
            sink(StreamEvent::Error(e));
            return;
        }
    };
    let mut events = SseReader::new(reader);
    let mut ex = Extractor::new(req.wire);
    loop {
        if token.is_cancelled() {
            sink(StreamEvent::Error(HttpError::Cancelled));
            return;
        }
        match events.next_event() {
            Ok(Some(ev)) => {
                for out in ex.feed(&ev) {
                    let terminal = out.is_terminal();
                    if !sink(out) || terminal {
                        return;
                    }
                }
            }
            Ok(None) => {
                // A shutdown may surface as a plain EOF.
                let last = if token.is_cancelled() { StreamEvent::Error(HttpError::Cancelled) } else { ex.finish() };
                sink(last);
                return;
            }
            Err(e) => {
                sink(StreamEvent::Error(classify_io(&e, token.is_cancelled())));
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(wire: Wire, payload: &str) -> Vec<StreamEvent> {
        use crate::sse::SseParser;
        let mut p = SseParser::new();
        let mut evs = Vec::new();
        // Byte by byte, to prove chunking does not matter.
        for b in payload.as_bytes() {
            p.push(&[*b], &mut evs);
        }
        p.finish(&mut evs);
        let mut ex = Extractor::new(wire);
        let mut out = Vec::new();
        for e in &evs {
            let got = ex.feed(e);
            let term = got.last().is_some_and(StreamEvent::is_terminal);
            out.extend(got);
            if term {
                return out;
            }
        }
        out.push(ex.finish());
        out
    }

    fn text(out: &[StreamEvent]) -> String {
        out.iter()
            .filter_map(|e| match e {
                StreamEvent::Delta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    const OPENAI_CHAT: &str = concat!(
        "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo, світе\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"id\":\"c1\",\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":5,\"total_tokens\":17}}\n\n",
        "data: [DONE]\n\n",
    );

    #[test]
    fn openai_chat_text_and_usage() {
        let out = run(Wire::OpenAiChat, OPENAI_CHAT);
        assert_eq!(text(&out), "Hello, світе");
        assert_eq!(
            out.last(),
            Some(&StreamEvent::Done { usage: Some(Usage { input_tokens: Some(12), output_tokens: Some(5) }) })
        );
    }

    #[test]
    fn openai_chat_tool_call_fragments() {
        let p = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_9\",\"type\":\"function\",\"function\":{\"name\":\"set_timer\",\"arguments\":\"\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"min\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"utes\\\":5}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let out = run(Wire::OpenAiChat, p);
        assert_eq!(
            out[0],
            StreamEvent::ToolCall {
                index: 0,
                id: Some("call_9".into()),
                name: Some("set_timer".into()),
                arguments: String::new()
            }
        );
        let args: String = out
            .iter()
            .filter_map(|e| match e {
                StreamEvent::ToolCall { arguments, .. } => Some(arguments.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(args, "{\"minutes\":5}");
        assert!(matches!(out.last(), Some(StreamEvent::Done { usage: None })));
    }

    #[test]
    fn openai_chat_without_done_but_finish_reason_is_ok() {
        let p = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":\"stop\"}]}\n\n";
        let out = run(Wire::OpenAiChat, p);
        assert!(matches!(out.last(), Some(StreamEvent::Done { .. })));
    }

    #[test]
    fn truncated_stream_is_error() {
        let p = "data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n";
        let out = run(Wire::OpenAiChat, p);
        assert!(matches!(out.last(), Some(StreamEvent::Error(HttpError::Protocol(_)))));
    }

    #[test]
    fn openai_error_chunk() {
        let p = "data: {\"error\":{\"message\":\"The server had an error\",\"type\":\"server_error\"}}\n\n";
        let out = run(Wire::OpenAiChat, p);
        assert_eq!(out, vec![StreamEvent::Error(HttpError::Protocol("The server had an error".into()))]);
    }

    const RESPONSES: &str = concat!(
        "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\"}}\n\n",
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"open_app\",\"arguments\":\"\"}}\n\n",
        "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"delta\":\"{\\\"app\\\":\\\"x\\\"}\"}\n\n",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"Hi \"}\n\n",
        "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"there\"}\n\n",
        "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"usage\":{\"input_tokens\":20,\"output_tokens\":8,\"total_tokens\":28}}}\n\n",
    );

    #[test]
    fn openai_responses_stream() {
        let out = run(Wire::OpenAiResponses, RESPONSES);
        assert_eq!(text(&out), "Hi there");
        assert!(out.iter().any(|e| matches!(e,
            StreamEvent::ToolCall { index: 1, name: Some(n), id: Some(i), .. } if n == "open_app" && i == "call_1")));
        assert!(out.iter().any(|e| matches!(e,
            StreamEvent::ToolCall { arguments, .. } if arguments == "{\"app\":\"x\"}")));
        assert_eq!(
            out.last(),
            Some(&StreamEvent::Done { usage: Some(Usage { input_tokens: Some(20), output_tokens: Some(8) }) })
        );
    }

    #[test]
    fn openai_responses_failed() {
        let p = "event: response.failed\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"x\",\"message\":\"boom\"}}}\n\n";
        let out = run(Wire::OpenAiResponses, p);
        assert_eq!(out, vec![StreamEvent::Error(HttpError::Protocol("boom".into()))]);
    }

    const ANTHROPIC: &str = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[],\"usage\":{\"input_tokens\":25,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: ping\ndata: {\"type\":\"ping\"}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\" world\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"get_weather\",\"input\":{}}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\":\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"Kyiv\\\"}\"}}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":42}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );

    #[test]
    fn anthropic_stream() {
        let out = run(Wire::Anthropic, ANTHROPIC);
        assert_eq!(text(&out), "Hello world");
        assert!(out.iter().any(|e| matches!(e,
            StreamEvent::ToolCall { index: 1, id: Some(i), name: Some(n), .. } if i == "toolu_1" && n == "get_weather")));
        let args: String = out
            .iter()
            .filter_map(|e| match e {
                StreamEvent::ToolCall { arguments, .. } => Some(arguments.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(args, "{\"city\":\"Kyiv\"}");
        assert_eq!(
            out.last(),
            Some(&StreamEvent::Done { usage: Some(Usage { input_tokens: Some(25), output_tokens: Some(42) }) })
        );
    }

    #[test]
    fn anthropic_thinking_ignored_and_error_event() {
        let p = concat!(
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hmm\"}}\n\n",
            "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n",
        );
        let out = run(Wire::Anthropic, p);
        assert_eq!(out, vec![StreamEvent::Error(HttpError::Protocol("Overloaded".into()))]);
    }

    const GEMINI: &str = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Привіт\"}],\"role\":\"model\"},\"index\":0}],\"usageMetadata\":{\"promptTokenCount\":9,\"totalTokenCount\":9}}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\", друже\"}],\"role\":\"model\"},\"index\":0}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"thought\":true,\"text\":\"secret thinking\"},{\"functionCall\":{\"name\":\"set_timer\",\"args\":{\"minutes\":3}}}],\"role\":\"model\"},\"finishReason\":\"STOP\",\"index\":0}],\"usageMetadata\":{\"promptTokenCount\":9,\"candidatesTokenCount\":6,\"totalTokenCount\":15}}\n\n",
    );

    #[test]
    fn gemini_stream() {
        let out = run(Wire::Gemini, GEMINI);
        assert_eq!(text(&out), "Привіт, друже");
        assert!(out.iter().any(|e| matches!(e,
            StreamEvent::ToolCall { index: 0, name: Some(n), arguments, .. }
            if n == "set_timer" && arguments == "{\"minutes\":3}")));
        assert_eq!(
            out.last(),
            Some(&StreamEvent::Done { usage: Some(Usage { input_tokens: Some(9), output_tokens: Some(6) }) })
        );
    }

    #[test]
    fn gemini_error_payload() {
        let p = "data: {\"error\":{\"code\":429,\"message\":\"Quota exceeded\",\"status\":\"RESOURCE_EXHAUSTED\"}}\n\n";
        let out = run(Wire::Gemini, p);
        assert_eq!(out, vec![StreamEvent::Error(HttpError::Protocol("Quota exceeded".into()))]);
    }

    #[test]
    fn bad_json_is_protocol_error() {
        let out = run(Wire::OpenAiChat, "data: {not json\n\n");
        assert!(matches!(out.last(), Some(StreamEvent::Error(HttpError::Protocol(_)))));
    }

    #[test]
    fn debug_of_request_hides_secrets() {
        let r = StreamRequest {
            url: "http://x/?key=SECRET".into(),
            headers: vec![("Authorization".into(), "Bearer SECRET".into())],
            body: serde_json::json!({"p": "SECRET"}),
            wire: Wire::Gemini,
        };
        assert!(!format!("{r:?}").contains("SECRET"));
    }
}
