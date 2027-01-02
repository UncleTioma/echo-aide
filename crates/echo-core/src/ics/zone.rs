//! Time zone resolution for VTIMEZONE components and PC local time.

use super::recur::{self, RRule, Until};
use super::{civil_from_days_clamped, secs_to_local_time, Date, LocalTime, NaiveDateTime, ZoneRef};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct VTimezone {
    pub tzid: String,
    pub observances: Vec<TzObservance>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TzObservance {
    pub dtstart: NaiveDateTime,
    pub offset_from: i64,
    pub offset_to: i64,
    pub rrule: Option<RRule>,
    pub rdates: Vec<(NaiveDateTime, bool)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Transition {
    utc: i64,
    offset_from: i64,
    offset_to: i64,
}

#[derive(Clone, Copy)]
pub(super) enum ZoneId {
    Floating,
    Utc,
    Custom(usize),
}

pub(super) struct ZoneResolver<'a> {
    zones: &'a [VTimezone],
    cached: Vec<Vec<Transition>>,
    min_year: i64,
    max_year: i64,
    offset: &'a dyn Fn(i64) -> i64,
}

impl<'a> ZoneResolver<'a> {
    pub fn new(zones: &'a [VTimezone], min_year: i64, max_year: i64, offset: &'a dyn Fn(i64) -> i64) -> Self {
        let min_year = min_year.clamp(0, 9999);
        let max_year = max_year.clamp(min_year, 9999);
        let cached = zones.iter().map(|tz| transitions_for_range(tz, min_year, max_year)).collect();
        Self { zones, cached, min_year, max_year, offset }
    }

    pub fn resolve(&self, zone: &ZoneRef) -> ZoneId {
        match zone {
            ZoneRef::Floating => ZoneId::Floating,
            ZoneRef::Utc => ZoneId::Utc,
            ZoneRef::Named(tzid) => self
                .zones
                .iter()
                .position(|z| z.tzid == *tzid)
                .or_else(|| self.zones.iter().position(|z| z.tzid.eq_ignore_ascii_case(tzid)))
                .map_or(ZoneId::Floating, ZoneId::Custom),
        }
    }

    pub fn to_utc(&self, dt: NaiveDateTime, zone: ZoneId) -> i64 {
        let local_secs = dt.to_secs();
        match zone {
            ZoneId::Utc => local_secs,
            ZoneId::Floating => local_to_utc_pc(local_secs, self.offset),
            ZoneId::Custom(idx) => {
                let y = i64::from(dt.date.year);
                let fallback = self.zones[idx].observances.first().map_or(0, |o| o.offset_from);
                if (self.min_year..=self.max_year).contains(&y) {
                    local_to_utc_transitions(local_secs, &self.cached[idx], fallback)
                } else {
                    let temp = transitions_for_range(&self.zones[idx], (y - 1).max(0), (y + 1).min(9999));
                    local_to_utc_transitions(local_secs, &temp, fallback)
                }
            }
        }
    }

    pub fn utc_to_local(&self, utc: i64) -> LocalTime {
        secs_to_local_time(utc.saturating_add((self.offset)(utc)))
    }
}

pub(super) fn local_to_utc_pc(local_secs: i64, offset: &dyn Fn(i64) -> i64) -> i64 {
    let u0 = local_secs - offset(local_secs);
    let u = local_secs - offset(u0);
    let o_early = offset(u - 7200);
    let o_late = offset(u + 7200);
    let mut cands = [local_secs - o_early, u, local_secs - o_late];
    cands.sort_unstable();
    for cand in cands {
        if cand + offset(cand) == local_secs {
            return cand;
        }
    }
    // Spring gap: shift forward using the pre-transition offset.
    local_secs - o_early
}

fn local_to_utc_transitions(local_secs: i64, transitions: &[Transition], fallback: i64) -> i64 {
    if transitions.is_empty() {
        return local_secs - fallback;
    }
    let before = local_secs - transitions[0].offset_from;
    if before < transitions[0].utc {
        return before;
    }
    for (i, t) in transitions.iter().enumerate() {
        let cand = local_secs - t.offset_to;
        let next_utc = transitions.get(i + 1).map(|n| n.utc);
        if cand >= t.utc && next_utc.is_none_or(|end| cand < end) {
            return cand;
        }
    }
    for t in transitions {
        if t.offset_to > t.offset_from && local_secs >= t.utc + t.offset_from && local_secs < t.utc + t.offset_to {
            return local_secs - t.offset_from;
        }
    }
    local_secs - transitions.last().map_or(fallback, |t| t.offset_to)
}

fn until_ok_obs(until: &Option<Until>, date: Date, dtstart: NaiveDateTime, offset_from: i64) -> bool {
    let dt = NaiveDateTime { date, ..dtstart };
    match until {
        None => true,
        Some(Until::Date(d)) => date <= *d,
        Some(Until::Floating(u)) => dt <= *u,
        Some(Until::Utc(u)) => dt.to_secs() - offset_from <= *u,
    }
}

fn transitions_for_range(tz: &VTimezone, min_year: i64, max_year: i64) -> Vec<Transition> {
    let search_from = Date::new((min_year - 1).clamp(0, 9999) as u16, 1, 1);
    let search_to = Date::new((max_year + 1).clamp(0, 9999) as u16, 12, 31);
    let mut out = Vec::new();

    for obs in &tz.observances {
        for &(rdt, is_utc) in &obs.rdates {
            let utc = if is_utc { rdt.to_secs() } else { rdt.to_secs() - obs.offset_from };
            out.push(Transition { utc, offset_from: obs.offset_from, offset_to: obs.offset_to });
        }

        match &obs.rrule {
            Some(RRule::Supported(rule)) => {
                // Historical rules ending before `search_from` still set the active offset if nothing superseded them.
                let (eff_from, eff_to) = if rule.count.is_some() {
                    (obs.dtstart.date, search_to)
                } else {
                    let pad = rule.interval.saturating_mul(2).max(1);
                    match &rule.until {
                        Some(Until::Utc(u)) => {
                            let (uy, _, _) = civil_from_days_clamped(u.div_euclid(86_400));
                            let uy = i64::from(uy);
                            if uy < min_year - 1 {
                                (Date::new((uy - pad).clamp(0, 9999) as u16, 1, 1), Date::new(uy as u16, 12, 31))
                            } else {
                                (search_from, search_to)
                            }
                        }
                        Some(Until::Date(d)) if i64::from(d.year) < min_year - 1 => {
                            (Date::new((i64::from(d.year) - pad).clamp(0, 9999) as u16, 1, 1), *d)
                        }
                        Some(Until::Floating(dt)) if i64::from(dt.date.year) < min_year - 1 => {
                            (Date::new((i64::from(dt.date.year) - pad).clamp(0, 9999) as u16, 1, 1), dt.date)
                        }
                        _ => (search_from, search_to),
                    }
                };
                let dates = recur::expand_rrule_dates(rule, obs.dtstart.date, eff_from, eff_to, 5_000, |d| {
                    until_ok_obs(&rule.until, d, obs.dtstart, obs.offset_from)
                });
                for d in dates {
                    let utc = NaiveDateTime { date: d, ..obs.dtstart }.to_secs() - obs.offset_from;
                    out.push(Transition { utc, offset_from: obs.offset_from, offset_to: obs.offset_to });
                }
            }
            Some(RRule::Unsupported) | None => {
                let utc = obs.dtstart.to_secs() - obs.offset_from;
                out.push(Transition { utc, offset_from: obs.offset_from, offset_to: obs.offset_to });
            }
        }
    }

    out.sort_by_key(|t| t.utc);
    out
}
