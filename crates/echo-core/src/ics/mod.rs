//! iCalendar (RFC 5545) parser and recurrence expansion.

pub mod compose;
mod parse;
mod recur;
mod zone;

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: u16,
    pub month: u16,
    pub day: u16,
}

impl Date {
    pub fn new(year: u16, month: u16, day: u16) -> Self {
        Self { year, month, day }
    }

    pub fn plus_days(self, days: i64) -> Self {
        let total = days_from_civil(self.year, self.month, self.day).saturating_add(days);
        let (year, month, day) = civil_from_days_clamped(total);
        Self { year, month, day }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalTime {
    pub date: Date,
    /// Minute of the day, 0..1440.
    pub minute: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub title: String,
    pub location: String,
    pub all_day: bool,
    pub start: LocalTime,
    /// Exclusive end.
    pub end: LocalTime,
}

impl Event {
    /// Touches `day`; one ending at 00:00 does not touch the next; a zero-length one touches its own.
    pub fn on(&self, day: Date) -> bool {
        let d0 = days_from_civil(day.year, day.month, day.day) * 1440;
        touches_range(self.start, self.end, d0, d0 + 1440)
    }

    /// Has ended.
    pub fn over(&self, now: LocalTime) -> bool {
        now >= self.end
    }

    pub fn running(&self, now: LocalTime) -> bool {
        self.start <= now && now < self.end
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calendar {
    name: String,
    zones: Vec<zone::VTimezone>,
    events: Vec<RawEvent>,
    overrides: HashMap<String, Vec<DateTimeSpec>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotACalendar;

pub fn parse(text: &str) -> Result<Calendar, NotACalendar> {
    parse::parse_calendar(text)
}

impl Calendar {
    /// `X-WR-CALNAME`, or `""`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Occurrences touching `[from, to)`, in the PC's time. `offset` gives seconds east of UTC at a Unix time.
    /// Sorted: by start, all-day first within a day, then title.
    pub fn between(&self, from: Date, to: Date, offset: &dyn Fn(i64) -> i64) -> Vec<Event> {
        if from >= to {
            return Vec::new();
        }
        let resolver = zone::ZoneResolver::new(&self.zones, i64::from(from.year) - 1, i64::from(to.year) + 1, offset);
        let from_days = days_from_civil(from.year, from.month, from.day);
        let to_days = days_from_civil(to.year, to.month, to.day);
        let range = QueryRange { from, to, from_days, to_days, start_min: from_days * 1440, end_min: to_days * 1440 };
        let mut out = Vec::new();

        for ev in &self.events {
            expand_event(ev, &self.overrides, &resolver, range, &mut out);
        }

        out.sort_by(|a, b| {
            (a.start.date, !a.all_day, a.start.minute, &a.title, a.end, &a.location).cmp(&(
                b.start.date,
                !b.all_day,
                b.start.minute,
                &b.title,
                b.end,
                &b.location,
            ))
        });
        out
    }
}

/// Trims, turns `webcal://` into `https://`, refuses anything not `https` with a host, or with spaces/control characters.
pub fn address(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = trimmed.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("webcal") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('\\') {
        return None;
    }
    let host_port = match authority.rsplit_once('@') {
        Some((user, hp)) if !user.is_empty() => hp,
        Some(_) => return None,
        None => authority,
    };
    let host = if let Some(after_open) = host_port.strip_prefix('[') {
        let (inside, tail) = after_open.split_once(']')?;
        if !tail.is_empty()
            && !tail.strip_prefix(':').is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        {
            return None;
        }
        inside
    } else {
        match host_port.split_once(':') {
            Some((h, port)) => {
                if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                h
            }
            None => host_port,
        }
    };
    if host.is_empty() || host == "." || host == ".." || host.starts_with('.') {
        return None;
    }
    Some(format!("https://{rest}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct NaiveDateTime {
    date: Date,
    hour: u8,
    minute: u8,
    second: u8,
}

impl NaiveDateTime {
    fn to_secs(self) -> i64 {
        days_from_civil(self.date.year, self.date.month, self.date.day) * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ZoneRef {
    Floating,
    Utc,
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DateTimeSpec {
    dt: NaiveDateTime,
    all_day: bool,
    zone: ZoneRef,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DurationParts {
    days: i64,
    time_secs: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EventEnd {
    DtEnd(DateTimeSpec),
    Duration(DurationParts),
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RawEvent {
    uid: String,
    title: String,
    location: String,
    start: DateTimeSpec,
    end: EventEnd,
    rrule: Option<recur::RRule>,
    rdates: Vec<DateTimeSpec>,
    exdates: Vec<DateTimeSpec>,
    is_override: bool,
}

const MAX_RRULE_STEPS: usize = 100_000;

fn lt_to_epoch_minutes(lt: LocalTime) -> i64 {
    days_from_civil(lt.date.year, lt.date.month, lt.date.day) * 1440 + i64::from(lt.minute)
}

fn touches_range(start: LocalTime, end: LocalTime, range_start_min: i64, range_end_min: i64) -> bool {
    touches_range_mins(lt_to_epoch_minutes(start), lt_to_epoch_minutes(end), range_start_min, range_end_min)
}

fn touches_range_mins(start_min: i64, end_min: i64, range_start_min: i64, range_end_min: i64) -> bool {
    if start_min >= end_min {
        start_min >= range_start_min && start_min < range_end_min
    } else {
        start_min < range_end_min && end_min > range_start_min
    }
}

fn days_from_civil(year: u16, month: u16, day: u16) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days_clamped(z: i64) -> (u16, u16, u16) {
    // Clamp before arithmetic so extreme `plus_days` inputs never overflow `i64`.
    let z = z.clamp(-1_000_000, 5_000_000) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u16;
    let y = yoe + era * 400 + i64::from(m <= 2);
    if y < 0 {
        (0, 1, 1)
    } else if y > 9999 {
        (9999, 12, 31)
    } else {
        (y as u16, m, d)
    }
}

fn secs_to_local_time(local_secs: i64) -> LocalTime {
    let days = local_secs.div_euclid(86_400);
    let rem = local_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days_clamped(days);
    LocalTime { date: Date::new(year, month, day), minute: (rem / 60) as u16 }
}

fn until_ok_all_day(until: &Option<recur::Until>, cand: Date) -> bool {
    match until {
        None => true,
        Some(recur::Until::Date(d)) => cand <= *d,
        Some(recur::Until::Floating(dt)) => cand <= dt.date,
        Some(recur::Until::Utc(u)) => {
            let (y, m, d) = civil_from_days_clamped(u.div_euclid(86_400));
            cand <= Date::new(y, m, d)
        }
    }
}

fn until_ok_timed(
    until: &Option<recur::Until>,
    cand: NaiveDateTime,
    zone: zone::ZoneId,
    resolver: &zone::ZoneResolver<'_>,
) -> bool {
    match until {
        None => true,
        Some(recur::Until::Date(d)) => cand.date <= *d,
        Some(recur::Until::Floating(dt)) => cand <= *dt,
        Some(recur::Until::Utc(u)) => resolver.to_utc(cand, zone) <= *u,
    }
}

#[derive(Clone, Copy)]
struct QueryRange {
    from: Date,
    to: Date,
    from_days: i64,
    to_days: i64,
    start_min: i64,
    end_min: i64,
}

fn approx_end_days(ev: &RawEvent, start_days: i64) -> i64 {
    match &ev.end {
        EventEnd::None => {
            if ev.start.all_day {
                start_days + 1
            } else {
                start_days
            }
        }
        EventEnd::DtEnd(e) => days_from_civil(e.dt.date.year, e.dt.date.month, e.dt.date.day).max(start_days),
        EventEnd::Duration(d) => {
            let extra = d.days.saturating_add(d.time_secs.saturating_add(86_399) / 86_400);
            start_days.saturating_add(extra.max(i64::from(ev.start.all_day)))
        }
    }
}

fn approx_len_days(ev: &RawEvent, start_days: i64) -> i64 {
    let end_days = approx_end_days(ev, start_days);
    let base = (end_days - start_days).max(0);
    match &ev.end {
        EventEnd::DtEnd(e) if !ev.start.all_day => base.saturating_add(if ev.start.zone == e.zone { 1 } else { 2 }),
        _ => base,
    }
}

fn until_days(until: recur::Until) -> i64 {
    match until {
        recur::Until::Date(d) => days_from_civil(d.year, d.month, d.day),
        recur::Until::Floating(dt) => days_from_civil(dt.date.year, dt.date.month, dt.date.day),
        recur::Until::Utc(u) => u.div_euclid(86_400),
    }
}

fn event_outside_range(ev: &RawEvent, range: QueryRange) -> bool {
    if !ev.rdates.is_empty() {
        return false;
    }
    let start_days = days_from_civil(ev.start.dt.date.year, ev.start.dt.date.month, ev.start.dt.date.day);
    match &ev.rrule {
        None | Some(recur::RRule::Unsupported) => {
            let end_days = approx_end_days(ev, start_days);
            end_days < range.from_days - 2 || start_days > range.to_days + 2
        }
        Some(recur::RRule::Supported(rule)) => {
            if start_days > range.to_days + 2 {
                return true;
            }
            if let Some(until) = rule.until {
                let len_days = approx_len_days(ev, start_days);
                if until_days(until).saturating_add(len_days) < range.from_days - 2 {
                    return true;
                }
            }
            false
        }
    }
}

fn expand_event(
    ev: &RawEvent,
    overrides: &HashMap<String, Vec<DateTimeSpec>>,
    resolver: &zone::ZoneResolver<'_>,
    range: QueryRange,
    out: &mut Vec<Event>,
) {
    if event_outside_range(ev, range) {
        return;
    }
    let start_zone = resolver.resolve(&ev.start.zone);
    let mut ex_dates = Vec::new();
    let mut ex_mins = Vec::new();
    for ex in &ev.exdates {
        if ev.start.all_day || ex.all_day {
            ex_dates.push(ex.dt.date);
        } else {
            ex_mins.push(resolver.to_utc(ex.dt, resolver.resolve(&ex.zone)).div_euclid(60));
        }
    }

    let mut ov_dates = Vec::new();
    let mut ov_mins = Vec::new();
    if !ev.is_override && !ev.uid.is_empty() {
        if let Some(list) = overrides.get(&ev.uid) {
            for ov in list {
                if ev.start.all_day || ov.all_day {
                    ov_dates.push(ov.dt.date);
                } else {
                    ov_mins.push(resolver.to_utc(ov.dt, resolver.resolve(&ov.zone)).div_euclid(60));
                }
            }
        }
    }

    if ev.start.all_day {
        let span_days = match &ev.end {
            EventEnd::None => 1,
            EventEnd::DtEnd(e) => (days_from_civil(e.dt.date.year, e.dt.date.month, e.dt.date.day)
                - days_from_civil(ev.start.dt.date.year, ev.start.dt.date.month, ev.start.dt.date.day))
            .max(0),
            EventEnd::Duration(d) => {
                if d.days == 0 && d.time_secs > 0 {
                    1
                } else {
                    d.days.saturating_add(d.time_secs / 86_400).max(0)
                }
            }
        };
        let search_from = range.from.plus_days(-(span_days.min(400_000) + 2));
        let search_to = range.to.plus_days(2);
        let mut candidates = match &ev.rrule {
            Some(recur::RRule::Supported(rule)) => {
                recur::expand_rrule_dates(rule, ev.start.dt.date, search_from, search_to, MAX_RRULE_STEPS, |d| {
                    until_ok_all_day(&rule.until, d)
                })
            }
            Some(recur::RRule::Unsupported) | None => vec![ev.start.dt.date],
        };
        for r in &ev.rdates {
            candidates.push(r.dt.date);
        }
        let mut seen = BTreeSet::new();
        for d in candidates {
            if !seen.insert(d) || ex_dates.contains(&d) || ov_dates.contains(&d) {
                continue;
            }
            let s_min = days_from_civil(d.year, d.month, d.day) * 1440;
            let e_min = s_min.saturating_add(span_days.saturating_mul(1440));
            if touches_range_mins(s_min, e_min, range.start_min, range.end_min) {
                out.push(Event {
                    title: ev.title.clone(),
                    location: ev.location.clone(),
                    all_day: true,
                    start: LocalTime { date: d, minute: 0 },
                    end: LocalTime { date: d.plus_days(span_days), minute: 0 },
                });
            }
        }
        return;
    }

    let base_dur_secs = match &ev.end {
        EventEnd::None => 0,
        EventEnd::Duration(d) => d.days.saturating_mul(86_400).saturating_add(d.time_secs).max(0),
        EventEnd::DtEnd(e) => {
            let s_utc = resolver.to_utc(ev.start.dt, start_zone);
            let e_utc = resolver.to_utc(e.dt, resolver.resolve(&e.zone));
            (e_utc - s_utc).max(0)
        }
    };
    let span_days = (base_dur_secs / 86_400).min(400_000) + 1;
    let search_from = range.from.plus_days(-(span_days + 3));
    let search_to = range.to.plus_days(3);

    let mut candidates: Vec<(NaiveDateTime, zone::ZoneId)> = match &ev.rrule {
        Some(recur::RRule::Supported(rule)) => {
            recur::expand_rrule_dates(rule, ev.start.dt.date, search_from, search_to, MAX_RRULE_STEPS, |d| {
                until_ok_timed(&rule.until, NaiveDateTime { date: d, ..ev.start.dt }, start_zone, resolver)
            })
            .into_iter()
            .map(|d| (NaiveDateTime { date: d, ..ev.start.dt }, start_zone))
            .collect()
        }
        Some(recur::RRule::Unsupported) | None => vec![(ev.start.dt, start_zone)],
    };
    for r in &ev.rdates {
        if r.all_day {
            candidates.push((NaiveDateTime { date: r.dt.date, ..ev.start.dt }, start_zone));
        } else {
            candidates.push((r.dt, resolver.resolve(&r.zone)));
        }
    }

    let mut seen = BTreeSet::new();
    for (occ_dt, occ_zone) in candidates {
        let start_utc = resolver.to_utc(occ_dt, occ_zone);
        let occ_min = start_utc.div_euclid(60);
        if !seen.insert(occ_min)
            || ex_dates.contains(&occ_dt.date)
            || ex_mins.contains(&occ_min)
            || ov_dates.contains(&occ_dt.date)
            || ov_mins.contains(&occ_min)
        {
            continue;
        }
        let end_utc = match &ev.end {
            EventEnd::None => start_utc,
            EventEnd::DtEnd(_) => start_utc.saturating_add(base_dur_secs),
            EventEnd::Duration(d) => {
                if d.days == 0 {
                    start_utc.saturating_add(d.time_secs)
                } else {
                    let end_local = NaiveDateTime { date: occ_dt.date.plus_days(d.days), ..occ_dt };
                    resolver.to_utc(end_local, occ_zone).saturating_add(d.time_secs)
                }
            }
        }
        .max(start_utc);

        let start = resolver.utc_to_local(start_utc);
        let end = resolver.utc_to_local(end_utc).max(start);
        if touches_range(start, end, range.start_min, range.end_min) {
            out.push(Event { title: ev.title.clone(), location: ev.location.clone(), all_day: false, start, end });
        }
    }
}
