use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver};

use serde_json::Value;

use super::error::ProviderError;
use super::types::{ChatEvent, Response, ToolCall};
use crate::http::{CancelToken, HttpConfig};
use crate::stream::{spawn_stream_with_token, StreamEvent, StreamRequest, Wire};

/// A secret that never shows up in `Debug` output.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(s: impl AsRef<str>) -> Self {
        Self(s.as_ref().trim().to_string())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() { "Secret(empty)" } else { "Secret(***)" })
    }
}

/// One ready-to-send streaming request.
#[derive(Clone, PartialEq)]
pub struct HttpCall {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
    pub wire: Wire,
}

impl std::fmt::Debug for HttpCall {
    // No URL query, headers or body: they hold keys and user text.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpCall").field("wire", &self.wire).finish_non_exhaustive()
    }
}

impl HttpCall {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Run `call` of `provider` on a worker; a build error becomes the stream's one `Error`.
pub(crate) fn start_stream(
    provider: &str,
    cfg: &HttpConfig,
    call: Result<HttpCall, ProviderError>,
    cancel: CancelToken,
) -> Receiver<ChatEvent> {
    let (tx, rx) = channel();
    match call {
        Err(e) => {
            let _ = tx.send(StreamEvent::Error(e.to_http()));
        }
        Ok(c) => {
            let req = StreamRequest { url: c.url, headers: c.headers, body: c.body, wire: c.wire };
            // The worker owns itself; dropping the handle detaches it.
            let provider = provider.to_string();
            drop(spawn_stream_with_token(cfg, req, cancel, move |e| {
                crate::limits::note(&provider, &e);
                tx.send(e).is_ok()
            }));
        }
    }
    rx
}

/// Read a stream to its end and assemble the answer.
pub fn collect(rx: &Receiver<ChatEvent>) -> Result<Response, ProviderError> {
    struct Frag {
        id: String,
        name: String,
        args: String,
    }
    let mut text = String::new();
    let mut frags: BTreeMap<usize, Frag> = BTreeMap::new();
    let usage = loop {
        match rx.recv() {
            Ok(StreamEvent::Delta(t)) => text.push_str(&t),
            Ok(StreamEvent::ToolCall { index, id, name, arguments }) => {
                let f = frags.entry(index).or_insert_with(|| Frag {
                    id: String::new(),
                    name: String::new(),
                    args: String::new(),
                });
                if let Some(id) = id {
                    f.id = id;
                }
                if let Some(n) = name {
                    f.name = n;
                }
                f.args.push_str(&arguments);
            }
            Ok(StreamEvent::Done { usage }) => break usage,
            Ok(StreamEvent::Error(e)) => return Err(ProviderError::from_http(&e)),
            Err(_) => return Err(ProviderError::Network("stream closed without a final event".into())),
        }
    };
    let mut tool_calls = Vec::new();
    for f in frags.into_values() {
        if f.name.is_empty() {
            return Err(ProviderError::Protocol("tool call without a name".into()));
        }
        let arguments = if f.args.trim().is_empty() {
            Value::Object(Default::default())
        } else {
            serde_json::from_str(&f.args)
                .map_err(|e| ProviderError::Protocol(format!("bad arguments for tool {}: {e}", f.name)))?
        };
        tool_calls.push(ToolCall { id: f.id, name: f.name, arguments });
    }
    Ok(Response { text, tool_calls, usage })
}

/// `base` without trailing slashes, or `default` when blank.
pub(crate) fn clean_base(base: &str, default: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    if b.is_empty() { default } else { b }.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::HttpError;
    use crate::stream::Usage;

    fn feed(events: Vec<StreamEvent>) -> Result<Response, ProviderError> {
        let (tx, rx) = channel();
        for e in events {
            tx.send(e).unwrap();
        }
        drop(tx);
        collect(&rx)
    }

    #[test]
    fn collects_text_and_fragmented_tools() {
        let r = feed(vec![
            StreamEvent::Delta("Hi ".into()),
            StreamEvent::Delta("there".into()),
            StreamEvent::ToolCall { index: 1, id: Some("c2".into()), name: Some("b".into()), arguments: "{}".into() },
            StreamEvent::ToolCall {
                index: 0,
                id: Some("c1".into()),
                name: Some("a".into()),
                arguments: "{\"x\":".into(),
            },
            StreamEvent::ToolCall { index: 0, id: None, name: None, arguments: "1}".into() },
            StreamEvent::Done { usage: Some(Usage { input_tokens: Some(1), output_tokens: Some(2) }) },
        ])
        .unwrap();
        assert_eq!(r.text, "Hi there");
        assert_eq!(r.tool_calls.len(), 2);
        assert_eq!(r.tool_calls[0].name, "a");
        assert_eq!(r.tool_calls[0].arguments, serde_json::json!({"x": 1}));
        assert_eq!(r.tool_calls[1].arguments, serde_json::json!({}));
        assert_eq!(r.usage.unwrap().output_tokens, Some(2));
    }

    #[test]
    fn error_and_closed_channel() {
        assert_eq!(feed(vec![StreamEvent::Error(HttpError::Cancelled)]).unwrap_err(), ProviderError::Cancelled);
        assert!(matches!(feed(vec![StreamEvent::Delta("x".into())]), Err(ProviderError::Network(_))));
        let bad = feed(vec![
            StreamEvent::ToolCall { index: 0, id: None, name: Some("t".into()), arguments: "{oops".into() },
            StreamEvent::Done { usage: None },
        ]);
        assert!(matches!(bad, Err(ProviderError::Protocol(_))));
    }

    #[test]
    fn secret_is_hidden() {
        let s = Secret::new("  sk-123 ");
        assert_eq!(s.expose(), "sk-123");
        assert!(!format!("{s:?}").contains("sk-123"));
    }

    #[test]
    fn base_cleaning() {
        assert_eq!(clean_base(" http://x/v1// ", "d"), "http://x/v1");
        assert_eq!(clean_base("  ", "d"), "d");
    }
}
