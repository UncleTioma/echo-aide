//! "Limit exhausted" on the cards of the AI services: what real chats ran into, while it lasts.

use std::time::{Duration, Instant};

use echo_brain::limits;
use echo_core::i18n::{tr, tr_args};
use echo_core::settings_form::Section;

use super::SettingsPage;

/// The services that count requests.
const PROVIDERS: [&str; 4] = ["gemini", "chatgpt", "claude", "openai"];

/// The lines as last looked up, in the order of [`PROVIDERS`].
#[derive(Default)]
pub(super) struct LimitLines([Option<String>; PROVIDERS.len()]);

fn line(until: Option<Instant>, now: Instant) -> String {
    let Some(left) = until.map(|t| t.saturating_duration_since(now)) else {
        return tr("Limit exhausted, try again later").into();
    };
    let secs = (left.as_millis() as u64).div_ceil(1000);
    // Plans refill in hours: seconds would say nothing.
    if secs > 120 {
        return tr_args("Limit exhausted, retry in ~{minutes} min", &[("minutes", &secs.div_ceil(60).to_string())]);
    }
    tr_args("Limit exhausted, retry in ~{seconds} s", &[("seconds", &secs.to_string())])
}

impl SettingsPage {
    pub(super) fn limit_line(&self, provider: &str) -> Option<&str> {
        let at = PROVIDERS.iter().position(|p| *p == provider)?;
        self.limits.0[at].as_deref()
    }

    /// Brings the lines up to date; true when the page is to be drawn again.
    pub fn poll_limits(&mut self) -> bool {
        if self.section != Section::Ai {
            return false;
        }
        let now = Instant::now();
        let lines = PROVIDERS.map(|p| limits::get(p, now).map(|l| line(l.until, now)));
        let changed = lines != self.limits.0;
        self.limits.0 = lines;
        changed
    }

    /// Counts down while a line with a time is shown. The caller asks only for a visible page.
    pub fn limit_wake(&self) -> Option<Duration> {
        if self.section != Section::Ai {
            return None;
        }
        let now = Instant::now();
        let left = PROVIDERS.iter().filter_map(|p| limits::get(p, now)?.until).min()?.saturating_duration_since(now);
        // To the next whole second, where the text changes.
        Some(Duration::from_millis(u64::from(left.subsec_millis()) + 5))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_counts_down_in_seconds_and_long_waits_in_minutes() {
        let now = Instant::now();
        let after = |ms| line(Some(now + Duration::from_millis(ms)), now);
        assert!(after(41_200).contains("42"));
        assert!(after(120_000).contains("120"));
        assert!(after(5 * 3_600_000).contains("300"));
        assert_ne!(line(None, now), after(1000));
    }
}
