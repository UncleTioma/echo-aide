use std::time::Duration;

use serde_json::Value;

use crate::http::HttpError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// 401/403, bad or missing key, not signed in.
    Auth(String),
    /// 429 and quota exhaustion. `hard` means waiting will not help
    /// (billing, plan limit); otherwise retry after `retry_after`.
    RateLimited {
        retry_after: Option<Duration>,
        metric: Option<String>,
        hard: bool,
        message: String,
    },
    /// 400/404/413/422: the request itself is wrong (model, size, schema).
    BadRequest(String),
    /// 5xx, including Anthropic's 529 "overloaded".
    Server {
        status: u16,
        message: String,
    },
    Network(String),
    Timeout,
    Cancelled,
    /// The answer is not what the wire format allows.
    Protocol(String),
    /// The provider cannot run here (the `claude` executable is missing).
    Unavailable(String),
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProviderError::Auth(m) => write!(f, "authentication failed: {m}"),
            ProviderError::RateLimited { retry_after, message, .. } => match retry_after {
                Some(d) => write!(f, "rate limited (retry in {}s): {message}", d.as_secs()),
                None => write!(f, "rate limited: {message}"),
            },
            ProviderError::BadRequest(m) => write!(f, "bad request: {m}"),
            ProviderError::Server { status, message } => write!(f, "server error {status}: {message}"),
            ProviderError::Network(m) => write!(f, "network error: {m}"),
            ProviderError::Timeout => f.write_str("timed out"),
            ProviderError::Cancelled => f.write_str("cancelled"),
            ProviderError::Protocol(m) => write!(f, "protocol error: {m}"),
            ProviderError::Unavailable(m) => write!(f, "unavailable: {m}"),
        }
    }
}

impl std::error::Error for ProviderError {}

impl ProviderError {
    /// Classify an HTTP answer.
    pub fn from_status(status: u16, body: &str, retry_after: Option<u64>) -> Self {
        let message = message_of_body(body);
        let lower = body.to_lowercase();
        if lower.contains("subscription_sharing_usage_limit_exceeded") {
            let retry_after = retry_after.map(Duration::from_secs);
            return ProviderError::RateLimited { retry_after, metric: None, hard: true, message };
        }
        match status {
            401 | 403 => ProviderError::Auth(message),
            // Gemini answers a wrong key with 400 API_KEY_INVALID.
            400 if lower.contains("api_key_invalid") || lower.contains("api key not valid") => {
                ProviderError::Auth(message)
            }
            402 => ProviderError::RateLimited { retry_after: None, metric: None, hard: true, message },
            429 => {
                let q = parse_quota(body);
                let hard = lower.contains("insufficient_quota") || lower.contains("billing");
                ProviderError::RateLimited {
                    retry_after: retry_after.map(Duration::from_secs).or(q.retry_after),
                    metric: q.metric,
                    hard,
                    message,
                }
            }
            408 => ProviderError::Timeout,
            400 | 404 | 405 | 409 | 413 | 415 | 422 => ProviderError::BadRequest(message),
            500..=599 => ProviderError::Server { status, message },
            _ => ProviderError::Protocol(format!("HTTP {status}: {message}")),
        }
    }

    /// Classify a transport error (also the one a stream ends with).
    pub fn from_http(e: &HttpError) -> Self {
        match e {
            HttpError::Status { status, body, retry_after } => Self::from_status(*status, body, *retry_after),
            HttpError::Network(m) => ProviderError::Network(m.clone()),
            HttpError::Timeout => ProviderError::Timeout,
            HttpError::Cancelled => ProviderError::Cancelled,
            HttpError::Protocol(m) => classify_protocol(m),
        }
    }

    /// The reverse, for errors found before any request left (so a stream can
    /// still end with its one terminal event).
    pub fn to_http(&self) -> HttpError {
        let status = |status: u16, body: &str| HttpError::Status { status, body: body.to_string(), retry_after: None };
        match self {
            ProviderError::Auth(m) => status(401, m),
            ProviderError::BadRequest(m) => status(400, m),
            ProviderError::RateLimited { message, .. } => status(429, message),
            ProviderError::Server { status: s, message } => status(*s, message),
            ProviderError::Network(m) | ProviderError::Unavailable(m) => HttpError::Network(m.clone()),
            ProviderError::Timeout => HttpError::Timeout,
            ProviderError::Cancelled => HttpError::Cancelled,
            ProviderError::Protocol(m) => HttpError::Protocol(m.clone()),
        }
    }
}

/// Errors inside a 200 stream arrive as plain text; spot the ones that mean
/// quota or sign-in so the UI can react to them.
fn classify_protocol(m: &str) -> ProviderError {
    let l = m.to_lowercase();
    let hard = l.contains("usage_limit_exceeded") || l.contains("insufficient_quota") || l.contains("usage limit");
    if hard
        || l.contains("rate_limit")
        || l.contains("rate limit")
        || l.contains("resource_exhausted")
        || l.contains("overloaded")
    {
        let metric = None;
        let retry_after = parse_quota(m).retry_after;
        return ProviderError::RateLimited { retry_after, metric, hard, message: m.to_string() };
    }
    if l.contains("invalid_user") || l.contains("invalid_api_key") || l.contains("authentication_error") {
        return ProviderError::Auth(m.to_string());
    }
    ProviderError::Protocol(m.to_string())
}

/// Best human-readable text of an error body.
pub(crate) fn message_of_body(body: &str) -> String {
    let trimmed = body.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        let e = &v["error"];
        let found = e["message"]
            .as_str()
            .or_else(|| e.as_str())
            .or_else(|| v["message"].as_str())
            .or_else(|| v["detail"].as_str());
        // OpenAI tells what is wrong with a ChatGPT plan by the code alone.
        let code = e["code"].as_str().or_else(|| v["code"].as_str());
        let code = code.filter(|c| c.starts_with("subscription_sharing_"));
        if let Some(m) = found.filter(|m| !m.is_empty()).or(code) {
            let code = code.filter(|c| !m.contains(c)).map(|c| format!("{c}: ")).unwrap_or_default();
            return (code + m).chars().take(500).collect();
        }
    }
    trimmed.chars().take(300).collect()
}

/// What an error body says about a quota (port of Go `parseGeminiQuotaError`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuotaInfo {
    pub retry_after: Option<Duration>,
    pub metric: Option<String>,
}

/// Looks for `retryDelay` / `quotaMetric` / `quotaId` anywhere in a JSON body
/// (Google RPC `details`), then for "retry in 34.5s" in plain text.
pub fn parse_quota(text: &str) -> QuotaInfo {
    let mut delay: Option<String> = None;
    let mut metric: Option<String> = None;
    let mut quota_id: Option<String> = None;
    // The text may be JSON or have JSON embedded in it.
    let mut start = 0;
    while let Some(i) = text[start..].find('{') {
        let pos = start + i;
        let mut de = serde_json::Deserializer::from_str(&text[pos..]).into_iter::<Value>();
        if let Some(Ok(v)) = de.next() {
            walk(&v, &mut delay, &mut metric, &mut quota_id);
            if delay.is_some() && metric.is_some() {
                break;
            }
        }
        start = pos + 1;
    }
    if delay.is_none() {
        delay = text_retry_delay(text);
    }
    QuotaInfo { retry_after: delay.as_deref().and_then(parse_delay), metric: metric.or(quota_id) }
}

fn walk(v: &Value, delay: &mut Option<String>, metric: &mut Option<String>, quota_id: &mut Option<String>) {
    match v {
        Value::Object(map) => {
            let take = |key: &str, slot: &mut Option<String>| {
                if slot.is_none() {
                    if let Some(s) = map.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                        *slot = Some(s.to_string());
                    }
                }
            };
            take("retryDelay", delay);
            take("quotaMetric", metric);
            take("quotaId", quota_id);
            for child in map.values() {
                walk(child, delay, metric, quota_id);
            }
        }
        Value::Array(items) => {
            for child in items {
                walk(child, delay, metric, quota_id);
            }
        }
        _ => {}
    }
}

/// "Please retry in 34.5s" (Gemini puts this in `message`).
fn text_retry_delay(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let at = lower.find("retry in ")? + "retry in ".len();
    let rest = &lower[at..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    let unit_end = rest[end..].find(|c: char| !c.is_ascii_alphabetic()).map_or(rest.len(), |p| end + p);
    Some(rest[..unit_end].to_string())
}

/// Go `time.ParseDuration` subset: number + `ms|s|m|h`, rounded up to whole seconds.
fn parse_delay(d: &str) -> Option<Duration> {
    let d = d.trim();
    let split = d.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let n: f64 = d[..split].parse().ok()?;
    let secs = match &d[split..] {
        "ms" => n / 1000.0,
        "s" => n,
        "m" => n * 60.0,
        "h" => n * 3600.0,
        _ => return None,
    };
    (secs > 0.0).then(|| Duration::from_secs(secs.ceil() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quota_from_google_details() {
        let body = r#"{"error":{"code":429,"message":"Quota exceeded","status":"RESOURCE_EXHAUSTED","details":[
            {"@type":"type.googleapis.com/google.rpc.QuotaFailure","violations":[{"quotaMetric":"generativelanguage.googleapis.com/generate_content_free_tier_requests"}]},
            {"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"34s"}]}}"#;
        let q = parse_quota(body);
        assert_eq!(q.retry_after, Some(Duration::from_secs(34)));
        assert_eq!(q.metric.as_deref(), Some("generativelanguage.googleapis.com/generate_content_free_tier_requests"));
    }

    #[test]
    fn quota_fractional_embedded_and_text() {
        // Go test: error text with JSON embedded, fractional delay rounds up.
        let q = parse_quota(
            r#"RESOURCE_EXHAUSTED: {"error":{"code":429,"details":[{"retryDelay":"1.5s","quotaMetric":"tokens_per_minute"}]}}"#,
        );
        assert_eq!(q.retry_after, Some(Duration::from_secs(2)));
        assert_eq!(q.metric.as_deref(), Some("tokens_per_minute"));
        let q = parse_quota("Please retry in 34.5s. quota");
        assert_eq!(q.retry_after, Some(Duration::from_secs(35)));
        assert_eq!(parse_quota("nothing here"), QuotaInfo::default());
    }

    #[test]
    fn quota_id_is_metric_fallback_and_units() {
        let q = parse_quota(r#"{"details":[{"quotaId":"PerDay","retryDelay":"2m"}]}"#);
        assert_eq!(q.metric.as_deref(), Some("PerDay"));
        assert_eq!(q.retry_after, Some(Duration::from_secs(120)));
        assert_eq!(parse_delay("500ms"), Some(Duration::from_secs(1)));
        assert_eq!(parse_delay("0s"), None);
        assert_eq!(parse_delay("abc"), None);
    }

    #[test]
    fn status_mapping() {
        let e = ProviderError::from_status(401, r#"{"error":{"message":"bad key"}}"#, None);
        assert_eq!(e, ProviderError::Auth("bad key".into()));
        assert!(matches!(ProviderError::from_status(403, "", None), ProviderError::Auth(_)));
        match ProviderError::from_status(
            429,
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow down"}}"#,
            Some(7),
        ) {
            ProviderError::RateLimited { retry_after, hard, message, .. } => {
                assert_eq!(retry_after, Some(Duration::from_secs(7)));
                assert!(!hard);
                assert_eq!(message, "slow down");
            }
            other => panic!("{other:?}"),
        }
        match ProviderError::from_status(429, r#"{"error":{"code":"insufficient_quota","message":"x"}}"#, None) {
            ProviderError::RateLimited { hard, retry_after, .. } => assert!(hard && retry_after.is_none()),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            ProviderError::from_status(400, r#"{"error":{"message":"no model"}}"#, None),
            ProviderError::BadRequest("no model".into())
        );
        assert!(matches!(
            ProviderError::from_status(
                400,
                r#"{"error":{"status":"INVALID_ARGUMENT","message":"API key not valid. Please pass a valid API key."}}"#,
                None
            ),
            ProviderError::Auth(_)
        ));
        assert!(matches!(ProviderError::from_status(500, "oops", None), ProviderError::Server { status: 500, .. }));
        assert!(matches!(ProviderError::from_status(529, "", None), ProviderError::Server { status: 529, .. }));
        assert!(matches!(ProviderError::from_status(302, "", None), ProviderError::Protocol(_)));
    }

    #[test]
    fn http_error_mapping() {
        assert_eq!(ProviderError::from_http(&HttpError::Cancelled), ProviderError::Cancelled);
        assert_eq!(ProviderError::from_http(&HttpError::Timeout), ProviderError::Timeout);
        assert!(matches!(
            ProviderError::from_http(&HttpError::Protocol(
                "subscription_sharing_usage_limit_exceeded: Usage limit exceeded".into()
            )),
            ProviderError::RateLimited { hard: true, .. }
        ));
        assert!(matches!(
            ProviderError::from_http(&HttpError::Protocol("Overloaded".into())),
            ProviderError::RateLimited { .. }
        ));
        assert!(matches!(ProviderError::from_http(&HttpError::Protocol("boom".into())), ProviderError::Protocol(_)));
        assert!(matches!(ProviderError::from_http(&HttpError::Network("x".into())), ProviderError::Network(_)));
    }

    #[test]
    fn message_fallbacks() {
        assert_eq!(message_of_body(r#"{"detail":"nope"}"#), "nope");
        assert_eq!(message_of_body(r#"{"error":"plain"}"#), "plain");
        let not_eligible = r#"{"error":{"code":"subscription_sharing_user_not_eligible","message":"No"}}"#;
        assert_eq!(message_of_body(not_eligible), "subscription_sharing_user_not_eligible: No");
        assert_eq!(message_of_body("  <html>x</html> "), "<html>x</html>");
    }
}
