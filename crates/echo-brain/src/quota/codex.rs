//! ChatGPT / Codex quota readers (local `.codex/sessions` JSONL logs).

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::Deserialize;

use super::{make_window, parse_rfc3339_unix, pick, unavailable, QuotaEnv, QuotaProvider, Snapshot};
use crate::http::CancelToken;

pub const TAIL_BYTES: usize = 512 * 1024;
pub const MAX_SESSION_FILES: usize = 15;

#[derive(Deserialize)]
struct RateWindow {
    #[serde(rename = "used_percent")]
    used: Option<f64>,
    #[serde(rename = "window_minutes", default)]
    minutes: i64,
    #[serde(rename = "resets_at", default)]
    reset: i64,
}

#[derive(Deserialize)]
struct RateLimits {
    primary: Option<RateWindow>,
    secondary: Option<RateWindow>,
    #[serde(default)]
    plan_type: String,
}

#[derive(Deserialize)]
struct CodexEvent {
    #[serde(default)]
    timestamp: String,
    payload: CodexPayload,
}

#[derive(Deserialize)]
struct CodexPayload {
    #[serde(rename = "type", default)]
    kind: String,
    rate_limits: Option<RateLimits>,
}

pub struct CodexQuotaProvider {
    env: QuotaEnv,
}

impl CodexQuotaProvider {
    pub fn new(env: QuotaEnv) -> Self {
        Self { env }
    }
}

impl QuotaProvider for CodexQuotaProvider {
    fn fetch(&self, cancel: &CancelToken) -> Snapshot {
        let mut best = unavailable(
            "chatgpt",
            pick(
                &self.env.lang,
                "Run a query in Codex to retrieve quota",
                "Виконайте запит у Codex для отримання квоти",
            ),
        );
        let sessions_dir = self.env.home_dir.join(".codex").join("sessions");
        let mut files: Vec<(PathBuf, SystemTime)> = Vec::new();
        collect_jsonl(&sessions_dir, &mut files, cancel);
        files.sort_by_key(|a| std::cmp::Reverse(a.1));
        files.truncate(MAX_SESSION_FILES);

        let now = (self.env.now_unix)();
        for (path, _) in files {
            if cancel.is_cancelled() {
                break;
            }
            let Ok(data) = read_tail(&path, TAIL_BYTES) else {
                continue;
            };
            let text = String::from_utf8_lossy(&data);
            for line in text.lines().rev() {
                if !line.contains("\"rate_limits\"") {
                    continue;
                }
                let Ok(event) = serde_json::from_str::<CodexEvent>(line) else {
                    continue;
                };
                if event.payload.kind != "token_count" {
                    continue;
                }
                let Some(event_at) = parse_rfc3339_unix(&event.timestamp) else {
                    continue;
                };
                let Some(limits) = event.payload.rate_limits else {
                    continue;
                };
                let candidate = limits_snapshot(&limits, event_at, now, &self.env.lang);
                if candidate.available
                    && (!best.available
                        || candidate.updated_at_unix.unwrap_or(i64::MIN) > best.updated_at_unix.unwrap_or(i64::MIN))
                {
                    best = candidate;
                }
            }
        }
        best
    }
}

fn collect_jsonl(dir: &Path, out: &mut Vec<(PathBuf, SystemTime)>, cancel: &CancelToken) {
    if cancel.is_cancelled() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if cancel.is_cancelled() {
            return;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_jsonl(&path, out, cancel);
        } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("jsonl") {
            let modified = entry.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((path, modified));
        }
    }
}

pub fn read_tail(path: &Path, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut f = File::open(path)?;
    let size = f.metadata()?.len();
    let start = size.saturating_sub(max_bytes as u64);
    f.seek(SeekFrom::Start(start))?;
    let mut data = Vec::new();
    f.take(max_bytes as u64).read_to_end(&mut data)?;
    if start > 0 {
        if let Some(pos) = data.iter().position(|&b| b == b'\n') {
            data.drain(..=pos);
        } else {
            data.clear();
        }
    }
    Ok(data)
}

fn limits_snapshot(limits: &RateLimits, at_unix: i64, now_unix: i64, lang: &str) -> Snapshot {
    let mut s = unavailable("chatgpt", pick(lang, "ChatGPT quota data unavailable", "Дані квоти ChatGPT недоступні"));
    s.plan = limits.plan_type.clone();
    for (id, label, win) in [
        ("primary", pick(lang, "5h", "5 год"), &limits.primary),
        ("secondary", pick(lang, "7d", "7 днів"), &limits.secondary),
    ] {
        let Some(w) = win else {
            continue;
        };
        let Some(used) = w.used else {
            continue;
        };
        if w.minutes <= 0 {
            continue;
        }
        let reset = if w.reset > 0 { w.reset } else { at_unix + w.minutes * 60 };
        let mut window = make_window(id, label, used, Some(reset), now_unix);
        window.minutes = Some(w.minutes);
        s.windows.push(window);
    }
    s.available = !s.windows.is_empty();
    if s.available {
        s.updated_at_unix = Some(at_unix);
        s.error.clear();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::select_window;
    use std::sync::Arc;
    use std::time::Duration;

    const TEST_NOW: i64 = 1_794_916_800; // 2026-11-17T12:00:00Z

    fn codex_event(at_iso: &str, used: i64) -> String {
        format!(
            r#"{{"timestamp":"{at_iso}","payload":{{"type":"token_count","rate_limits":{{"plan_type":"plus","primary":{{"used_percent":{used},"window_minutes":300,"resets_at":{}}},"secondary":{{"used_percent":100,"window_minutes":10080,"resets_at":{}}}}}}}}}"#,
            TEST_NOW + 3600,
            TEST_NOW - 3600
        )
    }

    #[test]
    fn codex_tail_and_newest_event_port_of_go_test() {
        let home = std::env::temp_dir().join(format!("echo-codex-tail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let sessions = home.join(".codex").join("sessions");
        fs::create_dir_all(sessions.join("nested")).unwrap();

        let big_pad = "x".repeat(TAIL_BYTES);
        let a_body = format!("{big_pad}\n{}\n{{partial", codex_event("2026-11-17T11:59:00Z", 40));
        fs::write(sessions.join("a.jsonl"), a_body).unwrap();

        let b_body = format!(
            "{}\n{}",
            codex_event("2026-11-17T11:00:00Z", 90),
            r#"{"payload":{"type":"other","rate_limits":{"primary":{"used_percent":1}}}}"#
        );
        fs::write(sessions.join("nested").join("b.jsonl"), b_body).unwrap();

        let env = QuotaEnv { home_dir: home.clone(), now_unix: Arc::new(|| TEST_NOW), ..QuotaEnv::default() };
        let s = CodexQuotaProvider::new(env.clone()).fetch(&CancelToken::new());
        assert!(s.available);
        assert_eq!(s.plan, "plus");
        assert_eq!(s.windows.len(), 2);
        assert_eq!(s.windows[0].remaining_pct, 60.0);
        assert_eq!(s.windows[1].remaining_pct, 100.0);
        assert_eq!(s.updated_at_unix, Some(TEST_NOW - 60));

        // Newer event timestamp wins over file order / later older line.
        let new_body =
            format!("{}\n{}", codex_event("2026-11-17T12:00:00Z", 20), codex_event("2026-11-17T11:00:00Z", 80));
        fs::write(sessions.join("new.jsonl"), new_body).unwrap();
        let s2 = CodexQuotaProvider::new(env).fetch(&CancelToken::new());
        assert_eq!(s2.windows[0].remaining_pct, 80.0);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn codex_file_cap_port_of_go_test() {
        let home = std::env::temp_dir().join(format!("echo-codex-cap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let sessions = home.join(".codex").join("sessions");
        fs::create_dir_all(&sessions).unwrap();

        let base_time = SystemTime::UNIX_EPOCH + Duration::from_secs(TEST_NOW as u64);
        for i in 0..16u64 {
            let path = sessions.join(format!("{i:02}.jsonl"));
            let body = if i == 0 { codex_event("2026-11-17T12:00:00Z", 5) } else { "{}".to_string() };
            let f = File::create(&path).unwrap();
            use std::io::Write;
            let mut f = f;
            f.write_all(body.as_bytes()).unwrap();
            f.set_modified(base_time + Duration::from_secs(i * 2)).unwrap();
        }
        let env = QuotaEnv { home_dir: home.clone(), now_unix: Arc::new(|| TEST_NOW), ..QuotaEnv::default() };
        assert!(!CodexQuotaProvider::new(env).fetch(&CancelToken::new()).available);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn a_saved_window_that_is_gone_gives_the_first() {
        let snap = Snapshot {
            provider: "chatgpt".into(),
            plan: String::new(),
            windows: vec![
                make_window("first", "First", 0.0, None, TEST_NOW),
                make_window("second", "Second", 0.0, None, TEST_NOW),
            ],
            updated_at_unix: None,
            available: true,
            error: String::new(),
        };
        assert_eq!(select_window(&snap, "second"), "second");
        assert_eq!(select_window(&snap, "gone"), "first");
        assert_eq!(select_window(&unavailable("chatgpt", "x"), "gone"), "");
    }
}
