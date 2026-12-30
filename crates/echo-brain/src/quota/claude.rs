//! Claude's limits from the file Echo's status line mode keeps ([`echo_core::claude_status`]).
//! Nothing of Claude Code's sign-in is read and nothing is asked over the network.

use std::path::PathBuf;

use echo_core::claude_status::{is_connected, Limits};

use super::{make_window, pick, unavailable, ClockFn, QuotaProvider, Snapshot};
use crate::http::CancelToken;

pub struct ClaudeQuotaProvider {
    /// Claude Code's settings folder; `None` counts as not connected.
    pub config: Option<PathBuf>,
    /// Echo's data folder.
    pub data: Option<PathBuf>,
    pub now_unix: ClockFn,
    pub lang: String,
}

impl QuotaProvider for ClaudeQuotaProvider {
    /// Without a reason it is not connected.
    fn fetch(&self, _: &CancelToken) -> Snapshot {
        let Some((_, data)) = self.config.as_ref().zip(self.data.as_ref()).filter(|(config, _)| is_connected(config))
        else {
            return unavailable("claude", "");
        };
        let Some(limits) = Limits::load(data) else {
            return unavailable(
                "claude",
                pick(
                    &self.lang,
                    "The numbers come after the first answer of Claude Code in a terminal",
                    "Цифри з'являться після першої відповіді Claude Code у терміналі",
                ),
            );
        };
        let now = (self.now_unix)();
        let windows = [
            ("five_hour", pick(&self.lang, "All models · 5h", "Усі моделі · 5 год"), limits.five_hour),
            ("seven_day", pick(&self.lang, "All models · 7d", "Усі моделі · 7 днів"), limits.seven_day),
        ];
        Snapshot {
            windows: windows
                .into_iter()
                .filter_map(|(id, label, limit)| {
                    limit.map(|limit| make_window(id, label, limit.used, limit.resets_at, now))
                })
                .collect(),
            updated_at_unix: Some(limits.at),
            available: true,
            ..unavailable("claude", "")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::claude_status::{connect, disconnect, note};
    use std::sync::Arc;

    #[test]
    fn the_numbers_come_from_the_status_line_and_run_out_at_their_reset() {
        let root = std::env::temp_dir().join(format!("echo-claude-limits-{}", std::process::id()));
        let (config, data) = (root.join("claude"), root.join("echo"));
        std::fs::create_dir_all(&config).unwrap();
        let read = |now: i64, lang: &str| {
            let provider = ClaudeQuotaProvider {
                config: Some(config.clone()),
                data: Some(data.clone()),
                now_unix: Arc::new(move || now),
                lang: lang.into(),
            };
            provider.fetch(&CancelToken::new())
        };
        assert_eq!(read(1_000, "en"), unavailable("claude", ""));

        connect(&config, &data, "C:/echo-aide.exe --echo-claude-limits").unwrap();
        let waiting = read(1_000, "en");
        assert!(!waiting.available && waiting.error.contains("first answer of Claude Code in a terminal"));

        let session = br#"{"rate_limits":{"five_hour":{"used_percentage":36.5,"resets_at":2000},
            "seven_day":{"used_percentage":100,"resets_at":9000}}}"#;
        note(&data, session, 1_000).unwrap();
        let s = read(1_500, "uk");
        assert_eq!((s.available, s.updated_at_unix), (true, Some(1_000)));
        assert_eq!((s.windows[0].id.as_str(), s.windows[0].label.as_str()), ("five_hour", "Усі моделі · 5 год"));
        assert_eq!((s.windows[0].used_pct, s.windows[1].exhausted), (36.5, true));
        // Past its reset the five-hour window is empty again; the week goes on.
        let later = read(2_000, "en");
        assert_eq!((later.windows[0].used_pct, later.windows[1].used_pct), (0.0, 100.0));

        disconnect(&config, &data).unwrap();
        assert_eq!(read(1_500, "en"), unavailable("claude", ""));
        let _ = std::fs::remove_dir_all(root);
    }
}
