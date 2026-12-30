//! Antigravity local language-server quota discovery (strictly loopback 127.0.0.1).

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use native_tls::TlsConnector;
use serde::Deserialize;
use serde_json::Value;

use super::{make_window, parse_rfc3339_unix, pick, unavailable, QuotaEnv, QuotaHttp, QuotaProvider, Snapshot};
use crate::http::CancelToken;

const REQUEST_BODY: &[u8] = br#"{"metadata":{"ideName":"antigravity","extensionName":"antigravity","locale":"en"}}"#;
const ENDPOINT_PATH: &str = "/exa.language_server_pb.LanguageServerService/GetUserStatus";
const MAX_BODY_BYTES: usize = 2 << 20;

/// Loopback-only HTTP/HTTPS transport: refuses non-127.0.0.1 hosts, disables proxies,
/// accepts local self-signed certs on 127.0.0.1, and never follows redirects.
#[derive(Debug, Default)]
pub struct LoopbackQuotaHttp;

impl QuotaHttp for LoopbackQuotaHttp {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        cancel: &CancelToken,
    ) -> Result<(u16, Vec<u8>), String> {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let (tls, port, path) = parse_loopback_url(url)?;
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| e.to_string())?;
        let timeout = Some(Duration::from_millis(2500));
        let _ = stream.set_read_timeout(timeout);
        let _ = stream.set_write_timeout(timeout);

        let payload = body.unwrap_or(&[]);
        let mut raw_req = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n",
            payload.len()
        );
        for (k, v) in headers {
            if !k.contains(['\r', '\n']) && !v.contains(['\r', '\n']) {
                raw_req.push_str(&format!("{k}: {v}\r\n"));
            }
        }
        raw_req.push_str("\r\n");

        let mut buf = Vec::new();
        if tls {
            let connector =
                TlsConnector::builder().danger_accept_invalid_certs(true).build().map_err(|e| e.to_string())?;
            let mut tls_stream = connector.connect("127.0.0.1", stream).map_err(|e| e.to_string())?;
            tls_stream.write_all(raw_req.as_bytes()).map_err(|e| e.to_string())?;
            if !payload.is_empty() {
                tls_stream.write_all(payload).map_err(|e| e.to_string())?;
            }
            tls_stream.flush().map_err(|e| e.to_string())?;
            (&mut tls_stream).take(MAX_BODY_BYTES as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        } else {
            let mut tcp = stream;
            tcp.write_all(raw_req.as_bytes()).map_err(|e| e.to_string())?;
            if !payload.is_empty() {
                tcp.write_all(payload).map_err(|e| e.to_string())?;
            }
            tcp.flush().map_err(|e| e.to_string())?;
            (&mut tcp).take(MAX_BODY_BYTES as u64).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        }

        parse_http_response(&buf)
    }
}

pub fn parse_loopback_url(url: &str) -> Result<(bool, u16, &str), String> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("unsupported scheme".into());
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let Some((host, port_str)) = authority.split_once(':') else {
        return Err("missing port".into());
    };
    if host != "127.0.0.1" {
        return Err("non-loopback target".into());
    }
    let port: u16 = port_str.parse().map_err(|_| "invalid port".to_string())?;
    Ok((tls, port, path))
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return Err("malformed HTTP response".into());
    };
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| "invalid HTTP header".to_string())?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or_else(|| "missing status line".to_string())?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "invalid status code".to_string())?;
    let chunked = lines.any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
        })
    });
    let body = &raw[split + 4..];
    let decoded = if chunked { decode_chunked(body)? } else { body.to_vec() };
    Ok((status, decoded))
}

fn decode_chunked(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
        let size_hex = std::str::from_utf8(&data[..pos]).map_err(|_| "bad chunk header".to_string())?;
        let size_str = size_hex.split(';').next().unwrap_or("").trim();
        let len = usize::from_str_radix(size_str, 16).map_err(|_| "bad chunk size".to_string())?;
        data = &data[pos + 2..];
        if len == 0 {
            break;
        }
        if data.len() < len {
            out.extend_from_slice(data);
            break;
        }
        out.extend_from_slice(&data[..len]);
        data = &data[len..];
        if let Some(rest) = data.strip_prefix(b"\r\n") {
            data = rest;
        }
    }
    Ok(out)
}

pub struct AntigravityQuotaProvider {
    env: QuotaEnv,
    active: Mutex<String>,
}

impl AntigravityQuotaProvider {
    pub fn new(env: QuotaEnv) -> Self {
        Self { env, active: Mutex::new(String::new()) }
    }

    pub fn with_loopback_http(mut env: QuotaEnv) -> Self {
        env.http = std::sync::Arc::new(LoopbackQuotaHttp);
        Self::new(env)
    }

    fn hub_files(&self) -> Vec<PathBuf> {
        let dir = self.env.home_dir.join(".gemini").join("antigravity").join("daemon");
        let Ok(entries) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut files: Vec<(PathBuf, SystemTime)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("hub_") && name.ends_with(".json") {
                    let mtime = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                    Some((e.path(), mtime))
                } else {
                    None
                }
            })
            .collect();
        files.sort_by_key(|a| std::cmp::Reverse(a.1));
        files.into_iter().map(|(p, _)| p).collect()
    }
}

#[derive(Deserialize)]
struct HubFile {
    #[serde(default)]
    pid: u32,
    #[serde(rename = "csrfToken", default)]
    csrf: String,
    #[serde(rename = "httpPort", default)]
    http_port: i32,
    #[serde(rename = "httpsPort", default)]
    https_port: i32,
}

impl QuotaProvider for AntigravityQuotaProvider {
    fn fetch(&self, cancel: &CancelToken) -> Snapshot {
        let fallback = unavailable(
            "gemini",
            pick(
                &self.env.lang,
                "Antigravity is not running or quota data unavailable",
                "Antigravity не запущено або дані квоти недоступні",
            ),
        );
        let active_target = self.active.lock().map(|g| g.clone()).unwrap_or_default();

        for path in self.hub_files() {
            if cancel.is_cancelled() {
                break;
            }
            let Ok(data) = fs::read(&path) else {
                continue;
            };
            let Ok(hub) = serde_json::from_slice::<HubFile>(&data) else {
                continue;
            };
            if hub.csrf.is_empty() || !(self.env.alive)(hub.pid) {
                continue;
            }
            let mut targets = Vec::new();
            for port in [hub.https_port, hub.http_port] {
                if (1..=65535).contains(&port) {
                    for scheme in ["https", "http"] {
                        let target = format!("{scheme}://127.0.0.1:{port}");
                        if target == active_target {
                            targets.insert(0, target);
                        } else {
                            targets.push(target);
                        }
                    }
                }
            }

            let headers = [
                ("Content-Type", "application/json"),
                ("Connect-Protocol-Version", "1"),
                ("X-Codeium-Csrf-Token", hub.csrf.as_str()),
            ];
            for target in targets {
                if cancel.is_cancelled() {
                    break;
                }
                let url = format!("{target}{ENDPOINT_PATH}");
                if parse_loopback_url(&url).is_err() {
                    continue;
                }
                if let Ok((200, body)) = self.env.http.request("POST", &url, &headers, Some(REQUEST_BODY), cancel) {
                    let candidate = parse_antigravity(&body, (self.env.now_unix)(), &self.env.lang);
                    if candidate.available {
                        if let Ok(mut g) = self.active.lock() {
                            *g = target;
                        }
                        return candidate;
                    }
                }
            }
        }
        if let Ok(mut g) = self.active.lock() {
            g.clear();
        }
        fallback
    }
}

#[derive(Deserialize)]
struct AgPayload {
    #[serde(rename = "userStatus")]
    user_status: Option<AgUserStatus>,
}

#[derive(Deserialize)]
struct AgUserStatus {
    #[serde(rename = "cascadeModelConfigData")]
    config: Option<AgConfigData>,
}

#[derive(Deserialize)]
struct AgConfigData {
    #[serde(rename = "clientModelConfigs", default)]
    models: Vec<AgModelConfig>,
}

#[derive(Deserialize)]
struct AgModelConfig {
    #[serde(default)]
    label: String,
    #[serde(rename = "modelOrAlias")]
    model_or_alias: Option<AgModelAlias>,
    #[serde(rename = "model_or_alias")]
    snake_model_or_alias: Option<AgModelAlias>,
    #[serde(rename = "quotaInfo")]
    quota_info: Option<AgQuota>,
    #[serde(rename = "quota_info")]
    snake_quota_info: Option<AgQuota>,
}

#[derive(Deserialize)]
struct AgModelAlias {
    model: Option<Value>,
}

#[derive(Deserialize)]
struct AgQuota {
    #[serde(rename = "remainingFraction")]
    remaining_fraction: Option<f64>,
    #[serde(rename = "remaining_fraction")]
    snake_remaining_fraction: Option<f64>,
    #[serde(rename = "resetTime")]
    reset_time: Option<String>,
    #[serde(rename = "reset_time")]
    snake_reset_time: Option<String>,
}

pub fn parse_antigravity(raw: &[u8], now_unix: i64, lang: &str) -> Snapshot {
    let mut s =
        unavailable("gemini", pick(lang, "Antigravity quota data unavailable", "Дані квоти Antigravity недоступні"));
    let Ok(payload) = serde_json::from_slice::<AgPayload>(raw) else {
        return s;
    };
    let Some(models) = payload.user_status.and_then(|u| u.config).map(|c| c.models) else {
        return s;
    };
    for m in models {
        let Some(q) = m.quota_info.or(m.snake_quota_info) else {
            continue;
        };
        let Some(remaining) = q.remaining_fraction.or(q.snake_remaining_fraction) else {
            continue;
        };
        let reset = q
            .reset_time
            .as_deref()
            .and_then(parse_rfc3339_unix)
            .or_else(|| q.snake_reset_time.as_deref().and_then(parse_rfc3339_unix));
        let raw_id = m.model_or_alias.and_then(|a| a.model).or_else(|| m.snake_model_or_alias.and_then(|a| a.model));
        let mut id = match raw_id {
            Some(Value::String(text)) => text,
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        if id.is_empty() {
            id = m.label.clone();
        }
        if id.is_empty() {
            continue;
        }
        let label = if m.label.is_empty() { id.clone() } else { m.label };
        s.windows.push(make_window(id, label, 100.0 - remaining * 100.0, reset, now_unix));
    }
    s.windows.sort_by(|a, b| a.id.cmp(&b.id));
    s.available = !s.windows.is_empty();
    if s.available {
        s.updated_at_unix = Some(now_unix);
        s.error.clear();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;

    const TEST_NOW: i64 = 1_794_916_800;

    #[test]
    fn antigravity_parser_port_of_go_test() {
        let raw = br#"{"userStatus":{"cascadeModelConfigData":{"clientModelConfigs":[{"label":"Gemini A","modelOrAlias":{"model":"a"},"quotaInfo":{"remainingFraction":0.35,"resetTime":"2026-11-18T00:00:00Z"}},{"label":"No quota","modelOrAlias":{"model":"missing"}},{"label":"Gemini B","model_or_alias":{"model":"b"},"quota_info":{"remaining_fraction":0}}]}}}"#;
        let s = parse_antigravity(raw, TEST_NOW, "en");
        assert!(s.available);
        assert_eq!(s.windows.len(), 2);
        assert_eq!(s.windows[0].remaining_pct, 35.0);
        assert!(s.windows[1].exhausted);

        let absent = br#"{"userStatus":{"cascadeModelConfigData":{"clientModelConfigs":[{"label":"absent"}]}}}"#;
        assert!(!parse_antigravity(absent, TEST_NOW, "en").available);
    }

    #[test]
    fn antigravity_discovery_port_of_go_test() {
        struct FakeHttp {
            calls: Mutex<Vec<String>>,
        }
        impl QuotaHttp for FakeHttp {
            fn request(
                &self,
                _method: &str,
                url: &str,
                headers: &[(&str, &str)],
                _body: Option<&[u8]>,
                _cancel: &CancelToken,
            ) -> Result<(u16, Vec<u8>), String> {
                assert!(url.contains("127.0.0.1:1234"));
                assert!(headers.iter().any(|(k, v)| *k == "X-Codeium-Csrf-Token" && !v.is_empty()));
                let scheme = url.split("://").next().unwrap().to_string();
                self.calls.lock().unwrap().push(scheme.clone());
                if scheme == "https" {
                    return Err("no TLS".into());
                }
                Ok((
                    200,
                    br#"{"userStatus":{"cascadeModelConfigData":{"clientModelConfigs":[{"label":"model","quotaInfo":{"remainingFraction":0.6}}]}}}"#.to_vec(),
                ))
            }
        }

        let home = std::env::temp_dir().join(format!("echo-ag-disc-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let daemon = home.join(".gemini").join("antigravity").join("daemon");
        fs::create_dir_all(&daemon).unwrap();
        fs::write(daemon.join("hub_42.json"), r#"{"pid":42,"csrfToken":"fictional-csrf","httpPort":1234}"#).unwrap();

        let http = Arc::new(FakeHttp { calls: Mutex::new(Vec::new()) });
        let env = QuotaEnv {
            home_dir: home.clone(),
            http: http.clone(),
            now_unix: Arc::new(|| TEST_NOW),
            alive: Arc::new(|pid| pid == 42),
            lang: "en".into(),
        };
        let p = AntigravityQuotaProvider::new(env.clone());
        assert!(p.fetch(&CancelToken::new()).available);
        assert_eq!(http.calls.lock().unwrap().as_slice(), ["https", "http"]);

        http.calls.lock().unwrap().clear();
        assert!(p.fetch(&CancelToken::new()).available);
        assert_eq!(http.calls.lock().unwrap().as_slice(), ["http"]);

        // Stale PID must not be contacted.
        let dead = AntigravityQuotaProvider::new(QuotaEnv { alive: Arc::new(|_| false), ..env });
        http.calls.lock().unwrap().clear();
        assert!(!dead.fetch(&CancelToken::new()).available);
        assert!(http.calls.lock().unwrap().is_empty());

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn loopback_restriction_and_no_redirect_port_of_go_test() {
        let client = LoopbackQuotaHttp;
        assert!(client.request("GET", "https://example.invalid:443/", &[], None, &CancelToken::new()).is_err());

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            if let Ok((mut conn, _)) = listener.accept() {
                let mut req_buf = [0u8; 512];
                let _ = conn.read(&mut req_buf);
                let _ = conn
                    .write_all(b"HTTP/1.1 302 Found\r\nLocation: http://example.invalid/\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let url = format!("http://127.0.0.1:{}/test", addr.port());
        let (status, _) = client.request("GET", &url, &[], None, &CancelToken::new()).unwrap();
        assert_eq!(status, 302);
        handle.join().unwrap();
    }
}
