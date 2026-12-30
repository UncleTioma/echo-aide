//! Integration tests against a local plain-HTTP mock server (no internet).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use echo_brain::http::{HttpClient, HttpConfig, HttpError};
use echo_brain::stream::{spawn_stream_channel, StreamEvent, StreamRequest, Usage, Wire};

type Handler = dyn Fn(TcpStream, String) + Send + Sync + 'static;

/// Returns the base URL; one thread per connection.
fn serve(handler: impl Fn(TcpStream, String) + Send + Sync + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handler: Arc<Handler> = Arc::new(handler);
    thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let h = handler.clone();
            thread::spawn(move || {
                let mut conn = conn;
                conn.set_nodelay(true).ok();
                if let Some(head) = read_request(&mut conn) {
                    h(conn, head);
                }
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// Reads head and body; returns head + "\r\n\r\n" + body as text.
fn read_request(conn: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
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
    Some(format!("{head}{}", String::from_utf8_lossy(&buf[head_end..])))
}

fn sse_head(conn: &mut TcpStream) {
    conn.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
    )
    .unwrap();
}

fn write_chunk(conn: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
    conn.write_all(format!("{:x}\r\n", data.len()).as_bytes())?;
    conn.write_all(data)?;
    conn.write_all(b"\r\n")?;
    conn.flush()
}

fn req(url: String, wire: Wire) -> StreamRequest {
    StreamRequest {
        url,
        headers: vec![("Authorization".into(), "Bearer test".into())],
        body: serde_json::json!({"stream": true, "messages": []}),
        wire,
    }
}

fn collect(rx: &mpsc::Receiver<StreamEvent>) -> Vec<StreamEvent> {
    let mut out = Vec::new();
    while let Ok(e) = rx.recv_timeout(Duration::from_secs(10)) {
        let t = e.is_terminal();
        out.push(e);
        if t {
            break;
        }
    }
    out
}

fn deltas(ev: &[StreamEvent]) -> Vec<&str> {
    ev.iter()
        .filter_map(|e| match e {
            StreamEvent::Delta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

const OPENAI: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
    "data: {\"choices\":[{\"delta\":{\"content\":\"lo, світе\"}}]}\n\n",
    ": keep-alive\n\n",
    "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2}}\n\n",
    "data: [DONE]\n\n",
);

#[test]
fn streams_deltas_in_odd_chunks() {
    let seen = Arc::new(Mutex::new(String::new()));
    let seen2 = seen.clone();
    let base = serve(move |mut conn, head| {
        *seen2.lock().unwrap() = head;
        sse_head(&mut conn);
        let bytes = OPENAI.as_bytes();
        let sizes = [1usize, 7, 2, 13, 5, 3, 29];
        let (mut pos, mut i) = (0, 0);
        while pos < bytes.len() {
            let n = sizes[i % sizes.len()].min(bytes.len() - pos);
            write_chunk(&mut conn, &bytes[pos..pos + n]).unwrap();
            pos += n;
            i += 1;
            thread::sleep(Duration::from_millis(3));
        }
        conn.write_all(b"0\r\n\r\n").unwrap();
    });
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&HttpConfig::streaming(), req(format!("{base}/v1/chat"), Wire::OpenAiChat), tx);
    let ev = collect(&rx);
    h.join();
    assert_eq!(deltas(&ev), ["Hel", "lo, світе"]);
    assert_eq!(
        ev.last(),
        Some(&StreamEvent::Done { usage: Some(Usage { input_tokens: Some(3), output_tokens: Some(2) }) })
    );
    let head = seen.lock().unwrap().to_ascii_lowercase();
    assert!(head.starts_with("post /v1/chat"));
    assert!(head.contains("user-agent: echo/"), "{head}");
    assert!(head.contains("authorization: bearer test"));
    assert!(head.contains("\"stream\":true"));
}

#[test]
fn cancel_mid_stream_exits_fast() {
    let base = serve(|mut conn, _| {
        sse_head(&mut conn);
        loop {
            let ev = b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n";
            if write_chunk(&mut conn, ev).is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(15));
        }
    });
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&HttpConfig::streaming(), req(format!("{base}/"), Wire::OpenAiChat), tx);
    assert!(matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), StreamEvent::Delta(_)));
    let t = Instant::now();
    h.cancel();
    while !h.is_finished() {
        assert!(t.elapsed() < Duration::from_millis(200), "slow cancel {:?}", t.elapsed());
        thread::sleep(Duration::from_millis(1));
    }
    h.join();
    let last = collect_rest(&rx);
    assert_eq!(last, Some(StreamEvent::Error(HttpError::Cancelled)));
}

fn collect_rest(rx: &mpsc::Receiver<StreamEvent>) -> Option<StreamEvent> {
    rx.try_iter().last()
}

#[test]
fn cancel_while_server_is_silent() {
    let base = serve(|mut conn, _| {
        sse_head(&mut conn);
        write_chunk(&mut conn, b": hi\n\n").unwrap();
        thread::sleep(Duration::from_secs(30));
    });
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&HttpConfig::streaming(), req(format!("{base}/"), Wire::OpenAiChat), tx);
    thread::sleep(Duration::from_millis(300)); // reader is now blocked
    let t = Instant::now();
    h.cancel();
    while !h.is_finished() {
        assert!(t.elapsed() < Duration::from_millis(200), "slow cancel {:?}", t.elapsed());
        thread::sleep(Duration::from_millis(1));
    }
    h.join();
    assert_eq!(rx.try_iter().last(), Some(StreamEvent::Error(HttpError::Cancelled)));
}

#[test]
fn cancel_while_waiting_for_headers() {
    let base = serve(|_conn, _| thread::sleep(Duration::from_secs(30)));
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&HttpConfig::streaming(), req(format!("{base}/"), Wire::OpenAiChat), tx);
    thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    h.cancel();
    while !h.is_finished() {
        assert!(t.elapsed() < Duration::from_millis(200), "slow cancel {:?}", t.elapsed());
        thread::sleep(Duration::from_millis(1));
    }
    h.join();
    assert_eq!(rx.try_iter().last(), Some(StreamEvent::Error(HttpError::Cancelled)));
}

#[test]
fn idle_timeout_between_events() {
    let base = serve(|mut conn, _| {
        sse_head(&mut conn);
        write_chunk(&mut conn, b"data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n").unwrap();
        thread::sleep(Duration::from_secs(30));
    });
    let cfg = HttpConfig { idle_timeout: Duration::from_millis(400), ..HttpConfig::streaming() };
    let (tx, rx) = mpsc::channel();
    let t = Instant::now();
    let h = spawn_stream_channel(&cfg, req(format!("{base}/"), Wire::OpenAiChat), tx);
    let ev = collect(&rx);
    h.join();
    assert_eq!(deltas(&ev), ["a"]);
    assert_eq!(ev.last(), Some(&StreamEvent::Error(HttpError::Timeout)));
    assert!(t.elapsed() < Duration::from_secs(3));
}

#[test]
fn idle_timeout_waiting_for_response() {
    let base = serve(|_conn, _| thread::sleep(Duration::from_secs(30)));
    let cfg = HttpConfig { idle_timeout: Duration::from_millis(300), ..HttpConfig::streaming() };
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&cfg, req(format!("{base}/"), Wire::OpenAiChat), tx);
    let ev = collect(&rx);
    h.join();
    assert_eq!(ev, vec![StreamEvent::Error(HttpError::Timeout)]);
}

#[test]
fn status_errors_carry_capped_body() {
    let base = serve(|mut conn, head| {
        let big = head.contains("/big");
        let body = if big { "e".repeat(10_000) } else { "{\"error\":{\"message\":\"rate limited\"}}".to_string() };
        let status = if big { "500 Internal Server Error" } else { "429 Too Many Requests" };
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        conn.write_all(resp.as_bytes()).unwrap();
    });
    let c = HttpClient::new(&HttpConfig::default());
    let err = c.post_json::<_, serde_json::Value>(&format!("{base}/x"), &[], &serde_json::json!({})).unwrap_err();
    assert_eq!(
        err,
        HttpError::Status { status: 429, body: "{\"error\":{\"message\":\"rate limited\"}}".into(), retry_after: None }
    );
    match c.get_json::<serde_json::Value>(&format!("{base}/big"), &[]).unwrap_err() {
        HttpError::Status { status: 500, body, .. } => assert_eq!(body.len(), 2048),
        other => panic!("{other:?}"),
    }

    // The same through the stream path.
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&HttpConfig::streaming(), req(format!("{base}/x"), Wire::Anthropic), tx);
    let ev = collect(&rx);
    h.join();
    assert!(matches!(ev.as_slice(), [StreamEvent::Error(HttpError::Status { status: 429, .. })]));
}

#[test]
fn json_round_trip_and_bad_json() {
    let base = serve(|mut conn, head| {
        let body = if head.contains("/bad") {
            "<html>".to_string()
        } else {
            // Echo that the request body arrived.
            let sent = head.split("\r\n\r\n").nth(1).unwrap_or("");
            format!("{{\"got\":{sent}}}")
        };
        let resp = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        conn.write_all(resp.as_bytes()).unwrap();
    });
    let c = HttpClient::new(&HttpConfig::default());
    let v: serde_json::Value =
        c.post_json(&format!("{base}/ok"), &[("x-test", "1")], &serde_json::json!({"a": 1})).unwrap();
    assert_eq!(v["got"]["a"], 1);
    let e = c.get_json::<serde_json::Value>(&format!("{base}/bad"), &[]).unwrap_err();
    assert!(matches!(e, HttpError::Protocol(_)), "{e:?}");
}

#[test]
fn connection_refused_is_network_error() {
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let c = HttpClient::new(&HttpConfig::default());
    let e = c.get_json::<serde_json::Value>(&format!("http://127.0.0.1:{port}/"), &[]).unwrap_err();
    assert!(matches!(e, HttpError::Network(_)), "{e:?}");
}

#[test]
fn stream_cut_before_done_is_error() {
    let base = serve(|mut conn, _| {
        sse_head(&mut conn);
        write_chunk(&mut conn, b"data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n\n").unwrap();
        // Drop without the final chunk or [DONE].
    });
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&HttpConfig::streaming(), req(format!("{base}/"), Wire::OpenAiChat), tx);
    let ev = collect(&rx);
    h.join();
    assert_eq!(deltas(&ev), ["a"]);
    assert!(matches!(ev.last(), Some(StreamEvent::Error(HttpError::Network(_) | HttpError::Protocol(_)))));
}

#[test]
fn dropped_receiver_stops_the_worker() {
    let base = serve(|mut conn, _| {
        sse_head(&mut conn);
        loop {
            if write_chunk(&mut conn, b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n").is_err() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
    });
    let (tx, rx) = mpsc::channel();
    let h = spawn_stream_channel(&HttpConfig::streaming(), req(format!("{base}/"), Wire::OpenAiChat), tx);
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    drop(rx);
    let t = Instant::now();
    while !h.is_finished() {
        assert!(t.elapsed() < Duration::from_millis(500));
        thread::sleep(Duration::from_millis(5));
    }
    h.join();
}
