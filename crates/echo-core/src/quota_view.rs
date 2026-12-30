//! What the bar's quota widgets and their popup show (port of the old `quotaShared.ts`).

use crate::i18n::tr;

pub const IDS: [&str; 3] = ["quota_claude", "quota_chatgpt", "quota_gemini"];
pub const NAMES: [&str; 3] = ["Claude", "ChatGPT", "Gemini"];
const CLAUDE: usize = 0;
const CHATGPT: usize = 1;
const GEMINI: usize = 2;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub id: String,
    pub label: String,
    /// Percent left, 0..=100.
    pub remaining: f64,
    pub resets_at: Option<i64>,
    /// Length of the window; 0 where the source does not tell it.
    pub minutes: i64,
}

impl Window {
    /// Percent used, 0..=100.
    pub fn used(&self) -> f64 {
        if self.remaining.is_nan() {
            0.0
        } else {
            (100.0 - self.remaining).clamp(0.0, 100.0)
        }
    }
}

/// Integer percentage for display from a `0..=100` used value.
/// Non-zero use reads at least `1%`; anything below `100%` caps at `99%`.
pub fn used_percent(used: f64) -> u8 {
    if !used.is_finite() || used <= 0.0 {
        0
    } else if used >= 100.0 {
        100
    } else {
        (used.round() as u8).clamp(1, 99)
    }
}

/// One provider's answer. The default is "nothing known".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quota {
    pub available: bool,
    pub plan: String,
    pub windows: Vec<Window>,
    pub updated_at: Option<i64>,
    /// Why there is no data; empty means the provider's hint.
    pub error: String,
}

impl Quota {
    /// The window saved for the widget, else the first one.
    pub fn selected(&self, saved: &str) -> Option<&Window> {
        self.available.then(|| self.windows.iter().find(|w| w.id == saved).or(self.windows.first())).flatten()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Accent,
    Amber,
    Red,
    Unavailable,
}

pub fn tier(remaining: Option<f64>) -> Tier {
    match remaining {
        None => Tier::Unavailable,
        Some(v) if v >= 40.0 => Tier::Accent,
        Some(v) if v >= 20.0 => Tier::Amber,
        Some(_) => Tier::Red,
    }
}

/// How to get data when the provider did not say why there is none.
pub fn reason(provider: usize, quota: &Quota) -> &str {
    if !quota.error.is_empty() {
        return &quota.error;
    }
    match provider {
        CLAUDE => tr("Not connected. Connect Claude limits in Settings > AI"),
        CHATGPT => tr("Send a prompt in Codex"),
        _ => tr("Launch Antigravity"),
    }
}

/// Whether the provider has a 5-hour and a weekly limit to show together.
pub fn has_two_rings(provider: usize) -> bool {
    matches!(provider, CLAUDE | CHATGPT)
}

#[derive(Clone, Copy, PartialEq)]
enum Span {
    FiveHours,
    Week,
}

/// The given length decides; a few minutes of rounding are tolerated. Without one, the id does.
fn span(provider: usize, w: &Window) -> Option<Span> {
    match (w.minutes, provider, w.id.as_str()) {
        (285..=315, ..) => Some(Span::FiveHours),
        (9_900..=10_260, ..) => Some(Span::Week),
        (1.., ..) => None,
        (_, CLAUDE, "five_hour") | (_, CHATGPT, "primary") => Some(Span::FiveHours),
        (_, CLAUDE, "seven_day") | (_, CHATGPT, "secondary") => Some(Span::Week),
        _ => None,
    }
}

/// The two-ring look's windows: the outer (5-hour) and the inner (weekly) one.
pub fn ring_pair(provider: usize, quota: &Quota) -> [Option<&Window>; 2] {
    [Span::FiveHours, Span::Week].map(|wanted| {
        let shown = quota.available && has_two_rings(provider);
        quota.windows.iter().filter(|_| shown).find(|w| span(provider, w) == Some(wanted))
    })
}

/// Hover text and accessible name of the widget in `variant`.
pub fn hover(provider: usize, quota: &Quota, variant: &str, saved: &str) -> String {
    if variant != "rings" || !quota.available || !has_two_rings(provider) {
        return summary(provider, quota, saved);
    }
    let [five, week] = ring_pair(provider, quota);
    let part = |label: &str, w: Option<&Window>| match w {
        Some(w) => format!("{label}: {}% {}", used_percent(w.used()), tr("used")),
        None => format!("{label}: {}", tr("N/A")),
    };
    format!("{} · {} · {}", NAMES[provider], part(tr("5 hr"), five), part(tr("7 days"), week))
}

pub fn window_label(provider: usize, w: &Window, index: usize) -> String {
    let label = w.label.trim();
    if provider == GEMINI {
        let named = !label.is_empty() && label != w.id && !label.to_ascii_uppercase().starts_with("MODEL_PLACEHOLDER_");
        return if named { label.into() } else { format!("{} {}", tr("Model"), index + 1) };
    }
    let fixed = match (provider, w.id.as_str()) {
        (CLAUDE, "five_hour") => Some(tr("All models · 5 hr")),
        (CLAUDE, "seven_day") => Some(tr("All models · 7 days")),
        // Codex does not promise which of its two is the short one.
        (CHATGPT, id) => {
            span(provider, w).map(|s| if s == Span::Week { tr("7 days") } else { tr("5 hr") }).or(match id {
                "primary" => Some(tr("5 hr")),
                "secondary" => Some(tr("7 days")),
                _ => None,
            })
        }
        _ => None,
    };
    match fixed {
        Some(text) => text.into(),
        None if !label.is_empty() => label.into(),
        None => format!("{} {}", tr("Limit"), index + 1),
    }
}

/// One row of the popup.
#[derive(Debug, PartialEq)]
pub struct Group<'a> {
    pub window: &'a Window,
    pub labels: Vec<String>,
    pub ids: Vec<&'a str>,
}

/// Gemini models that share a limit are one row.
pub fn groups(provider: usize, quota: &Quota) -> Vec<Group<'_>> {
    let mut out: Vec<Group> = Vec::new();
    for (i, w) in quota.windows.iter().enumerate() {
        let label = window_label(provider, w, i);
        let same = |g: &&mut Group| {
            provider == GEMINI && g.window.remaining == w.remaining && g.window.resets_at == w.resets_at
        };
        match out.iter_mut().find(same) {
            Some(g) => {
                g.labels.push(label);
                g.ids.push(&w.id);
            }
            None => out.push(Group { window: w, labels: vec![label], ids: vec![&w.id] }),
        }
    }
    out
}

pub fn reset_label(resets_at: Option<i64>, now: i64) -> String {
    let Some(reset) = resets_at else { return tr("Reset time unknown").into() };
    let minutes = (reset - now + 59).div_euclid(60);
    if minutes <= 0 {
        return tr("Awaiting quota refresh").into();
    }
    if minutes >= 1440 {
        return tr("Resets in {d} d {h} h")
            .replace("{d}", &(minutes / 1440).to_string())
            .replace("{h}", &(minutes % 1440 / 60).to_string());
    }
    tr("Resets in {h} h {m} m").replace("{h}", &(minutes / 60).to_string()).replace("{m}", &(minutes % 60).to_string())
}

/// `14:05` local time.
pub fn clock(unix: i64, tz_offset_secs: i64) -> String {
    let day = (unix + tz_offset_secs).rem_euclid(86_400);
    format!("{:02}:{:02}", day / 3600, day % 3600 / 60)
}

/// When the numbers were told: `14:05`, with the day (`18.11 14:05`) when that is a day ago or more.
pub fn moment(unix: i64, now: i64, tz_offset_secs: i64) -> String {
    if now - unix < 86_400 {
        clock(unix, tz_offset_secs)
    } else {
        crate::speedtest::history::when(unix, tz_offset_secs)
    }
}

/// `Claude · All models · 5 hr: 30% used`, the widget's hover text and accessible name.
pub fn summary(provider: usize, quota: &Quota, saved: &str) -> String {
    let name = NAMES[provider.min(2)];
    match quota.selected(saved) {
        Some(w) => {
            let index = quota.windows.iter().position(|x| x.id == w.id).unwrap_or(0);
            format!("{name} · {}: {}% {}", window_label(provider, w, index), used_percent(w.used()), tr("used"))
        }
        None => format!("{name} · {} · {}", tr("N/A"), reason(provider, quota)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: &str, remaining: f64, resets_at: Option<i64>) -> Window {
        Window { id: id.into(), label: id.to_uppercase(), remaining, resets_at, minutes: 0 }
    }

    fn quota(windows: Vec<Window>) -> Quota {
        Quota { available: true, windows, ..Quota::default() }
    }

    #[test]
    fn saved_window_wins_and_falls_back_to_the_first() {
        let q = quota(vec![window("five_hour", 70.0, None), window("seven_day", 10.0, None)]);
        assert_eq!(q.selected("seven_day").unwrap().remaining, 10.0);
        assert_eq!(q.selected("gone").unwrap().remaining, 70.0);
        assert_eq!(Quota::default().selected(""), None);
        assert_eq!(summary(0, &q, ""), "Claude · All models · 5 hr: 30% used");
    }

    fn lasting(id: &str, minutes: i64) -> Window {
        Window { minutes, ..window(id, 50.0, None) }
    }

    fn ids(provider: usize, windows: Vec<Window>) -> [String; 2] {
        ring_pair(provider, &quota(windows)).map(|w| w.map_or_else(String::new, |w| w.id.clone()))
    }

    #[test]
    fn the_rings_are_five_hours_outside_and_the_week_inside() {
        let claude = vec![window("seven_day", 1.0, None), window("five_hour", 1.0, None)];
        assert_eq!(ids(0, claude), ["five_hour", "seven_day"]);
        assert_eq!(
            ids(1, vec![window("primary", 1.0, None), window("secondary", 1.0, None)]),
            ["primary", "secondary"]
        );
        // The length wins over the position.
        assert_eq!(ids(1, vec![lasting("primary", 10_080), lasting("secondary", 300)]), ["secondary", "primary"]);
        assert_eq!(ids(1, vec![lasting("primary", 10_079)]), ["", "primary"]);
        assert_eq!(ids(1, vec![lasting("primary", 299)]), ["primary", ""]);
        // A monthly window is neither.
        assert_eq!(ids(1, vec![lasting("primary", 43_200)]), ["", ""]);
        assert_eq!(ids(2, vec![window("five_hour", 1.0, None)]), ["", ""]);
        assert_eq!(ring_pair(0, &Quota::default()), [None, None]);
    }

    #[test]
    fn the_rings_hover_text_gives_both() {
        let both = quota(vec![window("five_hour", 70.0, None), window("seven_day", 31.0, None)]);
        assert_eq!(hover(0, &both, "rings", "seven_day"), "Claude · 5 hr: 30% used · 7 days: 69% used");
        assert_eq!(hover(0, &both, "ring", "seven_day"), "Claude · All models · 7 days: 69% used");
        let one = quota(vec![window("five_hour", 70.0, None)]);
        assert_eq!(hover(0, &one, "rings", ""), "Claude · 5 hr: 30% used · 7 days: N/A");
        assert_eq!(hover(0, &Quota::default(), "rings", ""), summary(0, &Quota::default(), ""));
        let weekly_first = quota(vec![lasting("primary", 10_080)]);
        assert_eq!(window_label(1, &weekly_first.windows[0], 0), "7 days");
    }

    #[test]
    fn used_and_rounding_never_contradict() {
        assert_eq!(window("a", 100.0, None).used(), 0.0);
        assert_eq!(window("a", 70.0, None).used(), 30.0);
        assert_eq!(window("a", 0.0, None).used(), 100.0);
        assert_eq!(window("a", -5.0, None).used(), 100.0);
        assert_eq!(window("a", 120.0, None).used(), 0.0);
        assert_eq!(window("a", f64::NAN, None).used(), 0.0);

        assert_eq!(used_percent(0.0), 0);
        assert_eq!(used_percent(-1.0), 0);
        assert_eq!(used_percent(f64::NAN), 0);
        assert_eq!(used_percent(0.1), 1);
        assert_eq!(used_percent(0.4), 1);
        assert_eq!(used_percent(0.5), 1);
        assert_eq!(used_percent(30.0), 30);
        assert_eq!(used_percent(99.4), 99);
        assert_eq!(used_percent(99.5), 99);
        assert_eq!(used_percent(99.9), 99);
        assert_eq!(used_percent(100.0), 100);
        assert_eq!(used_percent(105.0), 100);

        let small_use = quota(vec![window("five_hour", 99.7, None)]);
        assert_eq!(summary(0, &small_use, ""), "Claude · All models · 5 hr: 1% used");
        let almost_out = quota(vec![window("five_hour", 0.3, None)]);
        assert_eq!(summary(0, &almost_out, ""), "Claude · All models · 5 hr: 99% used");
        let out = quota(vec![window("five_hour", 0.0, None)]);
        assert_eq!(summary(0, &out, ""), "Claude · All models · 5 hr: 100% used");
    }

    #[test]
    fn tiers_as_the_old_bar() {
        assert_eq!(tier(Some(40.0)), Tier::Accent);
        assert_eq!(tier(Some(39.9)), Tier::Amber);
        assert_eq!(tier(Some(19.0)), Tier::Red);
        assert_eq!(tier(None), Tier::Unavailable);
    }

    #[test]
    fn only_gemini_groups_shared_limits() {
        let q = quota(vec![window("a", 50.0, Some(9)), window("b", 50.0, Some(9)), window("c", 40.0, Some(9))]);
        let g = groups(2, &q);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].labels, ["A", "B"]);
        assert_eq!(g[0].ids, ["a", "b"]);
        assert_eq!(groups(0, &q).len(), 3);
    }

    #[test]
    fn reset_and_clock_texts() {
        assert_eq!(reset_label(None, 0), "Reset time unknown");
        assert_eq!(reset_label(Some(10), 10), "Awaiting quota refresh");
        assert_eq!(reset_label(Some(7_501), 0), "Resets in 2 h 6 m");
        assert_eq!(reset_label(Some(90_000), 0), "Resets in 1 d 1 h");
        assert_eq!(clock(3_600 * 23 + 300, 7_200), "01:05");
        assert_eq!(moment(1_795_005_000, 1_795_005_060, 7_200), "14:30");
        assert_eq!(moment(1_795_005_000, 1_795_105_000, 7_200), "18.11 14:30");
    }

    #[test]
    fn unavailable_says_why() {
        assert_eq!(reason(0, &Quota::default()), "Not connected. Connect Claude limits in Settings > AI");
        let q = Quota { error: "no logs".into(), ..Quota::default() };
        assert_eq!(reason(1, &q), "no logs");
    }
}
