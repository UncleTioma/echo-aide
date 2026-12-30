//! Subscription quota readers, Gemini rate-limit state, and daily usage tracking.

pub mod antigravity;
pub mod cache;
pub mod claude;
pub mod codex;
pub mod gemini;
pub mod usage;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::feeds::language;
use crate::http::CancelToken;

pub type ClockFn = Arc<dyn Fn() -> i64 + Send + Sync>;
pub type AliveFn = Arc<dyn Fn(u32) -> bool + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub id: String,
    pub label: String,
    pub used_pct: f64,
    pub remaining_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_unix: Option<i64>,
    pub exhausted: bool,
    /// Length of the window where the source tells it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub provider: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub plan: String,
    pub windows: Vec<Window>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at_unix: Option<i64>,
    pub available: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

pub trait QuotaProvider: Send + Sync {
    fn fetch(&self, cancel: &CancelToken) -> Snapshot;
}

/// Minimal HTTP interface for quota fetchers so tests can substitute fake transports.
pub trait QuotaHttp: Send + Sync {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        cancel: &CancelToken,
    ) -> Result<(u16, Vec<u8>), String>;
}

#[derive(Clone)]
pub struct QuotaEnv {
    pub home_dir: PathBuf,
    pub http: Arc<dyn QuotaHttp>,
    pub now_unix: ClockFn,
    pub alive: AliveFn,
    pub lang: String,
}

impl Default for QuotaEnv {
    fn default() -> Self {
        let home_dir = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_default();
        Self {
            home_dir,
            http: Arc::new(antigravity::LoopbackQuotaHttp),
            now_unix: Arc::new(unix_now),
            alive: Arc::new(|pid| pid > 0),
            lang: "en".to_string(),
        }
    }
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn pick<'a>(lang: &str, en: &'a str, uk: &'a str) -> &'a str {
    if language(lang) == "uk" {
        uk
    } else {
        en
    }
}

pub fn unavailable(provider: &str, reason: impl Into<String>) -> Snapshot {
    Snapshot {
        provider: provider.to_string(),
        plan: String::new(),
        windows: Vec::new(),
        updated_at_unix: None,
        available: false,
        error: reason.into(),
    }
}

pub fn make_window(
    id: impl Into<String>,
    label: impl Into<String>,
    mut used_pct: f64,
    resets_at_unix: Option<i64>,
    now_unix: i64,
) -> Window {
    if !used_pct.is_finite() {
        used_pct = 0.0;
    }
    if let Some(reset) = resets_at_unix {
        if reset <= now_unix {
            used_pct = 0.0;
        }
    }
    let used = used_pct.clamp(0.0, 100.0);
    Window {
        id: id.into(),
        label: label.into(),
        used_pct: used,
        remaining_pct: 100.0 - used,
        resets_at_unix,
        exhausted: used >= 100.0,
        minutes: None,
    }
}

/// Falls back to the first window when a persisted model/window selection disappeared.
pub fn select_window<'a>(snapshot: &'a Snapshot, id: &str) -> &'a str {
    if let Some(w) = snapshot.windows.iter().find(|w| w.id == id) {
        return &w.id;
    }
    snapshot.windows.first().map_or("", |w| w.id.as_str())
}

/// Updates saved widget window selections against available provider snapshots.
pub fn resolve_quota_windows(selections: &[(String, String)], snapshots: &BTreeMap<String, Snapshot>) -> Vec<String> {
    selections
        .iter()
        .map(|(provider, current_window)| match snapshots.get(provider) {
            Some(s) if s.available => select_window(s, current_window).to_string(),
            _ => current_window.clone(),
        })
        .collect()
}

/// Formats quota snapshots for display (port of `slash_quota.go` + `app_quota.go`).
pub fn format_quota_report(
    provider_filter: &str,
    snapshots: &BTreeMap<String, Snapshot>,
    lang: &str,
    tz_offset_secs: i64,
) -> Result<String, String> {
    let filter = provider_filter.trim().to_ascii_lowercase();
    let providers: Vec<&str> = match filter.as_str() {
        "" => vec!["claude", "chatgpt"],
        "claude" => vec!["claude"],
        "chatgpt" => vec!["chatgpt"],
        _ => {
            return Err(pick(
                lang,
                "Usage: /quota [claude|chatgpt]",
                "Використання: /quota [claude|chatgpt]",
            )
            .to_string());
        }
    };

    let na_label = pick(lang, "n/a", "н/д");
    let reset_prefix = pick(lang, " · resets ", " · скидання ");
    let unavailable_msg = pick(lang, "Quota data unavailable", "Дані квот недоступні");
    let mut lines = Vec::new();
    for id in providers {
        let title_base = match id {
            "claude" => "Claude",
            "chatgpt" => "ChatGPT",
            _ => id,
        };
        let Some(s) = snapshots.get(id) else {
            lines.push(format!("{title_base}: {na_label} — {unavailable_msg}"));
            continue;
        };
        if !s.available {
            let reason = if s.error.is_empty() { unavailable_msg } else { s.error.as_str() };
            lines.push(format!("{title_base}: {na_label} — {reason}"));
            continue;
        }
        let mut title = title_base.to_string();
        if !s.plan.is_empty() {
            title.push_str(&format!(" ({})", s.plan));
        }
        lines.push(title);
        for w in &s.windows {
            let reset = w
                .resets_at_unix
                .map(|ts| format!("{reset_prefix}{}", format_dd_mm_hh_mm(ts, tz_offset_secs)))
                .unwrap_or_default();
            let used = echo_core::quota_view::used_percent(if w.exhausted { 100.0 } else { w.used_pct });
            let used_label = pick(lang, "used", "використано");
            lines.push(format!("{} — {used}% {used_label}{reset}", w.label));
        }
    }
    Ok(lines.join("\n"))
}

/// Parses an RFC3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.frac](Z|+HH:MM|-HH:MM)`) into Unix seconds.
pub fn parse_rfc3339_unix(input: &str) -> Option<i64> {
    let s = input.trim();
    if !s.is_ascii() {
        return None;
    }
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    if b[13] != b':' || b[16] != b':' {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    let hour: u32 = s[11..13].parse().ok()?;
    let min: u32 = s[14..16].parse().ok()?;
    let sec: u32 = s[17..19].parse().ok()?;
    if !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    let mut rest = &s[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = &after_dot[digits..];
    }
    let offset_secs: i64 = if rest.eq_ignore_ascii_case("Z") {
        0
    } else if rest.len() == 6 && (rest.starts_with('+') || rest.starts_with('-')) && &rest[3..4] == ":" {
        let sign = if rest.starts_with('+') { 1 } else { -1 };
        let oh: i64 = rest[1..3].parse().ok()?;
        let om: i64 = rest[4..6].parse().ok()?;
        if oh > 23 || om > 59 {
            return None;
        }
        sign * (oh * 3600 + om * 60)
    } else {
        return None;
    };
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec) - offset_secs)
}

pub fn format_dd_mm_hh_mm(unix_secs: i64, tz_offset_secs: i64) -> String {
    let local = unix_secs + tz_offset_secs;
    let days = local.div_euclid(86_400);
    let rem = local.rem_euclid(86_400);
    let (_year, month, day) = civil_from_days(days);
    format!("{day:02}.{month:02} {:02}:{:02}", rem / 3600, (rem % 3600) / 60)
}

pub(crate) fn format_utc_date(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap = (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0;
            if leap { 29 } else { 28 }
        }
        _ => 0,
    }
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_parsing_and_formatting() {
        assert_eq!(parse_rfc3339_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339_unix("2026-11-18T12:30:00.123456Z"), Some(1_795_005_000));
        assert_eq!(parse_rfc3339_unix("2026-11-18T14:30:00+02:00"), Some(1_795_005_000));
        assert_eq!(parse_rfc3339_unix("bad"), None);
        assert_eq!(parse_rfc3339_unix("2026-02-30T00:00:00Z"), None);
        assert_eq!(format_dd_mm_hh_mm(1_795_005_000, 0), "18.11 12:30");
        assert_eq!(format_dd_mm_hh_mm(1_795_005_000, 2 * 3600), "18.11 14:30");
        assert_eq!(format_utc_date(1_795_005_000), "2026-11-18");
    }

    #[test]
    fn window_resets_when_past_due() {
        let now = 1_000;
        let past = make_window("a", "A", 80.0, Some(900), now);
        assert_eq!(past.used_pct, 0.0);
        assert_eq!(past.remaining_pct, 100.0);
        assert!(!past.exhausted);

        let future = make_window("b", "B", 110.0, Some(1_500), now);
        assert_eq!(future.used_pct, 100.0);
        assert_eq!(future.remaining_pct, 0.0);
        assert!(future.exhausted);
    }

    #[test]
    fn quota_report_formatting_matches_go() {
        let mut snaps = BTreeMap::new();
        snaps.insert(
            "claude".to_string(),
            Snapshot {
                provider: "claude".into(),
                plan: "pro".into(),
                windows: vec![make_window("five_hour", "All models · 5h", 30.0, Some(1_795_005_000), 1_000)],
                updated_at_unix: Some(1_000),
                available: true,
                error: String::new(),
            },
        );
        snaps.insert("chatgpt".to_string(), unavailable("chatgpt", "missing"));
        let report = format_quota_report("", &snaps, "en", 0).unwrap();
        assert!(report.contains("Claude (pro)\nAll models · 5h — 30% used · resets 18.11 12:30"));
        assert!(report.contains("ChatGPT: n/a — missing"));
        assert!(!report.contains("Gemini"));

        let uk = format_quota_report("claude", &snaps, "uk", 0).unwrap();
        assert!(uk.contains("Claude (pro)\nAll models · 5h — 30% використано · скидання 18.11 12:30"));

        let err = format_quota_report("unknown", &snaps, "uk", 0).unwrap_err();
        assert!(err.contains("Використання: /quota"));
    }

    #[test]
    fn missing_sources_unavailable_port_of_go_test() {
        let home = std::env::temp_dir().join(format!("echo-quota-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let env = QuotaEnv { home_dir: home.clone(), ..QuotaEnv::default() };
        let providers: Vec<Box<dyn QuotaProvider>> = vec![
            Box::new(claude::ClaudeQuotaProvider {
                config: Some(home.join(".claude")),
                data: Some(home.clone()),
                now_unix: env.now_unix.clone(),
                lang: "en".into(),
            }),
            Box::new(codex::CodexQuotaProvider::new(env.clone())),
            Box::new(antigravity::AntigravityQuotaProvider::new(env)),
        ];
        for p in providers {
            assert!(!p.fetch(&CancelToken::new()).available);
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn resolve_quota_windows_falls_back_when_available() {
        let mut snaps = BTreeMap::new();
        snaps.insert(
            "claude".to_string(),
            Snapshot {
                provider: "claude".into(),
                plan: String::new(),
                windows: vec![make_window("five_hour", "5h", 10.0, None, 100)],
                updated_at_unix: Some(100),
                available: true,
                error: String::new(),
            },
        );
        snaps.insert("gemini".to_string(), unavailable("gemini", "off"));
        let selections = vec![
            ("claude".to_string(), "gone".to_string()),
            ("gemini".to_string(), "keep-until-available".to_string()),
        ];
        let resolved = resolve_quota_windows(&selections, &snaps);
        assert_eq!(resolved, vec!["five_hour", "keep-until-available"]);
    }
}
