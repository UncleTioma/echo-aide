//! RFC 5545 text unfolding, content-line parsing, and component tree builder.

use crate::calendar::days_in_month;

use super::recur::{parse_rrule, RRule};
use super::zone::{TzObservance, VTimezone};
use super::{Calendar, Date, DateTimeSpec, DurationParts, EventEnd, NaiveDateTime, NotACalendar, RawEvent, ZoneRef};

pub(super) fn parse_calendar(text: &str) -> Result<Calendar, NotACalendar> {
    let lines = unfold_lines(text);
    let mut cal = Calendar::default();
    let mut saw_vcalendar = false;
    let mut stack: Vec<Component> = Vec::new();

    for line in &lines {
        let Some(ContentLine { name, params, value }) = split_content_line(line) else {
            continue;
        };

        if name == "BEGIN" {
            let kind = value.trim().to_ascii_uppercase();
            if !saw_vcalendar {
                if kind == "VCALENDAR" {
                    saw_vcalendar = true;
                    stack.push(Component::Calendar);
                }
                continue;
            }
            let comp = match (stack.last(), kind.as_str()) {
                (Some(Component::Calendar), "VTIMEZONE") => Component::Timezone(TzBuilder::default()),
                (Some(Component::Calendar), "VEVENT") => Component::Event(EventBuilder::default()),
                (Some(Component::Timezone(_)), "STANDARD") => Component::TzSub("STANDARD", TzSubBuilder::default()),
                (Some(Component::Timezone(_)), "DAYLIGHT") => Component::TzSub("DAYLIGHT", TzSubBuilder::default()),
                _ => Component::Ignored(kind),
            };
            stack.push(comp);
            continue;
        }

        if !saw_vcalendar {
            continue;
        }

        if name == "END" {
            let kind = value.trim().to_ascii_uppercase();
            if let Some(pos) = stack.iter().rposition(|c| c.name() == kind) {
                while stack.len() > pos {
                    if let Some(popped) = stack.pop() {
                        finish_component(popped, &mut stack, &mut cal);
                    }
                }
            }
            continue;
        }

        match stack.last_mut() {
            Some(Component::Calendar) => {
                if name == "X-WR-CALNAME" && cal.name.is_empty() {
                    cal.name = unescape_text(value);
                }
            }
            Some(Component::Timezone(tz)) => {
                if name == "TZID" && tz.tzid.is_empty() {
                    tz.tzid = value.trim().to_string();
                }
            }
            Some(Component::TzSub(_, sub)) => sub.apply(&name, &params, value),
            Some(Component::Event(ev)) => ev.apply(&name, &params, value),
            Some(Component::Ignored(_)) | None => {}
        }
    }

    if !saw_vcalendar {
        return Err(NotACalendar);
    }
    Ok(cal)
}

enum Component {
    Calendar,
    Timezone(TzBuilder),
    TzSub(&'static str, TzSubBuilder),
    Event(EventBuilder),
    Ignored(String),
}

impl Component {
    fn name(&self) -> &str {
        match self {
            Component::Calendar => "VCALENDAR",
            Component::Timezone(_) => "VTIMEZONE",
            Component::TzSub(name, _) => name,
            Component::Event(_) => "VEVENT",
            Component::Ignored(s) => s.as_str(),
        }
    }
}

fn finish_component(comp: Component, stack: &mut [Component], cal: &mut Calendar) {
    match comp {
        Component::TzSub(_, sub) => {
            if let Some(Component::Timezone(tz)) = stack.last_mut() {
                if let Some(obs) = sub.build() {
                    tz.observances.push(obs);
                }
            }
        }
        Component::Timezone(tz) => {
            if !tz.tzid.is_empty() && !tz.observances.is_empty() {
                cal.zones.push(VTimezone { tzid: tz.tzid, observances: tz.observances });
            }
        }
        Component::Event(ev) => ev.finish(cal),
        Component::Calendar | Component::Ignored(_) => {}
    }
}

#[derive(Default)]
struct TzBuilder {
    tzid: String,
    observances: Vec<TzObservance>,
}

#[derive(Default)]
struct TzSubBuilder {
    dtstart: Option<NaiveDateTime>,
    offset_from: Option<i64>,
    offset_to: Option<i64>,
    rrule: Option<RRule>,
    rdates: Vec<(NaiveDateTime, bool)>,
}

impl TzSubBuilder {
    fn apply(&mut self, name: &str, _params: &[(String, String)], value: &str) {
        match name {
            "DTSTART" => {
                if let Some((dt, _, _)) = parse_datetime_raw(value) {
                    self.dtstart = Some(dt);
                }
            }
            "TZOFFSETFROM" => self.offset_from = parse_tz_offset(value),
            "TZOFFSETTO" => self.offset_to = parse_tz_offset(value),
            "RRULE" => self.rrule = Some(parse_rrule(value)),
            "RDATE" => {
                for item in value.split(',') {
                    if let Some((dt, _, is_utc)) = parse_datetime_raw(item) {
                        self.rdates.push((dt, is_utc));
                    }
                }
            }
            _ => {}
        }
    }

    fn build(self) -> Option<TzObservance> {
        Some(TzObservance {
            dtstart: self.dtstart?,
            offset_from: self.offset_from?,
            offset_to: self.offset_to?,
            rrule: self.rrule,
            rdates: self.rdates,
        })
    }
}

#[derive(Default)]
struct EventBuilder {
    uid: String,
    title: String,
    location: String,
    start: Option<DateTimeSpec>,
    dtend: Option<DateTimeSpec>,
    duration: Option<DurationParts>,
    rrule: Option<RRule>,
    rdates: Vec<DateTimeSpec>,
    exdates: Vec<DateTimeSpec>,
    recurrence_id: Option<DateTimeSpec>,
    cancelled: bool,
    broken: bool,
}

impl EventBuilder {
    fn apply(&mut self, name: &str, params: &[(String, String)], value: &str) {
        match name {
            "UID" => self.uid = value.trim().to_string(),
            "SUMMARY" => self.title = unescape_text(value),
            "LOCATION" => self.location = unescape_text(value),
            "STATUS" => {
                if value.trim().eq_ignore_ascii_case("CANCELLED") {
                    self.cancelled = true;
                }
            }
            "DTSTART" => match parse_datetime_prop(params, value) {
                Some(dt) => self.start = Some(dt),
                None => self.broken = true,
            },
            "DTEND" => match parse_datetime_prop(params, value) {
                Some(dt) => self.dtend = Some(dt),
                None => self.broken = true,
            },
            "DURATION" => match parse_duration(value) {
                Some(d) => self.duration = Some(d),
                None => self.broken = true,
            },
            "RRULE" => {
                if self.rrule.is_none() {
                    self.rrule = Some(parse_rrule(value));
                }
            }
            "RDATE" => {
                for item in value.split(',') {
                    if let Some(dt) = parse_datetime_prop(params, item) {
                        self.rdates.push(dt);
                    }
                }
            }
            "EXDATE" => {
                for item in value.split(',') {
                    if let Some(dt) = parse_datetime_prop(params, item) {
                        self.exdates.push(dt);
                    }
                }
            }
            "RECURRENCE-ID" => {
                if let Some(dt) = parse_datetime_prop(params, value) {
                    self.recurrence_id = Some(dt);
                }
            }
            _ => {}
        }
    }

    fn finish(self, cal: &mut Calendar) {
        let is_override = self.recurrence_id.is_some();
        if let Some(rec_id) = self.recurrence_id {
            if !self.uid.is_empty() {
                cal.overrides.entry(self.uid.clone()).or_default().push(rec_id);
            }
        }
        if self.cancelled || self.broken {
            return;
        }
        let Some(start) = self.start else {
            return;
        };
        let end = match (self.dtend, self.duration) {
            (Some(e), _) => EventEnd::DtEnd(e),
            (None, Some(d)) => EventEnd::Duration(d),
            (None, None) => EventEnd::None,
        };
        cal.events.push(RawEvent {
            uid: self.uid,
            title: self.title,
            location: self.location,
            start,
            end,
            rrule: self.rrule,
            rdates: self.rdates,
            exdates: self.exdates,
            is_override,
        });
    }
}

/// Unfold RFC 5545 folded lines on raw bytes before splitting properties.
fn unfold_lines(text: &str) -> Vec<String> {
    let bytes = text.strip_prefix('\u{feff}').unwrap_or(text).as_bytes();
    let mut lines = Vec::new();
    let mut cur = Vec::new();
    let mut i = 0;

    let flush = |buf: &mut Vec<u8>, out: &mut Vec<String>| {
        if !buf.is_empty() {
            let s = match std::str::from_utf8(buf) {
                Ok(valid) => valid.to_owned(),
                Err(_) => String::from_utf8_lossy(buf).into_owned(),
            };
            out.push(s);
            buf.clear();
        }
    };

    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            if matches!(bytes.get(i + 2), Some(b' ' | b'\t')) {
                i += 3;
                continue;
            }
            flush(&mut cur, &mut lines);
            i += 2;
            continue;
        }
        if bytes[i] == b'\n' {
            if matches!(bytes.get(i + 1), Some(b' ' | b'\t')) {
                i += 2;
                continue;
            }
            flush(&mut cur, &mut lines);
            i += 1;
            continue;
        }
        cur.push(bytes[i]);
        i += 1;
    }
    flush(&mut cur, &mut lines);
    lines
}

struct ContentLine<'a> {
    name: String,
    params: Vec<(String, String)>,
    value: &'a str,
}

fn split_content_line(line: &str) -> Option<ContentLine<'_>> {
    let mut in_quotes = false;
    let mut colon_idx = None;
    for (i, ch) in line.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == ':' && !in_quotes {
            colon_idx = Some(i);
            break;
        }
    }
    let colon = colon_idx?;
    let head = &line[..colon];
    let value = &line[colon + 1..];

    let mut parts = Vec::new();
    let mut start = 0;
    in_quotes = false;
    for (i, ch) in head.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch == ';' && !in_quotes {
            parts.push(&head[start..i]);
            start = i + 1;
        }
    }
    parts.push(&head[start..]);

    let name = parts.first()?.trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let mut params = Vec::new();
    for raw_param in parts.into_iter().skip(1) {
        if let Some((k, v)) = raw_param.split_once('=') {
            let pkey = k.trim().to_ascii_uppercase();
            let mut pval = v.trim();
            if pval.len() >= 2 && pval.starts_with('"') && pval.ends_with('"') {
                pval = &pval[1..pval.len() - 1];
            }
            params.push((pkey, pval.to_string()));
        }
    }
    Some(ContentLine { name, params, value })
}

fn unescape_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => out.push(' '),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            },
            '\n' => out.push(' '),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

fn parse_datetime_prop(params: &[(String, String)], value: &str) -> Option<DateTimeSpec> {
    let mut value_kind = None;
    let mut tzid = None;
    for (k, v) in params {
        if k == "VALUE" {
            value_kind = Some(v.as_str());
        } else if k == "TZID" && !v.is_empty() {
            tzid = Some(v.clone());
        }
    }
    let trimmed = value.trim();
    let force_date = value_kind.is_some_and(|v| v.eq_ignore_ascii_case("DATE"));
    let slice = if force_date && trimmed.is_ascii() && trimmed.len() >= 8 { &trimmed[..8] } else { trimmed };
    let (dt, mut all_day, is_utc) = parse_datetime_raw(slice)?;
    if force_date {
        all_day = true;
    }
    let zone = if all_day {
        ZoneRef::Floating
    } else if is_utc {
        ZoneRef::Utc
    } else if let Some(id) = tzid {
        ZoneRef::Named(id)
    } else {
        ZoneRef::Floating
    };
    Some(DateTimeSpec { dt, all_day, zone })
}

pub(super) fn parse_datetime_raw(s: &str) -> Option<(NaiveDateTime, bool, bool)> {
    let s = s.trim();
    if !s.is_ascii() {
        return None;
    }
    if s.len() == 8 {
        let date = parse_date_digits(s)?;
        return Some((NaiveDateTime { date, hour: 0, minute: 0, second: 0 }, true, false));
    }
    if s.len() != 15 && s.len() != 16 {
        return None;
    }
    let bytes = s.as_bytes();
    if !matches!(bytes[8], b'T' | b't') {
        return None;
    }
    let is_utc = if s.len() == 16 {
        if !matches!(bytes[15], b'Z' | b'z') {
            return None;
        }
        true
    } else {
        false
    };
    let date = parse_date_digits(&s[..8])?;
    let hour = s[9..11].parse::<u8>().ok()?;
    let minute = s[11..13].parse::<u8>().ok()?;
    let second = s[13..15].parse::<u8>().ok()?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some((NaiveDateTime { date, hour, minute, second: second.min(59) }, false, is_utc))
}

fn parse_date_digits(s: &str) -> Option<Date> {
    if s.len() != 8 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year = s[0..4].parse::<u16>().ok()?;
    let month = s[4..6].parse::<u16>().ok()?;
    let day = s[6..8].parse::<u16>().ok()?;
    let dim = days_in_month(year, month);
    if dim == 0 || day == 0 || day > dim {
        return None;
    }
    Some(Date::new(year, month, day))
}

fn parse_duration(value: &str) -> Option<DurationParts> {
    let s = value.trim();
    if !s.is_ascii() || s.starts_with('-') {
        return None;
    }
    let s = s.strip_prefix('+').unwrap_or(s);
    let rest = s.strip_prefix('P').or_else(|| s.strip_prefix('p'))?;
    if rest.is_empty() {
        return None;
    }

    let mut days = 0_i64;
    let mut time_secs = 0_i64;
    let mut in_time = false;
    let mut any_unit = false;
    let mut digits_start = None;

    for (i, b) in rest.bytes().enumerate() {
        if b.is_ascii_digit() {
            if digits_start.is_none() {
                digits_start = Some(i);
            }
            continue;
        }
        if matches!(b, b'T' | b't') {
            if in_time || digits_start.is_some() {
                return None;
            }
            in_time = true;
            continue;
        }
        let start = digits_start.take()?;
        let n = rest[start..i].parse::<i64>().ok()?;
        any_unit = true;
        match (in_time, b.to_ascii_uppercase()) {
            (false, b'W') => days = days.checked_add(n.checked_mul(7)?)?,
            (false, b'D') => days = days.checked_add(n)?,
            (true, b'H') => time_secs = time_secs.checked_add(n.checked_mul(3600)?)?,
            (true, b'M') => time_secs = time_secs.checked_add(n.checked_mul(60)?)?,
            (true, b'S') => time_secs = time_secs.checked_add(n)?,
            _ => return None,
        }
    }

    if digits_start.is_some() || !any_unit {
        return None;
    }
    Some(DurationParts { days, time_secs })
}

fn parse_tz_offset(value: &str) -> Option<i64> {
    let s = value.trim();
    if !s.is_ascii() {
        return None;
    }
    let (sign, digits) = if let Some(r) = s.strip_prefix('+') {
        (1_i64, r)
    } else {
        let r = s.strip_prefix('-')?;
        (-1_i64, r)
    };
    if (digits.len() != 4 && digits.len() != 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hh = digits[0..2].parse::<i64>().ok()?;
    let mm = digits[2..4].parse::<i64>().ok()?;
    let ss = if digits.len() == 6 { digits[4..6].parse::<i64>().ok()? } else { 0 };
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    Some(sign * (hh * 3600 + mm * 60 + ss))
}
