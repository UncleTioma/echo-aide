//! Fetches the update manifest and the new exe: HTTPS, or plain HTTP from this PC (tests).

use std::io::{Read, Write};
use std::time::Duration;

use echo_core::update::flow::is_allowed_url;
use echo_core::update::{CancelFlag, UpdateError, UpdateTransport};

use crate::http::{HttpClient, HttpConfig, HttpError};

/// Release notes in two languages are a few kilobytes.
const MANIFEST_MAX: u64 = 1024 * 1024;
/// GitHub needs two: from `latest` to the release, from there to its file host.
const REDIRECTS_MAX: usize = 5;

pub struct UpdateHttp;

fn failed(e: HttpError) -> UpdateError {
    UpdateError::Http(e.to_string())
}

/// The address without its query: GitHub's file host puts a signature there, which is long and no
/// business of the log.
fn shown(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or_default()
}

fn is_https(url: &str) -> bool {
    url.trim_start().to_ascii_lowercase().starts_with("https://")
}

/// Where a redirect leads. HTTPS never goes back to HTTP, not even on this PC.
fn next_hop(from: &str, location: &str) -> Result<String, UpdateError> {
    let location = location.trim();
    let (scheme, rest) = from.split_once("://").unwrap_or_default();
    let to = if location.starts_with("//") {
        format!("{scheme}:{location}")
    } else if location.starts_with('/') {
        format!("{scheme}://{}{location}", rest.split(['/', '?', '#']).next().unwrap_or_default())
    } else {
        // GitHub sends whole addresses; anything else fails the check below.
        location.to_string()
    };
    if !is_allowed_url(&to) || is_https(from) && !is_https(&to) {
        return Err(UpdateError::Http(format!("{} redirects to \"{}\", refused", shown(from), shown(&to))));
    }
    Ok(to)
}

/// The unread body of a 2xx answer and its length. Redirects are followed here and not by the HTTP
/// library, so that every hop is checked and gets the proxy meant for its host.
fn open(
    url: &str,
    headers: &[(&str, &str)],
    total: Option<Duration>,
) -> Result<(Box<dyn Read + Send>, Option<u64>), UpdateError> {
    if !is_allowed_url(url) {
        return Err(UpdateError::BadUrl(url.into()));
    }
    let mut at = url.trim().to_string();
    for _ in 0..=REDIRECTS_MAX {
        let config = HttpConfig { total_timeout: total, https_only: is_https(&at), ..HttpConfig::default() };
        let answer = HttpClient::new(&config).get_once(&at, headers).map_err(failed)?;
        let header = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok());
        match answer.status().as_u16() {
            200..=299 => {
                let length = header("content-length").and_then(|v| v.trim().parse().ok());
                return Ok((Box::new(answer.into_body().into_reader()), length));
            }
            301 | 302 | 303 | 307 | 308 => at = next_hop(&at, header("location").unwrap_or_default())?,
            404 => return Err(UpdateError::NotFound(format!("HTTP 404 at {}", shown(&at)))),
            status => return Err(UpdateError::Http(format!("HTTP {status} at {}", shown(&at)))),
        }
    }
    Err(UpdateError::Http(format!("too many redirects from {}", shown(url))))
}

impl UpdateTransport for UpdateHttp {
    fn get_bytes(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, UpdateError> {
        let (body, length) = open(url, headers, Some(Duration::from_secs(30)))?;
        let mut out = Vec::new();
        body.take(MANIFEST_MAX).read_to_end(&mut out).map_err(|e| UpdateError::Http(e.to_string()))?;
        match length {
            Some(n) if n != out.len() as u64 => Err(UpdateError::Http(format!("got {} of {n} bytes", out.len()))),
            _ => Ok(out),
        }
    }

    fn download(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        dest: &mut dyn Write,
        cancel: &CancelFlag,
        on_chunk: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Option<u64>, UpdateError> {
        let (mut body, length) = open(url, headers, None)?;
        let mut buf = vec![0; 64 * 1024];
        loop {
            if cancel.is_cancelled() {
                return Err(UpdateError::Cancelled);
            }
            let n = body.read(&mut buf).map_err(|e| UpdateError::Http(format!("download: {e}")))?;
            if n == 0 {
                return Ok(length);
            }
            dest.write_all(&buf[..n]).map_err(|e| UpdateError::Io(e.to_string()))?;
            on_chunk(n as u64, length);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers `/ok` with a body, `/short` with less than promised,
    /// `/busy` with 503, `/to?address` with a redirect there, anything else with 404. On this machine only.
    fn server() -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..n]).into_owned();
                let path = request.split(' ').nth(1);
                if let Some(to) = path.and_then(|p| p.strip_prefix("/to?")) {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    continue;
                }
                let (head, body) = match path {
                    Some("/ok") => ("200 OK\r\nContent-Length: 7", "program"),
                    Some("/short") => ("200 OK\r\nContent-Length: 100", "program"),
                    Some("/busy") => ("503 Busy\r\nContent-Length: 0", ""),
                    _ => ("404 Not Found\r\nContent-Length: 0", ""),
                };
                let _ = write!(stream, "HTTP/1.1 {head}\r\nConnection: close\r\n\r\n{body}");
            }
        });
        base
    }

    #[test]
    fn reads_this_pc_and_tells_missing_and_cut_answers_apart() {
        let base = server();
        assert_eq!(UpdateHttp.get_bytes(&format!("{base}ok"), &[]).unwrap(), b"program");
        let mut file = Vec::new();
        let get = |at: &str, file: &mut Vec<u8>| {
            UpdateHttp.download(&format!("{base}{at}"), &[], file, &CancelFlag::new(), &mut |_, _| {})
        };
        assert_eq!(get("ok", &mut file).unwrap(), Some(7));
        assert_eq!(file, b"program");
        assert!(matches!(get("gone", &mut file), Err(UpdateError::NotFound(_))));
        assert!(matches!(get("busy", &mut file), Err(UpdateError::Http(_))));
        assert!(get("short", &mut file).is_err());
        assert!(matches!(UpdateHttp.get_bytes(&format!("{base}short"), &[]), Err(UpdateError::Http(_))));
        assert!(matches!(UpdateHttp.get_bytes("http://example.com/x", &[]), Err(UpdateError::BadUrl(_))));
    }

    #[test]
    fn follows_redirects_to_another_host() {
        let first = server();
        let second = server().replace("127.0.0.1", "localhost");
        let mut file = Vec::new();
        let mut seen = Vec::new();
        let mut get = |url: String| {
            file.clear();
            seen.clear();
            let got =
                UpdateHttp.download(&url, &[], &mut file, &CancelFlag::new(), &mut |n, total| seen.push((n, total)));
            (got, file.clone(), seen.clone())
        };
        // As GitHub does it: two hops, the file at another host with a signed address.
        let (got, body, steps) = get(format!("{first}to?/to?{second}ok"));
        assert_eq!((got, body), (Ok(Some(7)), b"program".to_vec()), "the size of the file, not of the redirect");
        assert_eq!(steps, [(7, Some(7))]);
        assert_eq!(UpdateHttp.get_bytes(&format!("{first}to?{second}ok"), &[]).unwrap(), b"program");
        assert!(matches!(get(format!("{first}to?{second}gone")).0, Err(UpdateError::NotFound(_))));
        assert!(matches!(get(format!("{first}to?{second}busy")).0, Err(UpdateError::Http(_))));
        assert!(get(format!("{first}to?{second}short")).0.is_err());
        for bad in ["http://example.com/ok", "ftp://example.com/ok", "ok", ""] {
            let Err(UpdateError::Http(why)) = get(format!("{first}to?{bad}")).0 else { panic!("{bad}") };
            assert!(why.contains("refused"), "{why}");
        }
        let round = format!("{first}to?{}", "/to?".repeat(REDIRECTS_MAX));
        assert!(matches!(get(format!("{round}/ok")).0, Err(UpdateError::Http(why)) if why.contains("too many")));
    }

    #[test]
    fn every_hop_is_https() {
        let from = "https://github.com/a/b?c=1";
        assert_eq!(next_hop(from, "https://files.example/x?sig=1").unwrap(), "https://files.example/x?sig=1");
        assert_eq!(next_hop(from, "/x/y").unwrap(), "https://github.com/x/y");
        assert_eq!(next_hop(from, "//files.example/x").unwrap(), "https://files.example/x");
        for bad in ["http://files.example/x?sig=secret", "http://127.0.0.1/x", "HTTP://localhost/x", "x/y", ""] {
            let why = next_hop(from, bad).unwrap_err().to_string();
            assert!(why.contains("refused") && !why.contains("secret"), "{why}");
        }
    }

    #[test]
    fn https_never_falls_back_to_http() {
        // The client refuses before it connects anywhere.
        let client = HttpClient::new(&HttpConfig { https_only: true, ..HttpConfig::default() });
        assert!(client.get_range(&server(), 0).is_err());
    }
}
