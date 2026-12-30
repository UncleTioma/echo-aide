//! RFC 5545 RRULE parsing and date expansion.

use crate::calendar::{days_in_month, weekday_monday_first};

use super::parse::parse_datetime_raw;
use super::{days_from_civil, Date, NaiveDateTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ByDay {
    pub ord: Option<i16>,
    /// 0 = Monday .. 6 = Sunday.
    pub weekday: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Until {
    Date(Date),
    Floating(NaiveDateTime),
    Utc(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RuleSpec {
    pub freq: Freq,
    pub interval: i64,
    pub count: Option<usize>,
    pub until: Option<Until>,
    pub wkst: u8,
    pub byday: Vec<ByDay>,
    pub bymonthday: Vec<i16>,
    pub bymonth: Vec<u16>,
    pub bysetpos: Vec<i16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RRule {
    Supported(RuleSpec),
    Unsupported,
}

fn parse_weekday(s: &str) -> Option<u8> {
    match s {
        "MO" => Some(0),
        "TU" => Some(1),
        "WE" => Some(2),
        "TH" => Some(3),
        "FR" => Some(4),
        "SA" => Some(5),
        "SU" => Some(6),
        _ => None,
    }
}

fn parse_byday_item(s: &str) -> Option<ByDay> {
    let s = s.trim();
    if !s.is_ascii() || s.len() < 2 {
        return None;
    }
    let (prefix, day) = s.split_at(s.len() - 2);
    let weekday = parse_weekday(day)?;
    let ord = if prefix.is_empty() {
        None
    } else {
        let n = prefix.parse::<i16>().ok()?;
        if n == 0 || !(-53..=53).contains(&n) {
            return None;
        }
        Some(n)
    };
    Some(ByDay { ord, weekday })
}

pub(super) fn parse_rrule(value: &str) -> RRule {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return RRule::Unsupported;
    }
    let mut freq = None;
    let mut interval = 1_i64;
    let mut count = None;
    let mut until = None;
    let mut wkst = 0_u8;
    let mut byday = Vec::new();
    let mut bymonthday = Vec::new();
    let mut bymonth = Vec::new();
    let mut bysetpos = Vec::new();

    for part in trimmed.split(';') {
        if part.is_empty() {
            continue;
        }
        let Some((k, v)) = part.split_once('=') else {
            return RRule::Unsupported;
        };
        let key = k.trim().to_ascii_uppercase();
        let val = v.trim().to_ascii_uppercase();
        match key.as_str() {
            "FREQ" => {
                freq = match val.as_str() {
                    "DAILY" => Some(Freq::Daily),
                    "WEEKLY" => Some(Freq::Weekly),
                    "MONTHLY" => Some(Freq::Monthly),
                    "YEARLY" => Some(Freq::Yearly),
                    _ => return RRule::Unsupported,
                };
            }
            "INTERVAL" => {
                let Ok(n) = val.parse::<i64>() else { return RRule::Unsupported };
                if !(1..=1_000_000).contains(&n) {
                    return RRule::Unsupported;
                }
                interval = n;
            }
            "COUNT" => {
                let Ok(n) = val.parse::<usize>() else { return RRule::Unsupported };
                if n == 0 {
                    return RRule::Unsupported;
                }
                count = Some(n);
            }
            "UNTIL" => {
                let Some((dt, all_day, is_utc)) = parse_datetime_raw(&val) else {
                    return RRule::Unsupported;
                };
                until = Some(if all_day {
                    Until::Date(dt.date)
                } else if is_utc {
                    Until::Utc(dt.to_secs())
                } else {
                    Until::Floating(dt)
                });
            }
            "WKST" => {
                let Some(w) = parse_weekday(&val) else { return RRule::Unsupported };
                wkst = w;
            }
            "BYDAY" => {
                for item in val.split(',') {
                    let Some(bd) = parse_byday_item(item) else { return RRule::Unsupported };
                    byday.push(bd);
                }
                if byday.is_empty() {
                    return RRule::Unsupported;
                }
            }
            "BYMONTHDAY" => {
                for item in val.split(',') {
                    let Ok(n) = item.trim().parse::<i16>() else { return RRule::Unsupported };
                    if n == 0 || !(-31..=31).contains(&n) {
                        return RRule::Unsupported;
                    }
                    bymonthday.push(n);
                }
                if bymonthday.is_empty() {
                    return RRule::Unsupported;
                }
            }
            "BYMONTH" => {
                for item in val.split(',') {
                    let Ok(m) = item.trim().parse::<u16>() else { return RRule::Unsupported };
                    if !(1..=12).contains(&m) {
                        return RRule::Unsupported;
                    }
                    bymonth.push(m);
                }
                if bymonth.is_empty() {
                    return RRule::Unsupported;
                }
            }
            "BYSETPOS" => {
                for item in val.split(',') {
                    let Ok(p) = item.trim().parse::<i16>() else { return RRule::Unsupported };
                    if p == 0 || !(-366..=366).contains(&p) {
                        return RRule::Unsupported;
                    }
                    bysetpos.push(p);
                }
                if bysetpos.is_empty() {
                    return RRule::Unsupported;
                }
            }
            _ => return RRule::Unsupported,
        }
    }

    let Some(freq) = freq else {
        return RRule::Unsupported;
    };
    if matches!(freq, Freq::Daily | Freq::Weekly) && byday.iter().any(|b| b.ord.is_some()) {
        return RRule::Unsupported;
    }
    bymonth.sort_unstable();
    bymonth.dedup();
    bymonthday.sort_unstable();
    bymonthday.dedup();
    bysetpos.sort_unstable();
    bysetpos.dedup();

    RRule::Supported(RuleSpec { freq, interval, count, until, wkst, byday, bymonthday, bymonth, bysetpos })
}

pub(super) fn expand_rrule_dates(
    rule: &RuleSpec,
    dtstart: Date,
    search_from: Date,
    search_to: Date,
    max_steps: usize,
    mut until_ok: impl FnMut(Date) -> bool,
) -> Vec<Date> {
    if dtstart > search_to || !until_ok(dtstart) {
        return Vec::new();
    }
    let dt_days = days_from_civil(dtstart.year, dtstart.month, dtstart.day);
    let dt_wd = weekday_monday_first(dtstart.year, dtstart.month, dtstart.day) as i64;
    let offset_in_week = (dt_wd + 7 - i64::from(rule.wkst)).rem_euclid(7);
    let week0_days = dt_days - offset_in_week;

    // Without COUNT we can jump straight to the period just before `search_from`.
    let k_start = if rule.count.is_some() || search_from <= dtstart {
        0
    } else {
        let from_days = days_from_civil(search_from.year, search_from.month, search_from.day);
        match rule.freq {
            Freq::Daily => ((from_days - dt_days) / rule.interval).saturating_sub(1).max(0),
            Freq::Weekly => ((from_days - week0_days) / (7 * rule.interval)).saturating_sub(1).max(0),
            Freq::Monthly => {
                let m0 = i64::from(dtstart.year) * 12 + i64::from(dtstart.month) - 1;
                let m1 = i64::from(search_from.year) * 12 + i64::from(search_from.month) - 1;
                ((m1 - m0) / rule.interval).saturating_sub(1).max(0)
            }
            Freq::Yearly => {
                ((i64::from(search_from.year) - i64::from(dtstart.year)) / rule.interval).saturating_sub(1).max(0)
            }
        }
    };

    let mut out = Vec::new();
    let mut emitted = 0_usize;
    if k_start == 0 {
        emitted = 1;
        if dtstart >= search_from && dtstart <= search_to {
            out.push(dtstart);
        }
        if rule.count == Some(1) {
            return out;
        }
    }

    let search_to_days = days_from_civil(search_to.year, search_to.month, search_to.day);
    for step in 0..max_steps {
        let k = k_start.saturating_add(step as i64);
        let Some((min_days, raw_cands)) = period_candidates(rule, dtstart, dt_days, week0_days, offset_in_week, k)
        else {
            break;
        };
        if min_days > search_to_days {
            break;
        }
        let cands = apply_bysetpos(raw_cands, &rule.bysetpos);
        for cand in cands {
            if k == 0 && cand <= dtstart {
                continue;
            }
            if !until_ok(cand) {
                return out;
            }
            emitted += 1;
            if rule.count.is_some_and(|c| emitted > c) {
                return out;
            }
            if cand > search_to {
                return out;
            }
            if cand >= search_from {
                out.push(cand);
            }
        }
    }
    out
}

fn period_candidates(
    rule: &RuleSpec,
    dtstart: Date,
    dt_days: i64,
    week0_days: i64,
    offset_in_week: i64,
    k: i64,
) -> Option<(i64, Vec<Date>)> {
    match rule.freq {
        Freq::Daily => {
            let day_num = dt_days.checked_add(k.checked_mul(rule.interval)?)?;
            let date = civil_from_days_checked(day_num)?;
            let ok = (rule.bymonth.is_empty() || rule.bymonth.contains(&date.month))
                && (rule.bymonthday.is_empty()
                    || matches_monthday(date.day, days_in_month(date.year, date.month), &rule.bymonthday))
                && (rule.byday.is_empty() || {
                    let wd = weekday_monday_first(date.year, date.month, date.day) as u8;
                    rule.byday.iter().any(|b| b.weekday == wd)
                });
            Some((day_num, if ok { vec![date] } else { Vec::new() }))
        }
        Freq::Weekly => {
            let w_start = week0_days.checked_add(k.checked_mul(7 * rule.interval)?)?;
            if w_start > days_from_civil(9999, 12, 31) {
                return None;
            }
            let mut cands = Vec::new();
            for i in 0..7_i64 {
                let Some(date) = civil_from_days_checked(w_start + i) else {
                    continue;
                };
                let day_ok = if rule.byday.is_empty() {
                    i == offset_in_week
                } else {
                    let wd = weekday_monday_first(date.year, date.month, date.day) as u8;
                    rule.byday.iter().any(|b| b.weekday == wd)
                };
                if day_ok
                    && (rule.bymonth.is_empty() || rule.bymonth.contains(&date.month))
                    && (rule.bymonthday.is_empty()
                        || matches_monthday(date.day, days_in_month(date.year, date.month), &rule.bymonthday))
                {
                    cands.push(date);
                }
            }
            Some((w_start, cands))
        }
        Freq::Monthly => {
            let base = i64::from(dtstart.year) * 12 + i64::from(dtstart.month) - 1;
            let total = base.checked_add(k.checked_mul(rule.interval)?)?;
            let year = total.div_euclid(12);
            let month = (total.rem_euclid(12) + 1) as u16;
            if !(0..=9999).contains(&year) {
                return None;
            }
            let y = year as u16;
            let min_days = days_from_civil(y, month, 1);
            if !rule.bymonth.is_empty() && !rule.bymonth.contains(&month) {
                return Some((min_days, Vec::new()));
            }
            let cands = month_candidates(y, month, dtstart.day, &rule.bymonthday, &rule.byday);
            Some((min_days, cands))
        }
        Freq::Yearly => {
            let year = i64::from(dtstart.year).checked_add(k.checked_mul(rule.interval)?)?;
            if !(0..=9999).contains(&year) {
                return None;
            }
            let y = year as u16;
            let min_days = days_from_civil(y, 1, 1);
            let cands = if !rule.bymonth.is_empty() {
                let mut out = Vec::new();
                for &m in &rule.bymonth {
                    out.extend(month_candidates(y, m, dtstart.day, &rule.bymonthday, &rule.byday));
                }
                out
            } else if !rule.bymonthday.is_empty() && rule.byday.iter().all(|b| b.ord.is_none()) {
                let mut out = Vec::new();
                for m in 1..=12 {
                    out.extend(month_candidates(y, m, dtstart.day, &rule.bymonthday, &rule.byday));
                }
                out
            } else if !rule.byday.is_empty() {
                let mut out = year_byday_candidates(y, &rule.byday);
                if !rule.bymonthday.is_empty() {
                    out.retain(|date| {
                        matches_monthday(date.day, days_in_month(date.year, date.month), &rule.bymonthday)
                    });
                }
                out
            } else {
                month_candidates(y, dtstart.month, dtstart.day, &rule.bymonthday, &rule.byday)
            };
            Some((min_days, cands))
        }
    }
}

fn month_candidates(year: u16, month: u16, default_day: u16, bymonthday: &[i16], byday: &[ByDay]) -> Vec<Date> {
    let dim = days_in_month(year, month);
    if dim == 0 {
        return Vec::new();
    }
    if bymonthday.is_empty() && byday.is_empty() {
        return if (1..=dim).contains(&default_day) { vec![Date::new(year, month, default_day)] } else { Vec::new() };
    }
    let mut out = Vec::new();
    for d in 1..=dim {
        let md_ok = bymonthday.is_empty() || matches_monthday(d, dim, bymonthday);
        let bd_ok = byday.is_empty() || matches_month_byday(year, month, d, dim, byday);
        if md_ok && bd_ok {
            out.push(Date::new(year, month, d));
        }
    }
    out
}

fn year_byday_candidates(year: u16, byday: &[ByDay]) -> Vec<Date> {
    let jan1_days = days_from_civil(year, 1, 1);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days_in_yr: u16 = if leap { 366 } else { 365 };
    let mut out = Vec::new();
    for doy in 1..=days_in_yr {
        let Some(date) = civil_from_days_checked(jan1_days + i64::from(doy - 1)) else {
            continue;
        };
        let wd = weekday_monday_first(year, date.month, date.day) as u8;
        let matches = byday.iter().any(|bd| {
            bd.weekday == wd
                && match bd.ord {
                    None => true,
                    Some(n) if n > 0 => ((doy - 1) / 7 + 1) as i16 == n,
                    Some(n) => ((days_in_yr - doy) / 7 + 1) as i16 == -n,
                }
        });
        if matches {
            out.push(date);
        }
    }
    out
}

fn matches_monthday(d: u16, dim: u16, bymonthday: &[i16]) -> bool {
    let d_i = d as i16;
    let dim_i = dim as i16;
    bymonthday.iter().any(|&md| if md > 0 { md == d_i } else { dim_i + 1 + md == d_i })
}

fn matches_month_byday(year: u16, month: u16, d: u16, dim: u16, byday: &[ByDay]) -> bool {
    let wd = weekday_monday_first(year, month, d) as u8;
    byday.iter().any(|bd| {
        bd.weekday == wd
            && match bd.ord {
                None => true,
                Some(n) if n > 0 => ((d - 1) / 7 + 1) as i16 == n,
                Some(n) => ((dim - d) / 7 + 1) as i16 == -n,
            }
    })
}

fn apply_bysetpos(candidates: Vec<Date>, bysetpos: &[i16]) -> Vec<Date> {
    if bysetpos.is_empty() || candidates.is_empty() {
        return candidates;
    }
    let len = candidates.len() as i32;
    let mut keep = Vec::new();
    for &pos in bysetpos {
        let idx = if pos > 0 { i32::from(pos) - 1 } else { len + i32::from(pos) };
        if (0..len).contains(&idx) {
            keep.push(idx as usize);
        }
    }
    keep.sort_unstable();
    keep.dedup();
    keep.into_iter().map(|i| candidates[i]).collect()
}

fn civil_from_days_checked(z: i64) -> Option<Date> {
    if !(-1_000_000..=5_000_000).contains(&z) {
        return None;
    }
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u16;
    let y = yoe + era * 400 + i64::from(m <= 2);
    if !(0..=9999).contains(&y) {
        return None;
    }
    Some(Date::new(y as u16, m, d))
}
