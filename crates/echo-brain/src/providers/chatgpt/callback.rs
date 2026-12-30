//! The loopback listener of one sign-in: waits for `/auth/callback`, then closes.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use echo_core::i18n::tr;

use super::oauth::{parse_query, query_get};
use crate::http::CancelToken;
use crate::providers::error::ProviderError;

const POLL: Duration = Duration::from_millis(25);
const READ_STEP: Duration = Duration::from_millis(250);
/// How long one connection may take to send its request.
const REQUEST_TIME: Duration = Duration::from_secs(2);
const REQUEST_MAX: usize = 16 * 1024;

/// Returns the callback query. Takes the listener, so it is closed on every way out.
pub(super) fn wait(
    listener: TcpListener,
    state: &str,
    timeout: Duration,
    cancel: &CancelToken,
) -> Result<Vec<(String, String)>, ProviderError> {
    let network = |e: std::io::Error| ProviderError::Network(e.to_string());
    listener.set_nonblocking(true).map_err(network)?;
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.is_cancelled() {
            return Err(ProviderError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(ProviderError::Timeout);
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                if let Some(query) = serve(&mut stream, state, cancel) {
                    return Ok(query);
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(POLL),
            Err(e) => return Err(network(e)),
        }
    }
}

/// The request head of one connection, or nothing if it never completes.
fn read_head(stream: &mut TcpStream, cancel: &CancelToken) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(READ_STEP)).ok()?;
    stream.set_write_timeout(Some(REQUEST_TIME)).ok()?;
    let started = Instant::now();
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if cancel.is_cancelled() || started.elapsed() >= REQUEST_TIME || head.len() >= REQUEST_MAX {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => head.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => return None,
        }
    }
    Some(String::from_utf8_lossy(&head).into_owned())
}

fn serve(stream: &mut TcpStream, expected_state: &str, cancel: &CancelToken) -> Option<Vec<(String, String)>> {
    let head = read_head(stream, cancel)?;
    let mut line = head.lines().next()?.split_whitespace();
    let (method, target) = (line.next()?, line.next()?);
    let (path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    if method != "GET" || path != "/auth/callback" {
        respond(stream, "404 Not Found", "text/plain", "Not Found");
        return None;
    }
    let query = parse_query(raw_query);
    let error = query_get(&query, "error").unwrap_or("").trim();
    let (status, message) = if error == "access_denied" {
        ("200 OK", tr("Sign-in cancelled."))
    } else if !error.is_empty() || query_get(&query, "state") != Some(expected_state) {
        ("400 Bad Request", tr("Authorization failed."))
    } else {
        ("200 OK", tr("Signed in. You can return to Echo."))
    };
    respond(stream, status, "text/html", &page(message));
    Some(query)
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    // The browser may have gone; the sign-in goes on either way.
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

/// `message` is one of our own strings, never request text.
fn page(message: &str) -> String {
    let text = message.replace('&', "&amp;").replace('<', "&lt;");
    format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>Echo — ChatGPT</title></head><body><p>{text}</p></body></html>")
}
