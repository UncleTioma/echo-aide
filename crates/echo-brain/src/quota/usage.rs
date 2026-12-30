//! Per-provider daily usage counters, free-tier rules, and persistence under Echo data dir.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::gemini::GeminiQuotaState;
use super::{format_utc_date, make_window, pick, Snapshot};

/// Per-provider daily and per-minute quota limits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaLimits {
    pub requests_per_day: Option<u64>,
    pub tokens_per_day: Option<u64>,
    pub requests_per_minute: Option<u64>,
    pub tokens_per_minute: Option<u64>,
}

/// Default Gemini free-tier limits by model family (requests & tokens per day / minute).
pub fn gemini_free_tier_limits(model: &str) -> QuotaLimits {
    let m = model.trim().trim_start_matches("models/").to_ascii_lowercase();
    if m.contains("pro") && !m.contains("flash") {
        QuotaLimits {
            requests_per_day: Some(50),
            tokens_per_day: Some(1_000_000),
            requests_per_minute: Some(2),
            tokens_per_minute: Some(32_000),
        }
    } else if m.contains("flash-lite") || m.contains("flash_lite") {
        QuotaLimits {
            requests_per_day: Some(1_500),
            tokens_per_day: Some(1_000_000),
            requests_per_minute: Some(30),
            tokens_per_minute: Some(1_000_000),
        }
    } else {
        QuotaLimits {
            requests_per_day: Some(1_500),
            tokens_per_day: Some(1_000_000),
            requests_per_minute: Some(15),
            tokens_per_minute: Some(1_000_000),
        }
    }
}

pub fn next_utc_midnight(now_unix: i64) -> i64 {
    let day = now_unix.div_euclid(86_400);
    (day + 1) * 86_400
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderUsage {
    pub day_utc: String,
    pub resets_at_unix: i64,
    pub requests_today: u64,
    pub input_tokens_today: u64,
    pub output_tokens_today: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limited_until_unix: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_metric: Option<String>,
}

impl ProviderUsage {
    pub fn total_tokens_today(&self) -> u64 {
        self.input_tokens_today.saturating_add(self.output_tokens_today)
    }

    fn reset_if_due(&mut self, now_unix: i64) {
        let today = format_utc_date(now_unix);
        if self.resets_at_unix <= now_unix || self.day_utc != today {
            self.day_utc = today;
            self.resets_at_unix = next_utc_midnight(now_unix);
            self.requests_today = 0;
            self.input_tokens_today = 0;
            self.output_tokens_today = 0;
        }
        if let Some(until) = self.rate_limited_until_unix {
            if now_unix >= until {
                self.rate_limited_until_unix = None;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitStatus {
    Allowed,
    Cooldown { retry_after_sec: u64 },
    DailyRequestsExceeded { used: u64, limit: u64, resets_at_unix: i64 },
    DailyTokensExceeded { used: u64, limit: u64, resets_at_unix: i64 },
}

pub use echo_core::paths::{quotas_path, QUOTAS_FILE};

pub trait UsageStore {
    fn read(&self) -> Result<Option<String>, String>;
    fn write(&mut self, json: &str) -> Result<(), String>;
}

#[derive(Debug, Clone)]
pub struct FsUsageStore {
    path: PathBuf,
}

impl FsUsageStore {
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self { path: quotas_path(data_dir) }
    }

    pub fn from_env() -> Option<Self> {
        echo_core::paths::data_dir_from_env().map(|dir| Self::in_data_dir(&dir))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl UsageStore for FsUsageStore {
    fn read(&self) -> Result<Option<String>, String> {
        match fs::read_to_string(&self.path) {
            Ok(s) => Ok(Some(s)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("read quotas file: {err}")),
        }
    }

    fn write(&mut self, json: &str) -> Result<(), String> {
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|err| format!("create quotas dir: {err}"))?;
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes()).map_err(|err| format!("write temp quotas file: {err}"))?;
        if let Err(err) = fs::rename(&tmp, &self.path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("replace quotas file: {err}"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTracker {
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderUsage>,
}

impl UsageTracker {
    pub fn load(store: &impl UsageStore, now_unix: i64) -> Result<Self, String> {
        let Some(raw) = store.read()? else {
            return Ok(Self::default());
        };
        if raw.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut tracker: Self = serde_json::from_str(&raw).map_err(|err| format!("parse quotas file: {err}"))?;
        tracker.rollover(now_unix);
        Ok(tracker)
    }

    /// Loads persisted counters, falling back to empty counters on corrupt or unreadable files.
    pub fn load_or_default(store: &impl UsageStore, now_unix: i64) -> Self {
        Self::load(store, now_unix).unwrap_or_default()
    }

    pub fn save(&self, store: &mut impl UsageStore) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|err| format!("encode quotas: {err}"))? + "\n";
        store.write(&json)
    }

    pub fn rollover(&mut self, now_unix: i64) {
        for usage in self.providers.values_mut() {
            usage.reset_if_due(now_unix);
        }
    }

    fn entry_mut(&mut self, provider: &str, now_unix: i64) -> &mut ProviderUsage {
        let entry = self.providers.entry(provider.to_string()).or_insert_with(|| ProviderUsage {
            day_utc: format_utc_date(now_unix),
            resets_at_unix: next_utc_midnight(now_unix),
            ..ProviderUsage::default()
        });
        entry.reset_if_due(now_unix);
        entry
    }

    pub fn record_request(&mut self, provider: &str, input_tokens: u64, output_tokens: u64, now_unix: i64) {
        let entry = self.entry_mut(provider, now_unix);
        entry.requests_today = entry.requests_today.saturating_add(1);
        entry.input_tokens_today = entry.input_tokens_today.saturating_add(input_tokens);
        entry.output_tokens_today = entry.output_tokens_today.saturating_add(output_tokens);
    }

    pub fn record_rate_limit(&mut self, provider: &str, state: &GeminiQuotaState) {
        if !state.limited {
            self.clear_rate_limit(provider);
            return;
        }
        let entry = self.entry_mut(provider, state.at_unix);
        if state.retry_after_sec > 0 {
            entry.rate_limited_until_unix = Some(state.at_unix.saturating_add(state.retry_after_sec as i64));
        }
        if state.metric.is_some() {
            entry.last_metric = state.metric.clone();
        }
    }

    pub fn clear_rate_limit(&mut self, provider: &str) {
        if let Some(entry) = self.providers.get_mut(provider) {
            entry.rate_limited_until_unix = None;
        }
    }

    pub fn get(&self, provider: &str, now_unix: i64) -> ProviderUsage {
        match self.providers.get(provider) {
            Some(existing) => {
                let mut copy = existing.clone();
                copy.reset_if_due(now_unix);
                copy
            }
            None => ProviderUsage {
                day_utc: format_utc_date(now_unix),
                resets_at_unix: next_utc_midnight(now_unix),
                ..ProviderUsage::default()
            },
        }
    }

    pub fn check_limit(&self, provider: &str, limits: &QuotaLimits, now_unix: i64) -> LimitStatus {
        let usage = self.get(provider, now_unix);
        if let Some(until) = usage.rate_limited_until_unix {
            if now_unix < until {
                return LimitStatus::Cooldown { retry_after_sec: (until - now_unix) as u64 };
            }
        }
        if let Some(max_req) = limits.requests_per_day {
            if max_req > 0 && usage.requests_today >= max_req {
                return LimitStatus::DailyRequestsExceeded {
                    used: usage.requests_today,
                    limit: max_req,
                    resets_at_unix: usage.resets_at_unix,
                };
            }
        }
        if let Some(max_tok) = limits.tokens_per_day {
            let used = usage.total_tokens_today();
            if max_tok > 0 && used >= max_tok {
                return LimitStatus::DailyTokensExceeded {
                    used,
                    limit: max_tok,
                    resets_at_unix: usage.resets_at_unix,
                };
            }
        }
        LimitStatus::Allowed
    }

    pub fn to_snapshot(&self, provider: &str, limits: &QuotaLimits, now_unix: i64, lang: &str) -> Snapshot {
        let usage = self.get(provider, now_unix);
        let mut windows = Vec::new();
        if let Some(max_req) = limits.requests_per_day.filter(|&m| m > 0) {
            let pct = (usage.requests_today as f64 / max_req as f64) * 100.0;
            windows.push(make_window(
                "requests_per_day",
                pick(lang, "Requests · day", "Запити · день"),
                pct,
                Some(usage.resets_at_unix),
                now_unix,
            ));
        }
        if let Some(max_tok) = limits.tokens_per_day.filter(|&m| m > 0) {
            let pct = (usage.total_tokens_today() as f64 / max_tok as f64) * 100.0;
            windows.push(make_window(
                "tokens_per_day",
                pick(lang, "Tokens · day", "Токени · день"),
                pct,
                Some(usage.resets_at_unix),
                now_unix,
            ));
        }
        let available = !windows.is_empty();
        Snapshot {
            provider: provider.to_string(),
            plan: String::new(),
            windows,
            updated_at_unix: Some(now_unix),
            available,
            error: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY1_NOON: i64 = 1_794_916_800; // 2026-11-17T12:00:00Z
    const DAY2_START: i64 = 1_794_960_000; // 2026-11-18T00:00:00Z

    #[test]
    fn gemini_free_tier_rules_differentiate_pro_and_flash() {
        let pro = gemini_free_tier_limits("models/gemini-2.5-pro");
        assert_eq!(pro.requests_per_day, Some(50));
        let flash = gemini_free_tier_limits("gemini-2.5-flash");
        assert_eq!(flash.requests_per_day, Some(1_500));
        let lite = gemini_free_tier_limits("gemini-flash-lite-latest");
        assert_eq!(lite.requests_per_day, Some(1_500));
        assert_eq!(lite.requests_per_minute, Some(30));
    }

    #[test]
    fn daily_counters_and_midnight_reset() {
        let mut tracker = UsageTracker::default();
        let limits = QuotaLimits {
            requests_per_day: Some(2),
            tokens_per_day: Some(1_000),
            requests_per_minute: None,
            tokens_per_minute: None,
        };

        tracker.record_request("gemini", 100, 150, DAY1_NOON);
        assert_eq!(tracker.check_limit("gemini", &limits, DAY1_NOON), LimitStatus::Allowed);

        tracker.record_request("gemini", 200, 50, DAY1_NOON + 60);
        assert_eq!(
            tracker.check_limit("gemini", &limits, DAY1_NOON + 60),
            LimitStatus::DailyRequestsExceeded { used: 2, limit: 2, resets_at_unix: DAY2_START }
        );

        let snap = tracker.to_snapshot("gemini", &limits, DAY1_NOON + 60, "en");
        assert!(snap.available);
        assert_eq!(snap.windows.len(), 2);
        assert!(snap.windows[0].exhausted);
        assert_eq!(snap.windows[1].used_pct, 50.0);

        // Counters reset automatically at UTC midnight.
        assert_eq!(tracker.check_limit("gemini", &limits, DAY2_START), LimitStatus::Allowed);
        assert_eq!(tracker.get("gemini", DAY2_START).requests_today, 0);
    }

    #[test]
    fn rate_limit_cooldown_blocks_until_expiry() {
        let mut tracker = UsageTracker::default();
        let limits = gemini_free_tier_limits("gemini-2.5-flash");
        tracker.record_rate_limit(
            "gemini",
            &GeminiQuotaState {
                limited: true,
                retry_after_sec: 34,
                metric: Some("free_tier_requests".into()),
                at_unix: DAY1_NOON,
            },
        );
        assert_eq!(
            tracker.check_limit("gemini", &limits, DAY1_NOON + 10),
            LimitStatus::Cooldown { retry_after_sec: 24 }
        );
        assert_eq!(tracker.check_limit("gemini", &limits, DAY1_NOON + 34), LimitStatus::Allowed);
    }

    #[test]
    fn persistence_uses_echo_core_paths_and_survives_reload() {
        let dir = std::env::temp_dir().join(format!("echo-quotas-fs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut store = FsUsageStore::in_data_dir(&dir);
        assert_eq!(store.path(), quotas_path(&dir));
        assert_eq!(store.path(), dir.join(QUOTAS_FILE));

        let mut tracker = UsageTracker::load(&store, DAY1_NOON).unwrap();
        tracker.record_request("openai", 300, 200, DAY1_NOON);
        tracker.save(&mut store).unwrap();

        let reloaded = UsageTracker::load(&store, DAY1_NOON + 10).unwrap();
        let u = reloaded.get("openai", DAY1_NOON + 10);
        assert_eq!(u.requests_today, 1);
        assert_eq!(u.total_tokens_today(), 500);

        // Corrupt JSON falls back cleanly in load_or_default without panicking.
        fs::write(store.path(), "{not valid").unwrap();
        assert!(UsageTracker::load(&store, DAY1_NOON).is_err());
        assert!(UsageTracker::load_or_default(&store, DAY1_NOON).providers.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
