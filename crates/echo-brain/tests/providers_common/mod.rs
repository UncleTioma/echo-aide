//! Local plain-HTTP mock server shared by the provider tests (no internet).
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use echo_brain::providers::{ChatEvent, ChatRequest, Message, ToolSpec};
use echo_brain::stream::StreamEvent;

pub type Handler = dyn Fn(TcpStream, Request) + Send + Sync + 'static;

#[derive(Clone, Debug)]
pub struct Request {
    pub head: String,
    pub body: String,
}

impl Request {
    pub fn request_line(&self) -> &str {
        self.head.lines().next().unwrap_or_default()
    }

    pub fn header(&self, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_ascii_lowercase());
        self.head.lines().find_map(|l| {
            let low = l.to_ascii_lowercase();
            low.starts_with(&prefix).then(|| l[prefix.len()..].trim().to_string())
        })
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

/// Returns the base URL (`http://127.0.0.1:port`); one thread per connection.
pub fn serve(handler: impl Fn(TcpStream, Request) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handler: Arc<Handler> = Arc::new(handler);
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let h = handler.clone();
            thread::spawn(move || {
                let mut conn = conn;
                conn.set_nodelay(true).ok();
                if let Some(req) = read_request(&mut conn) {
                    h(conn, req);
                }
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// A server that records every request and answers all of them the same way.
pub fn serve_fixed(
    status: u16,
    content_type: &'static str,
    extra_headers: &'static str,
    body: String,
) -> (String, Arc<Mutex<Vec<Request>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    let url = serve(move |mut conn, req| {
        seen2.lock().unwrap().push(req);
        respond(&mut conn, status, content_type, extra_headers, &body);
    });
    (url, seen)
}

fn read_request(conn: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = conn.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let len = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))
        })
        .unwrap_or(0);
    while buf.len() < head_end + len {
        let n = conn.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    Some(Request { head, body: String::from_utf8_lossy(&buf[head_end..]).to_string() })
}

pub fn respond(conn: &mut TcpStream, status: u16, content_type: &str, extra_headers: &str, body: &str) {
    let msg = format!(
        "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = conn.write_all(msg.as_bytes());
    let _ = conn.flush();
}

pub fn sse_head(conn: &mut TcpStream) {
    conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
        .unwrap();
}

pub fn write_chunk(conn: &mut TcpStream, data: &str) -> std::io::Result<()> {
    conn.write_all(format!("{:x}\r\n", data.len()).as_bytes())?;
    conn.write_all(data.as_bytes())?;
    conn.write_all(b"\r\n")?;
    conn.flush()
}

pub fn end_chunks(conn: &mut TcpStream) {
    let _ = conn.write_all(b"0\r\n\r\n");
}

/// A chunked 200 with `content_type` and the body written in two pieces.
pub fn respond_chunked(conn: &mut TcpStream, content_type: &str, body: &str) {
    conn.write_all(
        format!("HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .unwrap();
    let mid = body.char_indices().map(|(i, _)| i).nth(body.chars().count() / 2).unwrap_or(0);
    let _ = write_chunk(conn, &body[..mid]);
    let _ = write_chunk(conn, &body[mid..]);
    end_chunks(conn);
}

/// All events until the terminal one (or a 5 s deadline).
pub fn drain(rx: &Receiver<ChatEvent>) -> Vec<ChatEvent> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut out = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(e) => {
                let t = e.is_terminal();
                out.push(e);
                if t {
                    return out;
                }
            }
            Err(RecvTimeoutError::Timeout) => panic!("stream did not finish, got {out:?}"),
            Err(RecvTimeoutError::Disconnected) => return out,
        }
    }
}

pub fn text_of(events: &[ChatEvent]) -> String {
    events
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

pub fn hello_request(model: &str) -> ChatRequest {
    ChatRequest { model: model.into(), messages: vec![Message::user("hi")], ..Default::default() }
}

pub fn weather_tool() -> ToolSpec {
    ToolSpec::from_params("weather", "Прогноз погоди", &[("city", "string"), ("date?", "string")])
}
