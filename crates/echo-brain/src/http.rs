//! Small blocking HTTP client over `ureq`.
//!
//! Nothing here logs request bodies or header values; error text is built
//! from status codes and a short response snippet only.

mod socket;

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectProxyConnector, ConnectionDetails, Connector, NativeTlsConnector, NextTimeout, TcpConnector,
    Transport,
};

/// Longest response-body snippet kept in a [`HttpError::Status`].
pub const BODY_SNIPPET_MAX: usize = 2048;
/// Cap for a non-streaming response body.
const BODY_MAX: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// Non-2xx answer. `body` is at most [`BODY_SNIPPET_MAX`] bytes;
    /// `retry_after` is the `Retry-After` header in seconds, if it had one.
    Status { status: u16, body: String, retry_after: Option<u64> },
    /// DNS, connect, TLS, reset and similar.
    Network(String),
    /// Connect, idle-read or total timeout expired.
    Timeout,
    /// The caller cancelled the request.
    Cancelled,
    /// The answer arrived but is not what the wire format allows.
    Protocol(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::Status { status, body, .. } => write!(f, "HTTP {status}: {body}"),
            HttpError::Network(m) => write!(f, "network error: {m}"),
            HttpError::Timeout => f.write_str("timed out"),
            HttpError::Cancelled => f.write_str("cancelled"),
            HttpError::Protocol(m) => write!(f, "protocol error: {m}"),
        }
    }
}

impl std::error::Error for HttpError {}

#[derive(Debug, Clone)]
pub struct HttpConfig {
    pub connect_timeout: Duration,
    /// Longest silence while waiting for response bytes (also first byte).
    pub idle_timeout: Duration,
    /// Hard limit for the whole call; `None` for streams.
    pub total_timeout: Option<Duration>,
    pub user_agent: String,
    /// Refuses plain HTTP, also when an HTTPS answer redirects to it.
    pub https_only: bool,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(60),
            total_timeout: Some(Duration::from_secs(120)),
            user_agent: format!("Echo/{}", env!("CARGO_PKG_VERSION")),
            https_only: false,
        }
    }
}

impl HttpConfig {
    /// Defaults for a long-lived SSE stream: no total limit, only idle.
    pub fn streaming() -> Self {
        Self { total_timeout: None, ..Self::default() }
    }

    /// The user's request timeout. It limits silence, not how long an answer takes, and only adds
    /// to our own patience: the 12 s old Echo kept by default were never meant so short.
    pub fn wait_at_least(&mut self, secs: i32) {
        const LONGEST: u64 = 3600;
        let asked = Duration::from_secs(u64::try_from(secs).unwrap_or(0).min(LONGEST));
        self.idle_timeout = self.idle_timeout.max(asked);
    }
}

/// Shared cancellation switch. Cloneable. Blocked reads notice it within
/// [`POLL_SLICE`] (see [`CancelAware`]).
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }
}

/// How often a blocked socket read looks at the cancel flag. Windows does not
/// wake a blocked `recv` on `shutdown()`, so we read in short slices instead.
const POLL_SLICE: Duration = Duration::from_millis(50);

/// Transport wrapper placed right above the TCP socket (below TLS, so a slice
/// timeout never lands in the middle of a TLS record). It turns one long
/// blocking read into short ones and re-checks the cancel flag between them.
struct CancelAware {
    inner: Box<dyn Transport>,
    token: CancelToken,
}

impl std::fmt::Debug for CancelAware {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CancelAware").finish_non_exhaustive()
    }
}

fn cancelled_error() -> ureq::Error {
    ureq::Error::Io(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "cancelled"))
}

impl Transport for CancelAware {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        if self.token.is_cancelled() {
            return Err(cancelled_error());
        }
        self.inner.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let budget = timeout.for_read();
        let started = std::time::Instant::now();
        loop {
            if self.token.is_cancelled() {
                return Err(cancelled_error());
            }
            let left = if budget.after.is_not_happening() {
                POLL_SLICE
            } else {
                let spent = started.elapsed();
                if spent >= *budget.after {
                    return Err(ureq::Error::Timeout(budget.reason));
                }
                (*budget.after - spent).min(POLL_SLICE)
            };
            let slice = NextTimeout { after: left.into(), reason: budget.reason, per_read: None, per_write: None };
            match self.inner.await_input(slice) {
                Err(ureq::Error::Timeout(_)) => continue,
                other => return other,
            }
        }
    }

    fn is_open(&mut self) -> bool {
        self.inner.is_open()
    }

    fn is_tls(&self) -> bool {
        self.inner.is_tls()
    }
}

#[derive(Debug)]
struct CancelConnector {
    token: CancelToken,
    opened: Arc<AtomicUsize>,
}

impl<In: Transport> Connector<In> for CancelConnector {
    type Out = Box<dyn Transport>;

    fn connect(&self, _details: &ConnectionDetails, chained: Option<In>) -> Result<Option<Self::Out>, ureq::Error> {
        self.opened.fetch_add(usize::from(chained.is_some()), Ordering::SeqCst);
        Ok(chained.map(|t| Box::new(CancelAware { inner: t.boxed(), token: self.token.clone() }) as Box<dyn Transport>))
    }
}

/// One client = one agent = one cancel token. Create a client per streamed
/// request so cancelling it cannot touch other calls.
pub struct HttpClient {
    agent: ureq::Agent,
    token: CancelToken,
    cfg: HttpConfig,
    /// The proxy of the last request with its agent, for as long as it stays the same.
    proxied: Mutex<Option<(ureq::Proxy, ureq::Agent)>>,
    find_proxy: FindProxy,
    /// Connections made so far.
    opened: Arc<AtomicUsize>,
    /// Sending stops at once too; see [`socket`].
    stoppable: bool,
}

type FindProxy = fn(&ureq::http::Uri) -> Result<Option<ureq::Proxy>, HttpError>;

/// Status, first byte of `Content-Range`, `Content-Length`, and the unread body.
pub type RangeAnswerWithLength = (u16, Option<u64>, Option<u64>, Box<dyn Read + Send>);
/// Status, first byte of `Content-Range`, and the unread body.
pub type RangeAnswer = (u16, Option<u64>, Box<dyn Read + Send>);

impl HttpClient {
    pub fn new(cfg: &HttpConfig) -> Self {
        Self::with_token(cfg, CancelToken::new())
    }

    /// Like [`HttpClient::new`] but bound to a caller-owned cancel token.
    pub fn with_token(cfg: &HttpConfig, token: CancelToken) -> Self {
        Self::build(cfg, token, false)
    }

    /// A client for long uploads: [`HttpClient::shutdown`] also ends one the server does not read.
    pub(crate) fn stoppable(cfg: &HttpConfig, token: CancelToken) -> Self {
        Self::build(cfg, token, true)
    }

    fn build(cfg: &HttpConfig, token: CancelToken, stoppable: bool) -> Self {
        let opened = Arc::default();
        let agent = Self::agent(cfg, &token, &opened, stoppable, None);
        let find_proxy = crate::proxy::find;
        Self { agent, token, cfg: cfg.clone(), proxied: Mutex::default(), find_proxy, opened, stoppable }
    }

    fn agent(
        cfg: &HttpConfig,
        token: &CancelToken,
        opened: &Arc<AtomicUsize>,
        stoppable: bool,
        proxy: Option<ureq::Proxy>,
    ) -> ureq::Agent {
        let config = ureq::Agent::config_builder()
            .proxy(proxy)
            .http_status_as_error(false)
            .timeout_connect(Some(cfg.connect_timeout))
            .timeout_per_read(Some(cfg.idle_timeout))
            .timeout_global(cfg.total_timeout)
            .user_agent(cfg.user_agent.clone())
            .https_only(cfg.https_only)
            // Windows' own trust store: ureq's default (WebPki) turns the system roots off, and
            // without the webpki-roots feature no root is left, so every HTTPS call failed.
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .build();
        // Same chain as ureq's DefaultConnector minus SOCKS, plus our wrapper.
        let connector =
            ().chain(ConnectProxyConnector::default())
                .chain(socket::StoppableTcp(stoppable.then(|| token.clone())))
                .chain(TcpConnector::default())
                .chain(CancelConnector { token: token.clone(), opened: opened.clone() })
                .chain(NativeTlsConnector::default());
        ureq::Agent::with_parts(config, connector, DefaultResolver::default())
    }

    /// The agent for `url`, and the proxy it goes through as `host:port`.
    fn agent_for(&self, url: &str) -> Result<(ureq::Agent, Option<String>), HttpError> {
        // A wrong address is reported by the request itself.
        let Ok(uri) = url.parse() else { return Ok((self.agent.clone(), None)) };
        let Some(proxy) = (self.find_proxy)(&uri)? else { return Ok((self.agent.clone(), None)) };
        let at = format!("{}:{}", proxy.host(), proxy.port());
        let mut kept = self.proxied.lock().unwrap_or_else(|e| e.into_inner());
        if kept.as_ref().is_none_or(|(p, _)| *p != proxy) {
            *kept =
                Some((proxy.clone(), Self::agent(&self.cfg, &self.token, &self.opened, self.stoppable, Some(proxy))));
        }
        let agent = kept.as_ref().map_or(&self.agent, |(_, agent)| agent).clone();
        Ok((agent, Some(at)))
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.token.clone()
    }

    /// Cancels and closes every connection at once.
    pub fn shutdown(&self) {
        self.token.cancel();
        self.agent.clone().shutdown();
        let kept = self.proxied.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((_, agent)) = kept {
            agent.shutdown();
        }
    }

    pub(crate) fn connections_opened(&self) -> usize {
        self.opened.load(Ordering::SeqCst)
    }

    /// Whether requests to `url` go through a proxy now.
    pub fn uses_proxy(&self, url: &str) -> bool {
        self.agent_for(url).is_ok_and(|(_, proxy)| proxy.is_some())
    }

    /// One exchange with any status and without redirects: GET, or POST of exactly `upload.0`
    /// bytes read from `upload.1` as they are sent.
    pub(crate) fn exchange(
        &self,
        url: &str,
        upload: Option<(u64, &mut dyn Read)>,
    ) -> Result<ureq::http::Response<ureq::Body>, HttpError> {
        if self.token.is_cancelled() {
            return Err(HttpError::Cancelled);
        }
        let (agent, proxy) = self.agent_for(url)?;
        let result = match upload {
            Some((len, body)) => agent
                .post(url)
                .content_type("application/octet-stream")
                .header("Content-Length", len.to_string())
                .config()
                .max_redirects(0)
                .build()
                .send(ureq::SendBody::from_reader(body)),
            None => agent.get(url).config().max_redirects(0).build().call(),
        };
        result.map_err(|e| self.map_ureq(e, proxy.as_deref()))
    }

    /// One GET that hands back any status, redirects too.
    pub(crate) fn get_once(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<ureq::http::Response<ureq::Body>, HttpError> {
        let (agent, proxy) = self.agent_for(url)?;
        let mut req = agent.get(url).config().max_redirects(0).build();
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        req.call().map_err(|e| self.map_ureq(e, proxy.as_deref()))
    }

    /// POST a JSON body, parse a JSON answer.
    pub fn post_json<B: Serialize, R: DeserializeOwned>(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &B,
    ) -> Result<R, HttpError> {
        let bytes = serde_json::to_vec(body).map_err(|e| HttpError::Protocol(e.to_string()))?;
        let reader = self.send(Some((bytes, "application/json")), url, headers)?;
        self.parse_json(reader)
    }

    /// POST `application/x-www-form-urlencoded` (OAuth token endpoints),
    /// parse a JSON answer.
    pub fn post_form<R: DeserializeOwned>(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        fields: &[(&str, &str)],
    ) -> Result<R, HttpError> {
        let reader =
            self.send(Some((form_encode(fields).into_bytes(), "application/x-www-form-urlencoded")), url, headers)?;
        self.parse_json(reader)
    }

    /// POST `application/x-www-form-urlencoded`, ignoring any response body.
    pub fn post_form_empty(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        fields: &[(&str, &str)],
    ) -> Result<(), HttpError> {
        self.send(Some((form_encode(fields).into_bytes(), "application/x-www-form-urlencoded")), url, headers)?;
        Ok(())
    }

    pub fn get_json<R: DeserializeOwned>(&self, url: &str, headers: &[(&str, &str)]) -> Result<R, HttpError> {
        let reader = self.send(None, url, headers)?;
        self.parse_json(reader)
    }

    pub fn get_bytes(&self, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, HttpError> {
        let reader = self.send(None, url, headers)?;
        let mut buf = Vec::new();
        reader.take(BODY_MAX).read_to_end(&mut buf).map_err(|e| self.map_io(&e))?;
        Ok(buf)
    }

    /// POST a JSON body and hand back the raw body reader of a 2xx answer
    /// (used for SSE). Non-2xx becomes [`HttpError::Status`].
    pub fn post_json_stream<B: Serialize>(
        &self,
        url: &str,
        headers: &[(&str, &str)],
        body: &B,
    ) -> Result<Box<dyn Read + Send>, HttpError> {
        let bytes = serde_json::to_vec(body).map_err(|e| HttpError::Protocol(e.to_string()))?;
        self.send(Some((bytes, "application/json")), url, headers)
    }

    /// GET that asks for `bytes=offset-` and hands back any status, for resumable downloads.
    pub fn get_range(&self, url: &str, offset: u64) -> Result<RangeAnswer, HttpError> {
        let (status, start, _, body) = self.get_range_with_length(url, offset)?;
        Ok((status, start, body))
    }

    /// GET that asks for `bytes=offset-` and returns status, range start, and `Content-Length`.
    pub fn get_range_with_length(&self, url: &str, offset: u64) -> Result<RangeAnswerWithLength, HttpError> {
        if self.token.is_cancelled() {
            return Err(HttpError::Cancelled);
        }
        let (agent, proxy) = self.agent_for(url)?;
        let mut req = agent.get(url);
        if offset > 0 {
            req = req.header("Range", format!("bytes={offset}-"));
        }
        let resp = req.call().map_err(|e| self.map_ureq(e, proxy.as_deref()))?;
        let status = resp.status().as_u16();
        let start = resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|v| v.split('-').next())
            .and_then(|v| v.trim().parse().ok());
        let content_length =
            resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
        Ok((status, start, content_length, Box::new(resp.into_body().into_reader())))
    }

    fn send(
        &self,
        body: Option<(Vec<u8>, &str)>,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Box<dyn Read + Send>, HttpError> {
        if self.token.is_cancelled() {
            return Err(HttpError::Cancelled);
        }
        let (agent, proxy) = self.agent_for(url)?;
        let result = match body {
            Some((bytes, content_type)) => {
                let mut req = agent.post(url).content_type(content_type);
                for (k, v) in headers {
                    req = req.header(*k, *v);
                }
                req.send(&bytes[..])
            }
            None => {
                let mut req = agent.get(url);
                for (k, v) in headers {
                    req = req.header(*k, *v);
                }
                req.call()
            }
        };
        let resp = result.map_err(|e| self.map_ureq(e, proxy.as_deref()))?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|s| *s >= 0.0)
            .map(|s| s.ceil() as u64);
        let mut reader = resp.into_body().into_reader();
        if (200..300).contains(&status) {
            return Ok(Box::new(reader));
        }
        let mut snippet = Vec::new();
        // The error body is best effort; a failed read leaves what we have.
        let _ = (&mut reader).take(BODY_SNIPPET_MAX as u64).read_to_end(&mut snippet);
        Err(HttpError::Status { status, body: snippet_text(&snippet), retry_after })
    }

    fn parse_json<R: DeserializeOwned>(&self, reader: Box<dyn Read + Send>) -> Result<R, HttpError> {
        let mut buf = Vec::new();
        reader.take(BODY_MAX).read_to_end(&mut buf).map_err(|e| self.map_io(&e))?;
        serde_json::from_slice(&buf).map_err(|e| HttpError::Protocol(format!("bad JSON: {e}")))
    }

    fn map_ureq(&self, e: ureq::Error, proxy: Option<&str>) -> HttpError {
        if self.token.is_cancelled() {
            return HttpError::Cancelled;
        }
        // The user looks for the fault at the provider unless the proxy is named.
        if let Some(at) = proxy {
            let why = match &e {
                ureq::Error::Timeout(ureq::Timeout::Connect) => Some("it does not answer".to_string()),
                ureq::Error::ConnectProxyFailed(why) => Some(why.clone()),
                ureq::Error::HostNotFound => Some("its name is not found".into()),
                ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
                    Some("it is not running".into())
                }
                _ => None,
            };
            if let Some(why) = why {
                return HttpError::Network(format!("no connection through the proxy {at}: {why}"));
            }
        }
        match e {
            ureq::Error::Timeout(_) => HttpError::Timeout,
            ureq::Error::Io(io) => self.map_io(&io),
            other => HttpError::Network(redact(&other.to_string())),
        }
    }

    /// Classify a read error from a body reader.
    pub fn map_io(&self, e: &std::io::Error) -> HttpError {
        classify_io(e, self.token.is_cancelled())
    }
}

pub(crate) fn classify_io(e: &std::io::Error, cancelled: bool) -> HttpError {
    if cancelled {
        return HttpError::Cancelled;
    }
    // ureq wraps its own errors (e.g. Timeout) inside io::Error.
    if let Some(inner) = e.get_ref().and_then(|i| i.downcast_ref::<ureq::Error>()) {
        if matches!(inner, ureq::Error::Timeout(_)) {
            return HttpError::Timeout;
        }
    }
    match e.kind() {
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => HttpError::Timeout,
        _ => HttpError::Network(redact(&e.to_string())),
    }
}

/// `application/x-www-form-urlencoded` encoding (RFC 3986 unreserved kept).
fn form_encode(fields: &[(&str, &str)]) -> String {
    fn enc(s: &str, out: &mut String) {
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
    }
    let mut out = String::new();
    for (i, (k, v)) in fields.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        enc(k, &mut out);
        out.push('=');
        enc(v, &mut out);
    }
    out
}

fn snippet_text(bytes: &[u8]) -> String {
    let mut s = String::from_utf8_lossy(bytes).into_owned();
    if s.len() > BODY_SNIPPET_MAX {
        let mut cut = BODY_SNIPPET_MAX;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    redact(&s)
}

/// Blank out `key=...` / `api_key=...` query values (Gemini puts the key in
/// the URL) so they never reach logs or the UI through an error text.
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("key=") {
        let end = pos + 4;
        out.push_str(&rest[..end]);
        let tail = &rest[end..];
        let stop = tail.find(['&', ' ', '"', '\'', '\n', '\r', ')', '>']).unwrap_or(tail.len());
        if stop > 0 {
            out.push_str("***");
        }
        rest = &tail[stop..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_key_query() {
        assert_eq!(
            redact("GET https://x/y?alt=sse&key=AIzaSECRET&z=1 failed"),
            "GET https://x/y?alt=sse&key=***&z=1 failed"
        );
        assert_eq!(redact("no secrets"), "no secrets");
        assert_eq!(redact("api_key=abc"), "api_key=***");
    }

    #[test]
    fn snippet_is_capped_on_char_boundary() {
        let big = "є".repeat(BODY_SNIPPET_MAX);
        let s = snippet_text(big.as_bytes());
        assert!(s.len() <= BODY_SNIPPET_MAX);
        assert!(s.chars().all(|c| c == 'є'));
    }

    #[test]
    fn form_encoding() {
        assert_eq!(form_encode(&[("a b", "c&d"), ("k", "є")]), "a%20b=c%26d&k=%D1%94");
    }

    #[test]
    fn default_user_agent() {
        assert!(HttpConfig::default().user_agent.starts_with("Echo/"));
    }

    /// Answers one connection with `reply` and tells the first line it was asked.
    fn listen(reply: &'static str) -> (u16, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap().0;
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
            let first = lines.next().unwrap_or_default();
            let _ = lines.by_ref().find(String::is_empty);
            let _ = tx.send(first);
            let _ = stream.write_all(reply.as_bytes());
            // Inside the tunnel: the request itself.
            if reply.contains("200 Connection") {
                let _ = tx.send(lines.next().unwrap_or_default());
                let _ = lines.find(String::is_empty);
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            }
        });
        (port, rx)
    }

    thread_local!(static PROXY: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });

    /// A client that goes through `proxy`; the hosts it asks for do not exist.
    fn through(proxy: &str, connect_timeout: Duration) -> HttpClient {
        PROXY.set(proxy.into());
        let cfg = HttpConfig { connect_timeout, ..HttpConfig::default() };
        let find: FindProxy = |_| Ok(PROXY.with_borrow(|p| ureq::Proxy::new(p).ok()));
        HttpClient { find_proxy: find, ..HttpClient::new(&cfg) }
    }

    /// Enough for a proxy that answers, on a machine busy with other tests.
    const PATIENT: Duration = Duration::from_secs(10);

    #[test]
    fn a_request_goes_through_the_proxy_and_follows_its_change() {
        let (port, asked) = listen("HTTP/1.1 200 Connection established\r\n\r\n");
        let client = through(&format!("http://127.0.0.1:{port}"), PATIENT);
        let answer: serde_json::Value = client.get_json("http://service.invalid/a", &[]).unwrap();
        assert_eq!(answer, serde_json::json!({}));
        assert_eq!(asked.recv().unwrap(), "CONNECT service.invalid:80 HTTP/1.1");
        assert_eq!(asked.recv().unwrap(), "GET /a HTTP/1.1");

        let (port, asked) = listen("HTTP/1.1 200 Connection established\r\n\r\n");
        PROXY.set(format!("http://127.0.0.1:{port}"));
        client.get_bytes("http://service.invalid/b", &[]).unwrap();
        assert_eq!(asked.recv().unwrap(), "CONNECT service.invalid:80 HTTP/1.1");
    }

    #[test]
    fn a_dead_or_refusing_proxy_is_named_and_does_not_hang() {
        let failed = |proxy: &str, connect_timeout: Duration| {
            let started = std::time::Instant::now();
            let error = through(proxy, connect_timeout).get_bytes("https://service.invalid/", &[]).unwrap_err();
            assert!(started.elapsed() < connect_timeout + Duration::from_secs(5), "{:?}", started.elapsed());
            let HttpError::Network(text) = error else { panic!("{error:?}") };
            assert!(!text.contains("secret"), "{text}");
            text
        };
        let (port, _asked) = listen("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n");
        let text = failed(&format!("http://me:secret@127.0.0.1:{port}"), PATIENT);
        assert!(text.contains(&format!("127.0.0.1:{port}")) && text.contains("407"), "{text}");

        // Takes the connection and says nothing.
        let mute = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = mute.local_addr().unwrap().port();
        assert!(failed(&format!("http://127.0.0.1:{port}"), Duration::from_millis(400)).contains("does not answer"));
        // Nobody listens there any more.
        drop(mute);
        assert!(failed(&format!("http://127.0.0.1:{port}"), PATIENT).contains("no connection through the proxy"));
    }

    #[test]
    fn a_shutdown_ends_an_upload_the_server_does_not_read() {
        let deaf = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", deaf.local_addr().unwrap());
        let client = Arc::new(HttpClient::stoppable(&HttpConfig::default(), CancelToken::new()));
        let sending = client.clone();
        let upload = std::thread::spawn(move || {
            let mut endless = std::io::repeat(7);
            sending.exchange(&url, Some((1 << 40, &mut endless))).map(|_| ())
        });
        let _taken = deaf.accept().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(!upload.is_finished(), "it waits for room");
        let started = std::time::Instant::now();
        client.shutdown();
        assert_eq!(upload.join().unwrap(), Err(HttpError::Cancelled));
        assert!(started.elapsed() < Duration::from_millis(500), "{:?}", started.elapsed());
    }

    #[test]
    fn the_request_timeout_only_adds_patience_and_never_limits_a_stream() {
        for (secs, idle) in [(12, 60), (0, 60), (-5, 60), (90, 90), (i32::MAX, 3600)] {
            let mut cfg = HttpConfig::streaming();
            cfg.wait_at_least(secs);
            assert_eq!((cfg.idle_timeout.as_secs(), cfg.total_timeout), (idle, None), "{secs}");
        }
    }

    #[test]
    fn cancel_before_send_is_cancelled() {
        let c = HttpClient::new(&HttpConfig::default());
        c.cancel_token().cancel();
        let r: Result<serde_json::Value, _> = c.get_json("http://127.0.0.1:1/", &[]);
        assert_eq!(r.unwrap_err(), HttpError::Cancelled);
    }
}
