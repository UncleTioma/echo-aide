//! The home hub's persistent layout and local, deterministic presentation rules.
use serde::{Deserialize, Serialize};

mod reorder;
pub use reorder::Reorder;

pub const CATALOGUE: [&str; 16] = [
    "weather",
    "today",
    "timer",
    "projects",
    "rates",
    "system",
    "news",
    "limits",
    "music",
    "sudoku",
    "forecast",
    "clipboard",
    "recorder",
    "map",
    "speedtest",
    "downloads",
];
pub const TOOLS: [&str; 6] = ["filesearch", "calculator", "map", "ipcalc", "password", "sudoku"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    pub time: String,
    pub temp: f64,
    pub code: i32,
    pub is_day: bool,
}
pub fn next_hours<'a>(hours: &'a [Hour], date: &str, hour: u32) -> Vec<&'a Hour> {
    hours
        .iter()
        .filter(|h| {
            h.time.get(..10) == Some(date)
                && h.time.get(11..13).and_then(|s| s.parse::<u32>().ok()).is_some_and(|at| at >= hour)
        })
        .collect()
}

/// The next available hours, including tomorrow when today's forecast runs out.
pub fn upcoming_hours<'a>(hours: &'a [Hour], date: &str, hour: u32) -> Vec<&'a Hour> {
    let from = format!("{date}T{hour:02}:00");
    hours.iter().filter(|h| h.time.len() == 16 && h.time >= from).take(24).collect()
}

pub fn local_date(seconds: i64) -> (crate::ics::Date, u32, u32) {
    let days = seconds.div_euclid(86400);
    let z = days + 719468;
    let (era, doe) = (z.div_euclid(146097), z.rem_euclid(146097));
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (
        crate::ics::Date::new(year as u16, month as u16, day as u16),
        seconds.rem_euclid(86400) as u32 / 3600,
        seconds.rem_euclid(3600) as u32 / 60,
    )
}

/// Entries have already passed the clipboard service's privacy and retention rules.
pub fn clipboard_notes(entries: &[crate::clip::Entry]) -> Vec<String> {
    let mut texts: Vec<_> = entries
        .iter()
        .filter_map(|e| if let crate::clip::Body::Text { text, .. } = &e.body { Some((e.at, text)) } else { None })
        .collect();
    texts.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    texts
        .into_iter()
        .filter_map(|(_, text)| {
            let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            (!line.is_empty()).then_some(line)
        })
        .take(3)
        .collect()
}

pub fn agenda_rows(events: &[crate::ics::Event]) -> Vec<(String, String)> {
    events
        .iter()
        .map(|e| {
            let at = if e.all_day {
                crate::i18n::tr("All day").into()
            } else {
                format!("{:02}:{:02}", e.start.minute / 60, e.start.minute % 60)
            };
            (e.title.clone(), if e.location.is_empty() { at } else { format!("{at} · {}", e.location) })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    #[default]
    #[serde(rename = "1x1")]
    Small,
    #[serde(rename = "2x1")]
    Wide,
    #[serde(rename = "1x2")]
    Tall,
    #[serde(rename = "2x2")]
    Large,
}
impl Size {
    pub const ALL: [Self; 3] = [Self::Small, Self::Wide, Self::Large];
    pub fn spans(self) -> (usize, usize) {
        match self {
            Self::Small => (1, 1),
            Self::Wide => (2, 1),
            Self::Tall => (1, 1),
            Self::Large => (3, 1),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "S",
            Self::Wide => "M",
            Self::Tall => "S",
            Self::Large => "L",
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: String,
    #[serde(default)]
    pub size: Size,
}
pub fn defaults() -> Vec<Card> {
    ["today", "forecast", "rates", "system", "news", "music"]
        .into_iter()
        .map(|id| Card { id: id.into(), size: Size::Small })
        .collect()
}
pub fn normalize(cards: &mut Vec<Card>) {
    let mut seen = std::collections::HashSet::new();
    cards.retain(|c| CATALOGUE.contains(&c.id.as_str()) && seen.insert(c.id.clone()));
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Move(usize, bool),
    Resize(usize, Size),
    Remove(usize),
    Add(String),
}
pub fn edit(cards: &mut Vec<Card>, edit: Edit) {
    match edit {
        Edit::Move(i, later) => {
            let j = if later { i.checked_add(1) } else { i.checked_sub(1) };
            if let Some(j) = j.filter(|j| *j < cards.len() && i < cards.len()) {
                cards.swap(i, j);
            }
        }
        Edit::Resize(i, size) => {
            if let Some(c) = cards.get_mut(i) {
                c.size = size;
            }
        }
        Edit::Remove(i) => {
            if i < cards.len() {
                cards.remove(i);
            }
        }
        Edit::Add(id) => {
            if CATALOGUE.contains(&id.as_str()) && !cards.iter().any(|c| c.id == id) {
                cards.push(Card { id, size: Size::Small });
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub column: usize,
    pub row: usize,
    pub width: usize,
    pub height: usize,
}
/// First vacant rectangle, scanning from the start for every card (CSS row dense).
pub fn place(cards: &[Card], columns: usize) -> Vec<Placement> {
    let columns = columns.max(1);
    let mut occupied = vec![[false; 4]; cards.len() * 2 + 2];
    let columns = columns.min(4);
    cards
        .iter()
        .map(|c| {
            let (w, h) = c.size.spans();
            let w = w.min(columns);
            for row in 0..occupied.len() - h + 1 {
                for column in 0..=columns - w {
                    if (row..row + h).all(|y| (column..column + w).all(|x| !occupied[y][x])) {
                        for cells in occupied.iter_mut().skip(row).take(h) {
                            cells[column..column + w].fill(true);
                        }
                        return Placement { column, row, width: w, height: h };
                    }
                }
            }
            unreachable!("two rows per card always fit")
        })
        .collect()
}
pub fn columns(width: f32) -> usize {
    if width >= 840.0 {
        3
    } else if width >= 550.0 {
        2
    } else {
        1
    }
}

pub fn greeting(hour: u32) -> &'static str {
    match hour {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        18..=22 => "Good evening",
        _ => "Still up",
    }
}
pub fn display_name<'a>(setting: &'a str, account: &'a str) -> &'a str {
    if setting.trim().is_empty() {
        account.split_whitespace().next().unwrap_or("")
    } else {
        setting.trim()
    }
}
pub fn summary(events: usize, projects: usize, timer: bool) -> &'static str {
    if timer {
        "A timer is running. Your hub keeps the essentials close."
    } else if events > 0 {
        "Your next events are ready to view."
    } else if projects > 0 {
        "Your projects are ready when you are."
    } else {
        "This is your hub. Put here what you want to see first."
    }
}
pub fn tools(enabled: &[String], order: &[String]) -> Vec<&'static str> {
    let mut tools: Vec<_> = TOOLS.into_iter().filter(|id| enabled.iter().any(|s| s == id)).collect();
    tools.sort_by_key(|id| order.iter().position(|s| s == id).unwrap_or(usize::MAX));
    tools
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Daylight {
    Dawn,
    Day,
    Evening,
    Night,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkyWeather {
    Clear,
    Cloudy,
    Rain,
    Storm,
    Snow,
    Fog,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scene {
    pub season: Season,
    pub light: Daylight,
    pub weather: SkyWeather,
}
/// All times are city-local minutes. Missing solar data uses a quiet local-time fallback.
pub fn scene(month: u16, latitude: Option<f64>, minute: u32, solar: Option<(u32, u32)>, code: Option<i32>) -> Scene {
    let month = if latitude.is_some_and(|l| l < 0.0) { (month + 5) % 12 + 1 } else { month };
    let season = match month {
        3..=5 => Season::Spring,
        6..=8 => Season::Summer,
        9..=11 => Season::Autumn,
        _ => Season::Winter,
    };
    let (rise, set) = solar.filter(|(r, s)| r < s && *s <= 1440).unwrap_or((360, 1080));
    let light = if minute < rise.saturating_sub(45) || minute >= set.saturating_add(90) {
        Daylight::Night
    } else if minute < rise + 30 {
        Daylight::Dawn
    } else if minute < set.saturating_sub(30) {
        Daylight::Day
    } else {
        Daylight::Evening
    };
    let weather = match code.unwrap_or(0) {
        1..=3 => SkyWeather::Cloudy,
        45 | 48 => SkyWeather::Fog,
        51..=67 | 80..=82 => SkyWeather::Rain,
        71..=77 | 85 | 86 => SkyWeather::Snow,
        95..=99 => SkyWeather::Storm,
        _ => SkyWeather::Clear,
    };
    Scene { season, light, weather }
}
pub fn clock_minutes(time: &str) -> Option<u32> {
    let h: u32 = time.get(11..13)?.parse().ok()?;
    let m: u32 = time.get(14..16)?.parse().ok()?;
    (h < 24 && m < 60).then_some(h * 60 + m)
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SkyData {
    #[serde(default)]
    pub utc_offset_seconds: Option<i32>,
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
    pub sunrise: String,
    pub sunset: String,
    pub code: Option<i32>,
    pub daily: Vec<Day>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub date: String,
    pub min: f64,
    pub max: f64,
    pub code: i32,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scenes_follow_hemisphere_solar_boundaries_and_weather() {
        assert_eq!(scene(12, Some(-34.0), 720, None, None).season, Season::Summer);
        assert_eq!(scene(12, Some(50.0), 720, None, None).season, Season::Winter);
        let solar = Some((480, 960));
        assert_eq!(
            [420, 460, 720, 970, 1100].map(|m| scene(3, None, m, solar, None).light),
            [Daylight::Night, Daylight::Dawn, Daylight::Day, Daylight::Evening, Daylight::Night]
        );
        assert_eq!(
            [0, 3, 45, 61, 75, 95].map(|c| scene(1, None, 0, None, Some(c)).weather),
            [
                SkyWeather::Clear,
                SkyWeather::Cloudy,
                SkyWeather::Fog,
                SkyWeather::Rain,
                SkyWeather::Snow,
                SkyWeather::Storm
            ]
        );
        assert_eq!(clock_minutes("2026-12-31T07:45"), Some(465));
        assert_eq!(clock_minutes("2026-12-31T25:00"), None);
    }
    #[test]
    fn legacy_sizes_fit_single_rows_and_three_columns() {
        for (json, span) in [("1x1", 1), ("2x1", 2), ("1x2", 1), ("2x2", 3)] {
            let size: Size = serde_json::from_str(&format!("\"{json}\"")).unwrap();
            assert_eq!(size.spans(), (span, 1));
        }
        assert_eq!([288.0, 548.0, 550.0, 838.0, 840.0, 948.0].map(columns), [1, 1, 2, 2, 3, 3]);
        for columns in 1..=3 {
            assert!(place(&defaults(), columns).iter().all(|p| p.column + p.width <= columns && p.height == 1));
        }
    }
    #[test]
    fn dense_fills_holes_and_never_overlaps() {
        for columns in [2, 4] {
            let p = place(&defaults(), columns);
            let mut used = std::collections::HashSet::new();
            for r in p {
                assert!(r.column + r.width <= columns);
                for y in r.row..r.row + r.height {
                    for x in r.column..r.column + r.width {
                        assert!(used.insert((x, y)));
                    }
                }
            }
        }
        let cards =
            [Card { id: "a".into(), size: Size::Tall }, Card { id: "b".into(), size: Size::Large }, Card::default()];
        assert_eq!(place(&cards, 4)[2].row, 1);
    }
    #[test]
    fn edits_round_trip_and_empty_stays_empty() {
        let mut c = defaults();
        edit(&mut c, Edit::Move(0, false));
        assert_eq!(c, defaults());
        edit(&mut c, Edit::Move(0, true));
        assert_eq!(c[0].id, "forecast");
        edit(&mut c, Edit::Resize(0, Size::Large));
        edit(&mut c, Edit::Add("music".into()));
        edit(&mut c, Edit::Add("music".into()));
        assert_eq!(c.len(), defaults().len());
        edit(&mut c, Edit::Add("downloads".into()));
        assert_eq!(c.last().map(|c| c.id.as_str()), Some("downloads"));
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Card>>(&json).unwrap(), c);
        while !c.is_empty() {
            edit(&mut c, Edit::Remove(0));
        }
        normalize(&mut c);
        assert!(c.is_empty());
    }
    #[test]
    fn local_header_and_legacy_tools() {
        assert_eq!(
            [0, 5, 11, 12, 17, 18, 22, 23].map(greeting),
            [
                "Still up",
                "Good morning",
                "Good morning",
                "Good afternoon",
                "Good afternoon",
                "Good evening",
                "Good evening",
                "Still up"
            ]
        );
        assert_eq!(display_name("", "Ada Example"), "Ada");
        assert_eq!(display_name("  Lina ", "Ada"), "Lina");
        assert_eq!(display_name("", ""), "");
        assert_eq!(
            tools(&["map".into(), "timer".into(), "sudoku".into()], &["sudoku".into(), "map".into()]),
            ["sudoku", "map"]
        );
        assert!(summary(0, 0, false).starts_with("This is"));
    }
    #[test]
    fn local_dates_and_only_remaining_hours_of_the_day() {
        let (date, hour, minute) = local_date(0);
        assert_eq!((date, hour, minute), (crate::ics::Date::new(1970, 1, 1), 0, 0));
        let hours = ["2026-12-26T11:00", "2026-12-26T12:00", "2026-12-27T01:00"].map(|time| Hour {
            time: time.into(),
            temp: 7.0,
            code: 0,
            is_day: true,
        });
        assert_eq!(next_hours(&hours, "2026-12-26", 12), [&hours[1]]);
        assert!(next_hours(&hours, "2026-12-26", 23).is_empty());
        assert_eq!(upcoming_hours(&hours, "2026-12-26", 23), [&hours[2]]);
    }
    #[test]
    fn clipboard_notes_are_recent_text_only_single_lines_and_limited() {
        use crate::clip::{Body, Entry};
        let entry =
            |id, at, body| Entry { id, at, body, hash: 0, source: String::new(), pinned: false, bytes: 0, rich: false };
        let entries = vec![
            entry(1, 1, Body::Text { text: "old".into(), more: false }),
            entry(2, 5, Body::Image { width: 10, height: 10 }),
            entry(3, 4, Body::Text { text: "first\nsecond".into(), more: false }),
            entry(4, 6, Body::Text { text: "  newest  ".into(), more: false }),
            entry(5, 3, Body::Text { text: "third".into(), more: false }),
            entry(6, 7, Body::Text { text: " \n ".into(), more: false }),
        ];
        assert_eq!(clipboard_notes(&entries), ["newest", "first second", "third"]);
        assert!(clipboard_notes(&[]).is_empty());
    }

    #[test]
    fn settings_migrate_and_preserve_layout_and_tool_preferences() {
        let (old, warnings) = crate::settings::parse(r#"{"enabled_home_widgets":[],"home_widgets_order":["sudoku"]}"#);
        assert!(warnings.is_empty());
        assert_eq!(old.hub_cards_8a, defaults());
        let legacy = crate::settings::parse(r#"{"hub_cards":[{"id":"music","size":"2x2"}]}"#).0;
        assert_eq!(legacy.hub_cards_8a, defaults());
        assert!(legacy.hub_cards_8a.iter().all(|c| c.size == Size::Small));
        assert_eq!(
            legacy.hub_cards_8a.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["today", "forecast", "rates", "system", "news", "music"]
        );
        assert!(tools(&old.enabled_home_widgets, &old.home_widgets_order).is_empty());
        let (settings, warnings) = crate::settings::parse(
            r#"{"hub_name":"Lina","hub_cards_8a":[{"id":"music","size":"2x2"},{"id":"music"},{"id":"future"}]}"#,
        );
        assert!(warnings.is_empty());
        assert_eq!(settings.hub_cards_8a.len(), 1);
        assert_eq!(settings.hub_cards_8a[0].size, Size::Large);
        assert!(!settings.hub_cards_8a.iter().any(|c| c.id == "downloads"));
        assert_eq!(crate::settings::parse(&crate::settings::to_json(&settings)).0, settings);
        assert!(crate::settings::parse(r#"{"hub_cards_8a":[]}"#).0.hub_cards_8a.is_empty());
        assert_eq!(crate::settings::parse(r#"{"hub_cards_8a":[false]}"#).0.hub_cards_8a, defaults());
    }
}

/// A record only needs compositor work while its visible hub can show motion.
pub fn record_spins(playing: bool, hub_visible: bool, record_visible: bool, reduced: bool) -> bool {
    playing && hub_visible && record_visible && !reduced
}

#[cfg(test)]
mod record_tests {
    #[test]
    fn playback_visibility_and_motion_gate_the_record() {
        for (playing, hub, visible, reduced, expected, reason) in [
            (true, true, true, false, true, "visible playback"),
            (false, true, true, false, false, "paused or no session"),
            (true, false, true, false, false, "chat open or window hidden"),
            (true, true, false, false, false, "scrolled away or removed"),
            (true, true, true, true, false, "app or Windows reduced motion"),
        ] {
            assert_eq!(super::record_spins(playing, hub, visible, reduced), expected, "{reason}");
        }
    }
}

/// CPU counters include idle in total; unchanged or reset counters have no new reading.
pub fn cpu_percent(before: (u64, u64), now: (u64, u64)) -> Option<f64> {
    let total = now.1.checked_sub(before.1).filter(|t| *t > 0)?;
    let idle = now.0.checked_sub(before.0)?;
    Some(100.0 * (1.0 - idle as f64 / total as f64).clamp(0.0, 1.0))
}

#[cfg(test)]
mod data_tests {
    #[test]
    fn cpu_uses_startup_baseline_without_waiting() {
        assert_eq!(super::cpu_percent((100, 200), (120, 300)), Some(80.0));
        assert_eq!(super::cpu_percent((100, 200), (100, 200)), None);
        assert_eq!(super::cpu_percent((100, 200), (10, 20)), None);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RatesChoice {
    pub pairs: Vec<(String, String)>,
}
impl<'de> Deserialize<'de> for RatesChoice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Raw {
            pairs: Vec<(String, String)>,
            symbols: Vec<String>,
            base: String,
        }
        let raw = Raw::deserialize(deserializer)?;
        let mut choice = if !raw.pairs.is_empty() {
            Self { pairs: raw.pairs }
        } else {
            let base = raw.base.trim().to_ascii_uppercase();
            if !raw.symbols.is_empty() {
                let to = if valid_currency_code(&base) { base } else { "UAH".into() };
                Self {
                    pairs: raw
                        .symbols
                        .into_iter()
                        .map(|from| {
                            let target = if from.trim().eq_ignore_ascii_case(&to) && to == "UAH" {
                                "USD".into()
                            } else {
                                to.clone()
                            };
                            (from, target)
                        })
                        .collect(),
                }
            } else if valid_currency_code(&base) {
                let mut pairs = Vec::new();
                for code in ["USD", "EUR", "PLN", "GBP", "CHF"] {
                    if code != base {
                        pairs.push((code.to_owned(), base.clone()));
                    }
                    if pairs.len() == 3 {
                        break;
                    }
                }
                Self { pairs }
            } else {
                Self::default()
            }
        };
        choice.normalize();
        Ok(choice)
    }
}
fn valid_currency_code(s: &str) -> bool {
    (2..=12).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}
impl RatesChoice {
    pub fn selection(&self, main: &str, base: &str) -> Vec<(String, String)> {
        if !self.pairs.is_empty() {
            return self.pairs.clone();
        }
        let base = if valid_currency_code(base.trim()) { base.trim().to_ascii_uppercase() } else { "UAH".into() };
        let main = main.trim().to_ascii_uppercase();
        let mut values = Vec::new();
        for code in [main.as_str(), "USD", "EUR", "PLN", "GBP", "CHF"] {
            if !code.is_empty() && code != base && !values.iter().any(|(f, _)| f == code) {
                values.push((code.to_owned(), base.clone()));
            }
            if values.len() == 3 {
                break;
            }
        }
        values
    }
    pub fn normalize(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.pairs = self
            .pairs
            .iter()
            .filter_map(|(from, to)| {
                let from = from.trim().to_ascii_uppercase();
                let to = to.trim().to_ascii_uppercase();
                (valid_currency_code(&from) && valid_currency_code(&to) && seen.insert((from.clone(), to.clone())))
                    .then_some((from, to))
            })
            .take(3)
            .collect();
    }
}

pub fn format_rate(value: f64) -> String {
    if !value.is_finite() {
        return "—".into();
    }
    let abs = value.abs();
    let decimals = if abs >= 10_000.0 {
        0
    } else if abs >= 1.0 {
        2
    } else {
        6
    };
    let text = format!("{abs:.decimals$}");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let negative = value < 0.0 && text.bytes().any(|b| matches!(b, b'1'..=b'9'));
    let mut out = String::from(if negative { "-" } else { "" });
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
    }
    out
}

/// An explicit map location wins over weather; no city means an actionable empty card.
pub fn map_city<'a>(own: &'a str, weather: &'a str) -> &'a str {
    if own.trim().is_empty() {
        weather.trim()
    } else {
        own.trim()
    }
}

#[cfg(test)]
mod retired_card_tests {
    #[test]
    fn saved_layout_drops_retired_cards_without_losing_others() {
        let (settings, warnings) = crate::settings::parse(
            r#"{"hub_cards_8a":[{"id":"today","size":"1x1"},{"id":"newyear","size":"2x2"},{"id":"sudoku","size":"2x1"}]}"#,
        );
        assert!(warnings.is_empty());
        assert_eq!(settings.hub_cards_8a.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["today", "sudoku"]);
        assert_eq!(settings.hub_cards_8a[1].size, super::Size::Wide);
    }
}

#[cfg(test)]
mod choice_tests {
    use super::*;
    #[test]
    fn selections_survive_restart_and_default_remains_compatible() {
        let (s, warnings) =
            crate::settings::parse(r#"{"hub_rates":{"symbols":["btc","EUR","SOL","GBP"],"base":"uah"}}"#);
        assert!(warnings.is_empty());
        assert_eq!(
            s.hub_rates.pairs,
            [("BTC".into(), "UAH".into()), ("EUR".into(), "UAH".into()), ("SOL".into(), "UAH".into())]
        );
        assert_eq!(crate::settings::parse(&crate::settings::to_json(&s)).0, s);

        let (base_only, warnings) = crate::settings::parse(r#"{"hub_rates":{"symbols":[],"base":"pln"}}"#);
        assert!(warnings.is_empty());
        assert_eq!(
            base_only.hub_rates.pairs,
            [("USD".into(), "PLN".into()), ("EUR".into(), "PLN".into()), ("GBP".into(), "PLN".into())]
        );

        let (fresh, warnings) = crate::settings::parse(
            r#"{"hub_rates":{"pairs":[["eth","usd"],["usd","uah"],["uah","pln"],["eur","usd"]]}}"#,
        );
        assert!(warnings.is_empty());
        assert_eq!(
            fresh.hub_rates.pairs,
            [("ETH".into(), "USD".into()), ("USD".into(), "UAH".into()), ("UAH".into(), "PLN".into())]
        );
        assert_eq!(crate::settings::parse(&crate::settings::to_json(&fresh)).0, fresh);

        assert_eq!(crate::settings::Settings::default().hub_rates, RatesChoice::default());
        assert_eq!(
            RatesChoice::default().selection("USD", "UAH"),
            [("USD".into(), "UAH".into()), ("EUR".into(), "UAH".into()), ("PLN".into(), "UAH".into())]
        );
    }
    #[test]
    fn map_follows_weather_unless_it_has_its_own_city() {
        assert_eq!(map_city("", " Lviv "), "Lviv");
        assert_eq!(map_city(" Odesa ", "Lviv"), "Odesa");
        assert_eq!(map_city("", ""), "");
    }
    #[test]
    fn ticket_rates_group_thousands_drop_large_decimals_and_keep_small_precision() {
        assert_eq!(format_rate(49_078.4), "49\u{a0}078");
        assert_eq!(format_rate(49_078.65), "49\u{a0}079");
        assert_eq!(format_rate(10_000.0), "10\u{a0}000");
        assert_eq!(format_rate(1_234_567.89), "1\u{a0}234\u{a0}568");
        assert_eq!(format_rate(9_999.99), "9\u{a0}999.99");
        assert_eq!(format_rate(1_234.5), "1\u{a0}234.50");
        assert_eq!(format_rate(42.15), "42.15");
        assert_eq!(format_rate(1.0), "1.00");
        assert_eq!(format_rate(0.023456), "0.023456");
        assert_eq!(format_rate(0.000123), "0.000123");
        assert_eq!(format_rate(-12_345.4), "-12\u{a0}345");
        assert_eq!(format_rate(-0.0000001), "0.000000");
        assert_eq!(format_rate(f64::NAN), "—");
        assert_eq!(format_rate(f64::INFINITY), "—");
        assert_eq!(crate::widgets::format_money(49_078.4), "49078.40");
    }
}

/// Share the existing quota labels and use percentages; never create sample readings.
pub fn limits_rows(quotas: &[crate::quota_view::Quota; 3]) -> Vec<(String, String)> {
    quotas
        .iter()
        .enumerate()
        .filter(|(_, q)| q.available)
        .flat_map(|(i, q)| {
            q.windows.iter().enumerate().map(move |(j, w)| {
                (
                    format!("{} - {}", crate::quota_view::NAMES[i], crate::quota_view::window_label(i, w, j)),
                    format!("{}%", crate::quota_view::used_percent(w.used())),
                )
            })
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlayerChoice {
    #[default]
    Unset,
    Nothing,
    App(crate::music_player::Player),
}

impl<'de> Deserialize<'de> for PlayerChoice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum Raw {
            Unset,
            Echo,
            Nothing,
            App(crate::music_player::Player),
        }
        match Raw::deserialize(deserializer)? {
            Raw::Unset | Raw::Echo => Ok(Self::Unset),
            Raw::Nothing => Ok(Self::Nothing),
            Raw::App(player) => Ok(Self::App(player)),
        }
    }
}

impl PlayerChoice {
    pub fn normalize(&mut self) {
        if let Self::App(player) = self {
            player.name = player.name.trim().to_owned();
            player.target = player.target.trim().to_owned();
            player.exe = player.exe.trim().to_owned();
            player.aumid = player.aumid.trim().to_owned();
            if player.name.is_empty() || player.target.is_empty() {
                *self = Self::Unset;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerClick {
    Choose,
    Nothing,
    ShowWindow(crate::apps::WindowId),
    LaunchApp,
}

pub fn click_player(choice: &PlayerChoice, groups: &[crate::apps::AppGroup], playing_app: Option<&str>) -> PlayerClick {
    match crate::music_player::click(choice, groups, playing_app, false) {
        crate::music_player::Click::Choose => PlayerClick::Choose,
        crate::music_player::Click::Nothing | crate::music_player::Click::Wait => PlayerClick::Nothing,
        crate::music_player::Click::Show(id) => PlayerClick::ShowWindow(id),
        crate::music_player::Click::Start => PlayerClick::LaunchApp,
    }
}

pub fn player_label(choice: &PlayerChoice) -> String {
    match choice {
        PlayerChoice::Unset => crate::i18n::tr("Open player").into(),
        PlayerChoice::Nothing => crate::i18n::tr("Don't open anything").into(),
        PlayerChoice::App(player) => crate::i18n::tr_args("Open {name}", &[("name", player.name.as_str())]),
    }
}

pub fn player_choice_name(choice: &PlayerChoice) -> String {
    match choice {
        PlayerChoice::Unset => crate::i18n::tr("Ask on first click").into(),
        PlayerChoice::Nothing => crate::i18n::tr("Don't open anything").into(),
        PlayerChoice::App(player) => player.name.clone(),
    }
}

#[cfg(test)]
mod limits_tests {
    use super::*;
    #[test]
    fn cached_limits_are_not_gated_by_bar_placement_and_missing_limits_have_a_reason() {
        use crate::quota_view::{Quota, Window};
        let mut quotas: [Quota; 3] = Default::default();
        assert!(limits_rows(&quotas).is_empty());
        assert!(!crate::quota_view::reason(0, &quotas[0]).is_empty());
        quotas[1] = Quota {
            available: true,
            windows: vec![Window { id: "primary".into(), remaining: 62.0, ..Window::default() }],
            ..Quota::default()
        };
        let rows = limits_rows(&quotas);
        assert!(rows[0].0.contains("ChatGPT"));
        assert_eq!(rows[0].1, "38%");
    }
    #[test]
    fn explicit_map_location_survives_restart() {
        let s = crate::settings::Settings {
            map_location: Some(crate::widgets::map::MapLocation {
                lat: 46.48,
                lon: 30.72,
                display_name: "Odesa".into(),
            }),
            ..Default::default()
        };
        let restored = crate::settings::parse(&crate::settings::to_json(&s)).0;
        assert_eq!(restored.map_location, s.map_location);
    }
    #[test]
    fn hub_player_choice_persists_normalizes_and_decides_clicks() {
        use crate::apps::{AppGroup, Identity, Window};
        use crate::music_player::{self, Player};

        assert_eq!(crate::settings::Settings::default().hub_player, PlayerChoice::Unset);
        let (parsed, warnings) = crate::settings::parse("{}");
        assert!(warnings.is_empty());
        assert_eq!(parsed.hub_player, PlayerChoice::Unset);
        assert_eq!(player_label(&parsed.hub_player), "Open player");
        assert_eq!(player_choice_name(&parsed.hub_player), "Ask on first click");
        assert_eq!(click_player(&parsed.hub_player, &[], None), PlayerClick::Choose);

        let (migrated_echo, echo_warnings) =
            crate::settings::parse(r#"{"hub_player":{"kind":"echo"},"hub_name":"Olena"}"#);
        assert!(echo_warnings.is_empty());
        assert_eq!(migrated_echo.hub_player, PlayerChoice::Unset);
        assert_eq!(migrated_echo.hub_name, "Olena");

        let nothing = crate::settings::Settings { hub_player: PlayerChoice::Nothing, ..Default::default() };
        let restored_nothing = crate::settings::parse(&crate::settings::to_json(&nothing)).0;
        assert_eq!(restored_nothing.hub_player, PlayerChoice::Nothing);
        assert_eq!(player_label(&PlayerChoice::Nothing), "Don't open anything");
        assert_eq!(player_choice_name(&PlayerChoice::Nothing), "Don't open anything");
        assert_eq!(click_player(&PlayerChoice::Nothing, &[], None), PlayerClick::Nothing);

        let player = Player {
            name: "Spotify".into(),
            target: r"C:\SM\Spotify.lnk".into(),
            exe: r"C:\Apps\Spotify\Spotify.exe".into(),
            aumid: "Spotify.Shortcut".into(),
        };
        let with_app =
            crate::settings::Settings { hub_player: PlayerChoice::App(player.clone()), ..Default::default() };
        let restored_app = crate::settings::parse(&crate::settings::to_json(&with_app)).0;
        assert_eq!(restored_app.hub_player, PlayerChoice::App(player.clone()));
        assert_eq!(player_label(&restored_app.hub_player), "Open Spotify");
        assert_eq!(player_choice_name(&restored_app.hub_player), "Spotify");
        assert_eq!(click_player(&restored_app.hub_player, &[], Some("vlc.exe")), PlayerClick::LaunchApp);

        let id = Identity { exe_path: player.exe.clone(), aumid: String::new(), ..Identity::default() };
        let group = AppGroup {
            identity: id.clone(),
            windows: vec![Window { id: 42, identity: id, ..Window::default() }],
            ..AppGroup::default()
        };
        let vlc_id = Identity { exe_path: r"C:\Apps\VLC\vlc.exe".into(), aumid: String::new(), ..Identity::default() };
        let vlc_group = AppGroup {
            identity: vlc_id.clone(),
            windows: vec![Window { id: 99, identity: vlc_id, ..Window::default() }],
            ..AppGroup::default()
        };
        let groups = [group, vlc_group];
        assert_eq!(click_player(&restored_app.hub_player, &groups, Some("vlc.exe")), PlayerClick::ShowWindow(42));
        assert_eq!(click_player(&PlayerChoice::Unset, &groups, Some("vlc.exe")), PlayerClick::ShowWindow(99));
        assert_eq!(click_player(&PlayerChoice::Nothing, &groups, Some("vlc.exe")), PlayerClick::ShowWindow(99));
        assert_eq!(click_player(&PlayerChoice::Unset, &groups, Some("unknown.exe")), PlayerClick::Nothing);

        let invalid = crate::settings::parse(r#"{"hub_player":{"kind":"app","name":" ","target":""}}"#).0;
        assert_eq!(invalid.hub_player, PlayerChoice::Unset);
        let (bad, bad_warnings) = crate::settings::parse(r#"{"hub_player":123}"#);
        assert!(!bad_warnings.is_empty());
        assert_eq!(bad.hub_player, PlayerChoice::Unset);

        let scan = crate::catalog::RawScan {
            shortcuts: [
                ("Spotify", r"C:\a\spotify.exe"),
                ("Apple Music", r"C:\a\am.exe"),
                ("YouTube Music app", r"C:\a\ytm.exe"),
                ("foobar2000", r"C:\a\fb.exe"),
                ("AIMP", r"C:\a\aimp.exe"),
                ("VLC", r"C:\a\vlc.exe"),
                ("Windows Media Player", r"C:\a\wmp.exe"),
                ("winamp", r"C:\a\winamp.exe"),
                ("MusicBee", r"C:\a\mb.exe"),
                ("Deezer", r"C:\a\deezer.exe"),
                ("TIDAL", r"C:\a\tidal.exe"),
                ("Notepad", r"C:\a\notepad.exe"),
            ]
            .into_iter()
            .map(|(n, t)| crate::catalog::ShortcutRaw {
                path: format!(r"C:\SM\{n}.lnk"),
                target: Some(t.into()),
                icon: None,
            })
            .collect(),
            ..Default::default()
        };
        let all = music_player::apps(&scan);
        let found = music_player::players(&all);
        assert_eq!(found.len(), 11);
        assert!(!found.iter().any(|p| p.name == "Notepad"));
    }
}
