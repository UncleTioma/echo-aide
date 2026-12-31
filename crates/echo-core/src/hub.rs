//! The home hub's persistent layout and local, deterministic presentation rules.
use serde::{Deserialize, Serialize};

pub const CATALOGUE: [&str; 11] =
    ["weather", "today", "timer", "projects", "rates", "newyear", "system", "news", "limits", "music", "sudoku"];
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
pub fn days_to_new_year(date: crate::ics::Date) -> u32 {
    let mut days = u32::from(crate::calendar::days_in_month(date.year, date.month).saturating_sub(date.day)) + 1;
    for month in date.month + 1..=12 {
        days += u32::from(crate::calendar::days_in_month(date.year, month));
    }
    days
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
    pub const ALL: [Self; 4] = [Self::Small, Self::Wide, Self::Tall, Self::Large];
    pub fn spans(self) -> (usize, usize) {
        match self {
            Self::Small => (1, 1),
            Self::Wide => (2, 1),
            Self::Tall => (1, 2),
            Self::Large => (2, 2),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "1×1",
            Self::Wide => "2×1",
            Self::Tall => "1×2",
            Self::Large => "2×2",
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
    use Size::*;
    [
        ("weather", Wide),
        ("today", Tall),
        ("timer", Small),
        ("projects", Wide),
        ("rates", Small),
        ("newyear", Small),
        ("system", Small),
        ("news", Wide),
    ]
    .into_iter()
    .map(|(id, size)| Card { id: id.into(), size })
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

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(place(&cards, 4)[2].row, 0);
    }
    #[test]
    fn edits_round_trip_and_empty_stays_empty() {
        let mut c = defaults();
        edit(&mut c, Edit::Move(0, false));
        assert_eq!(c, defaults());
        edit(&mut c, Edit::Move(0, true));
        assert_eq!(c[0].id, "today");
        edit(&mut c, Edit::Resize(0, Size::Large));
        edit(&mut c, Edit::Add("music".into()));
        edit(&mut c, Edit::Add("music".into()));
        assert_eq!(c.len(), 9);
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
        assert_eq!(days_to_new_year(crate::ics::Date::new(2028, 1, 1)), 366);
        assert_eq!(days_to_new_year(crate::ics::Date::new(2026, 12, 31)), 1);
        let hours = ["2026-12-26T11:00", "2026-12-26T12:00", "2026-12-27T01:00"].map(|time| Hour {
            time: time.into(),
            temp: 7.0,
            code: 0,
            is_day: true,
        });
        assert_eq!(next_hours(&hours, "2026-12-26", 12), [&hours[1]]);
        assert!(next_hours(&hours, "2026-12-26", 23).is_empty());
    }
    #[test]
    fn settings_migrate_and_preserve_layout_and_tool_preferences() {
        let (old, warnings) = crate::settings::parse(r#"{"enabled_home_widgets":[],"home_widgets_order":["sudoku"]}"#);
        assert!(warnings.is_empty());
        assert_eq!(old.hub_cards, defaults());
        assert!(tools(&old.enabled_home_widgets, &old.home_widgets_order).is_empty());
        let (settings, warnings) = crate::settings::parse(
            r#"{"hub_name":"Lina","hub_cards":[{"id":"music","size":"2x2"},{"id":"music"},{"id":"future"}]}"#,
        );
        assert!(warnings.is_empty());
        assert_eq!(settings.hub_cards.len(), 1);
        assert_eq!(settings.hub_cards[0].size, Size::Large);
        assert_eq!(crate::settings::parse(&crate::settings::to_json(&settings)).0, settings);
        assert!(crate::settings::parse(r#"{"hub_cards":[]}"#).0.hub_cards.is_empty());
        assert_eq!(crate::settings::parse(r#"{"hub_cards":[false]}"#).0.hub_cards, defaults());
    }
}
