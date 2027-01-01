//! Forecast presentation rules shared by the bar and its cards.
use crate::{calendar, i18n::tr, ics::Date};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Forecast {
    #[default]
    Now,
    Day,
    Week,
}
impl Forecast {
    pub fn variant(variant: &str) -> Self {
        match variant {
            "day" => Self::Day,
            "week" => Self::Week,
            _ => Self::Now,
        }
    }
    pub fn label(self) -> &'static str {
        tr(match self {
            Self::Now => "Now",
            Self::Day => "Day",
            Self::Week => "Week",
        })
    }
}

pub fn degrees(value: f64) -> String {
    format!("{:.0}°", value.round() + 0.0)
}

pub fn temp_range(min: f64, max: f64) -> String {
    format!("{} / {}", degrees(min), degrees(max))
}

pub fn forecast_day_label(index: usize, date: &str) -> &str {
    if index == 0 {
        tr("Today")
    } else {
        weekday(date).unwrap_or(date)
    }
}

/// City-local ISO minute; the offset comes from the same timezone=auto response.
pub fn local_time(utc: i64, offset: i32) -> String {
    let secs = utc.saturating_add(i64::from(offset));
    let date = Date::new(1970, 1, 1).plus_days(secs.div_euclid(86400));
    let minute = secs.rem_euclid(86400) / 60;
    format!("{:04}-{:02}-{:02}T{:02}:{:02}", date.year, date.month, date.day, minute / 60, minute % 60)
}

pub fn weekday(date: &str) -> Option<&'static str> {
    weekday_for(date, crate::i18n::language())
}

pub fn weekday_for(date: &str, lang: crate::i18n::Language) -> Option<&'static str> {
    if date.len() != 10 || !date.is_ascii() || date.as_bytes()[4] != b'-' || date.as_bytes()[7] != b'-' {
        return None;
    }
    let mut parts = date.split('-');
    let y = parts.next()?.parse::<u16>().ok()?;
    let m = parts.next()?.parse::<u16>().ok()?;
    let d = parts.next()?.parse::<u16>().ok()?;
    if parts.next().is_some() || y == 0 || !(1..=12).contains(&m) || d == 0 || d > calendar::days_in_month(y, m) {
        return None;
    }
    let day = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][calendar::weekday_monday_first(y, m, d)];
    Some(crate::i18n::tr_in_for(lang, "weekday", day))
}

/// At least two complete columns, otherwise use the small face.
pub fn columns(width: f32, height: f32, compact: bool, week: bool) -> usize {
    if compact || height < 28.0 || !width.is_finite() {
        return 0;
    }
    let count = ((width - 8.0).max(0.0) / if week { 96.0 } else { 72.0 }) as usize;
    if count < 2 {
        0
    } else {
        count.min(if week { 7 } else { 24 })
    }
}

/// ISO local times sort chronologically. A reading at the current minute is upcoming.
pub fn upcoming(time: &str, now: &str) -> bool {
    time.len() == 16
        && time.is_ascii()
        && time.as_bytes()[10] == b'T'
        && weekday(&time[..10]).is_some()
        && time[11..13].parse::<u8>().is_ok_and(|h| h < 24)
        && time.as_bytes()[13] == b':'
        && time[14..].parse::<u8>().is_ok_and(|m| m < 60)
        && time >= now
}

pub fn in_window(time: &str, now: &str, end: &str) -> bool {
    upcoming(time, now) && time < end
}

pub fn day_in_window(date: &str, today: &str, end: &str) -> bool {
    weekday(date).is_some() && date >= today && date < end
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates_and_city_offsets() {
        assert_eq!(local_time(0, -3600), "1969-12-31T23:00");
        assert_eq!(local_time(0, 7200), "1970-01-01T02:00");
        assert_eq!(weekday("2026-12-28"), Some(tr("Mon")));
        assert_eq!(weekday("2024-02-29"), Some(tr("Thu")));
        assert_eq!(weekday("2026-02-29"), None);
        assert_eq!(weekday("2026-1-01"), None);
        assert!(day_in_window("2027-01-01", "2026-12-30", "2027-01-06"));
        assert!(!day_in_window("2026-12-29", "2026-12-30", "2027-01-06"));
        assert!(!day_in_window("2027-01-06", "2026-12-30", "2027-01-06"));
    }
    #[test]
    fn past_hours_and_midnight() {
        assert!(!upcoming("2026-12-30T23:00", "2026-12-30T23:01"));
        assert!(upcoming("2026-12-31T00:00", "2026-12-30T23:01"));
        assert!(!in_window("2027-01-01T00:00", "2026-12-30T23:01", "2026-12-31T23:01"));
    }
    #[test]
    fn saved_current_variants_and_new_forecasts_survive_import() {
        use crate::settings::{import, variants};
        assert_eq!(variants("weather"), ["chip", "details", "day", "week"]);
        for variant in variants("weather") {
            let json = format!(
                r#"{{"bar_layout":{{"version":5,"entries":[{{"id":"weather","type":"widget","variant":"{variant}"}}]}}}}"#
            );
            let settings = import::parse(&json).settings;
            let entry = settings.bar_layout.entries.iter().find(|e| e.id == "weather").unwrap();
            assert_eq!(&entry.variant, variant);
        }
    }

    #[test]
    fn strips_fit_or_fall_back() {
        assert_eq!(columns(240.0, 36.0, false, false), 3);
        assert_eq!(columns(300.0, 36.0, false, true), 3);
        for (w, h, c) in [(36.0, 240.0, false), (240.0, 24.0, false), (240.0, 36.0, true), (140.0, 36.0, false)] {
            assert_eq!(columns(w, h, c, false), 0);
        }
        assert_eq!(degrees(-0.1), "0°");
        assert_eq!(temp_range(-0.1, 4.4), "0° / 4°");
        assert_eq!(forecast_day_label(0, "2026-12-28"), tr("Today"));
        assert_eq!(forecast_day_label(1, "2026-12-28"), tr("Mon"));
        assert_eq!(forecast_day_label(2, "bad-date"), "bad-date");
    }

    #[test]
    fn ukrainian_weekdays_use_nd_while_sun_star_keeps_its_text() {
        use crate::i18n::{tr_for, Language};
        let uk_days: Vec<_> =
            (21..=27).map(|d| weekday_for(&format!("2026-12-{d:02}"), Language::Uk).unwrap()).collect();
        assert_eq!(uk_days, ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Нд"]);
        assert_eq!(weekday_for("2026-12-27", Language::En), Some("Sun"));
        assert_eq!(tr_for(Language::Uk, "Sun"), "Сонце");
    }
}
