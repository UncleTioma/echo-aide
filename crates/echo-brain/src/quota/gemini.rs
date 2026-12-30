//! Gemini rate-limit / quota-exhaustion state tracking (port of `internal/brain/gemini_quota.go`).

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::providers::parse_quota;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeminiQuotaState {
    pub limited: bool,
    pub retry_after_sec: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    pub at_unix: i64,
}

impl GeminiQuotaState {
    pub fn is_limited_at(&self, now_unix: i64) -> bool {
        if !self.limited {
            return false;
        }
        if self.retry_after_sec == 0 {
            return true;
        }
        now_unix < self.at_unix.saturating_add(self.retry_after_sec as i64)
    }

    pub fn is_free_tier_metric(&self) -> bool {
        self.metric.as_deref().is_some_and(|m| {
            let l = m.to_ascii_lowercase();
            l.contains("free_tier") || l.contains("per_day")
        })
    }
}

/// Parses a Gemini 429 / RESOURCE_EXHAUSTED error (status, body, and/or error message)
/// into a [`GeminiQuotaState`]. Returns `None` if the error is not quota-related.
pub fn parse_gemini_quota_error(
    status: Option<u16>,
    body: &str,
    err_text: &str,
    now_unix: i64,
) -> Option<GeminiQuotaState> {
    let is_quota = status == Some(429)
        || contains_ci(err_text, "resource_exhausted")
        || contains_429(err_text)
        || contains_ci(body, "resource_exhausted")
        || contains_429(body);
    if !is_quota {
        return None;
    }

    let from_body = parse_quota(body);
    let from_err = parse_quota(err_text);
    let mut retry_after = from_body.retry_after.or(from_err.retry_after);
    let mut metric = from_body.metric.or(from_err.metric);

    if retry_after.is_none() {
        let raw_delay = scan_field(body, "retryDelay").or_else(|| scan_field(err_text, "retryDelay"));
        retry_after = raw_delay.as_deref().and_then(parse_duration_ceil);
    }
    if metric.is_none() {
        metric = scan_token_field(body, "quotaMetric")
            .or_else(|| scan_token_field(err_text, "quotaMetric"))
            .or_else(|| scan_token_field(body, "quotaId"))
            .or_else(|| scan_token_field(err_text, "quotaId"));
    }

    Some(GeminiQuotaState {
        limited: true,
        retry_after_sec: retry_after.map_or(0, |d| d.as_secs()),
        metric,
        at_unix: now_unix,
    })
}

/// Thread-safe state tracker mirroring `GeminiClient`'s quota state transitions.
#[derive(Debug, Default)]
pub struct GeminiQuotaTracker {
    state: Mutex<GeminiQuotaState>,
}

impl GeminiQuotaTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> GeminiQuotaState {
        self.state.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Clears `limited` on a successful 200 response. Returns `Some(new_state)` if it transitioned.
    pub fn record_success(&self) -> Option<GeminiQuotaState> {
        let mut guard = self.state.lock().ok()?;
        if !guard.limited {
            return None;
        }
        *guard = GeminiQuotaState::default();
        Some(guard.clone())
    }

    /// Updates state on error if it represents a 429/quota failure.
    /// Returns `Some(new_state)` when the state transitioned or refreshed.
    pub fn record_error(&self, status: Option<u16>, body: &str, err_text: &str, now_unix: i64) -> Option<GeminiQuotaState> {
        let next = parse_gemini_quota_error(status, body, err_text, now_unix)?;
        let mut guard = self.state.lock().ok()?;
        if *guard == next {
            return None;
        }
        *guard = next.clone();
        Some(next)
    }
}

fn contains_ci(haystack: &str, needle_lower: &str) -> bool {
    haystack.to_ascii_lowercase().contains(needle_lower)
}

fn contains_429(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while let Some(pos) = s[i..].find("429") {
        let start = i + pos;
        let end = start + 3;
        let left_ok = start == 0 || !b[start - 1].is_ascii_digit();
        let right_ok = end == b.len() || !b[end].is_ascii_digit();
        if left_ok && right_ok {
            return true;
        }
        i = start + 1;
    }
    false
}

fn scan_field(text: &str, key: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let key_lower = key.to_ascii_lowercase();
    let pos = lower.find(&key_lower)?;
    let mut rest = &text[pos + key.len()..];
    rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\'' | ':' | '='));
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .unwrap_or(rest.len());
    (!rest[..end].is_empty()).then(|| rest[..end].to_string())
}

fn scan_token_field(text: &str, key: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let key_lower = key.to_ascii_lowercase();
    let pos = lower.find(&key_lower)?;
    let mut rest = &text[pos + key.len()..];
    rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\'' | ':' | '='));
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')))
        .unwrap_or(rest.len());
    (!rest[..end].is_empty()).then(|| rest[..end].to_string())
}

fn parse_duration_ceil(d: &str) -> Option<std::time::Duration> {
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
    (secs > 0.0).then(|| std::time::Duration::from_secs(secs.ceil() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_NOW: i64 = 1_794_916_800;

    #[test]
    fn parse_gemini_quota_error_port_of_go_test() {
        let body = r#"{"error":{"code":429,"message":"Quota exceeded","status":"RESOURCE_EXHAUSTED","details":[{"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"34s"},{"@type":"type.googleapis.com/google.rpc.QuotaFailure","violations":[{"quotaMetric":"generativelanguage.googleapis.com/generate_content_free_tier_requests"}]}]}}"#;
        let st = parse_gemini_quota_error(Some(429), body, "Quota exceeded", TEST_NOW).unwrap();
        assert!(st.limited);
        assert_eq!(st.retry_after_sec, 34);
        assert_eq!(
            st.metric.as_deref(),
            Some("generativelanguage.googleapis.com/generate_content_free_tier_requests")
        );
        assert!(st.is_free_tier_metric());

        let frac_err = r#"RESOURCE_EXHAUSTED: {"error":{"code":429,"details":[{"retryDelay":"1.5s","quotaMetric":"tokens_per_minute"}]}}"#;
        let st = parse_gemini_quota_error(None, "", frac_err, TEST_NOW).unwrap();
        assert!(st.limited);
        assert_eq!(st.retry_after_sec, 2);
        assert_eq!(st.metric.as_deref(), Some("tokens_per_minute"));

        let plain_429 = parse_gemini_quota_error(None, "", "HTTP 429 Too Many Requests", TEST_NOW).unwrap();
        assert!(plain_429.limited);
        assert_eq!(plain_429.retry_after_sec, 0);

        assert!(parse_gemini_quota_error(Some(500), "", "500 Internal Server Error", TEST_NOW).is_none());
        assert!(parse_gemini_quota_error(None, "", "", TEST_NOW).is_none());
    }

    #[test]
    fn quota_tracker_state_and_reset_port_of_go_test() {
        let tracker = GeminiQuotaTracker::new();
        let mut events = Vec::new();

        let body_429 = r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED","details":[{"retryDelay":"34s"},{"quotaMetric":"free_tier_requests"}]}}"#;
        if let Some(ev) = tracker.record_error(Some(429), body_429, "", TEST_NOW) {
            events.push(ev);
        }
        let st = tracker.state();
        assert!(st.limited);
        assert_eq!(st.retry_after_sec, 34);
        assert!(st.is_limited_at(TEST_NOW + 10));
        assert!(!st.is_limited_at(TEST_NOW + 34));

        if let Some(ev) = tracker.record_success() {
            events.push(ev);
        }
        assert!(!tracker.state().limited);
        assert_eq!(events.len(), 2);
        assert!(events[0].limited);
        assert!(!events[1].limited);
    }
}
