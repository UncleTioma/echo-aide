//! The suggestion list under the chat's command bar, and the time under a message.

use crate::spotlight::{Intent, Row};

/// Rows of "Best match" shown for a plain query, and for a slash command.
const BEST: usize = 4;
const COMMANDS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Suggestions {
    /// Best matches first, then "Ask Echo" and "Search the web".
    pub rows: Vec<Row>,
    /// How many of `rows` are matches.
    pub best: usize,
}

fn web_url(query: &str) -> String {
    let mut url = String::from("https://www.google.com/search?q=");
    for b in query.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => url.push(b as char),
            _ => url.push_str(&format!("%{b:02X}")),
        }
    }
    url
}

/// Splits resolver rows the way the old bar showed them.
pub fn sections(query: &str, rows: Vec<Row>) -> Suggestions {
    let query = query.trim();
    if query.is_empty() {
        return Suggestions::default();
    }
    if query.starts_with('/') {
        let rows: Vec<Row> = rows.into_iter().take(COMMANDS).collect();
        return Suggestions { best: rows.len(), rows };
    }
    let (mut ask, mut web, mut best, mut files) = (None, None, Vec::new(), Vec::new());
    for row in rows {
        match row.group {
            "Ask Echo" => ask = ask.or(Some(row)),
            "Web" if row.detail == format!("«{query}»") && !row.title.contains("YouTube") => web = web.or(Some(row)),
            "Files" => files.push(row),
            _ => best.push(row),
        }
    }
    // A file name must not take Enter away from a question.
    best.truncate(BEST);
    let count = best.len();
    let mut out = best;
    out.push(ask.unwrap_or_else(|| Row {
        title: String::new(),
        detail: String::new(),
        group: "Ask Echo",
        intent: Intent::Ask(query.into()),
        path: None,
        icon: None,
    }));
    out.push(web.unwrap_or_else(|| Row {
        title: String::new(),
        detail: String::new(),
        group: "Web",
        intent: Intent::Target(web_url(query)),
        path: None,
        icon: None,
    }));
    out.extend(files.into_iter().take(3));
    Suggestions { rows: out, best: count }
}

/// "09:12 p.m." in English, "21:12" in Ukrainian; empty when the stamp cannot be read.
pub fn clock_label(stamp: &str, zone_secs: i64, uk: bool) -> String {
    let Some(at) = super::timestamp_key(stamp) else { return String::new() };
    let secs = (at / 1_000_000_000) as i64 + zone_secs;
    let minutes = secs.rem_euclid(86_400) / 60;
    let (h, m) = (minutes / 60, minutes % 60);
    if uk {
        return format!("{h:02}:{m:02}");
    }
    let half = if h < 12 { "a.m." } else { "p.m." };
    format!("{:02}:{m:02} {half}", (h + 11) % 12 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(title: &str, group: &'static str) -> Row {
        Row {
            title: title.into(),
            detail: String::new(),
            group,
            intent: Intent::Copy(title.into()),
            path: None,
            icon: None,
        }
    }

    #[test]
    fn matches_come_first_and_ask_and_web_are_always_there() {
        let s = sections("1+2", vec![row("= 3", "Commands"), row("a.txt", "Files")]);
        assert_eq!(s.best, 1);
        assert_eq!(s.rows[0].title, "= 3");
        assert_eq!(s.rows[1].group, "Ask Echo");
        assert_eq!(s.rows[2].intent, Intent::Target("https://www.google.com/search?q=1%2B2".into()));
        assert_eq!(s.rows[3].group, "Files");
    }

    #[test]
    fn a_sentence_asks_by_default_and_commands_stand_alone() {
        let s = sections("hello there", vec![row("x", "Files")]);
        assert_eq!((s.best, s.rows[0].group), (0, "Ask Echo"));
        assert_eq!(sections("/ti", vec![row("/timer", "Commands")]).rows.len(), 1);
        assert_eq!(sections("  ", vec![row("x", "Apps")]), Suggestions::default());
    }

    #[test]
    fn message_times() {
        assert_eq!(clock_label("2026-12-26T21:12:00Z", 0, false), "09:12 p.m.");
        assert_eq!(clock_label("2026-12-26T00:05:00Z", 0, false), "12:05 a.m.");
        assert_eq!(clock_label("2026-12-26T21:12:00Z", 3600, true), "22:12");
        assert_eq!(clock_label("", 0, true), "");
    }
}
