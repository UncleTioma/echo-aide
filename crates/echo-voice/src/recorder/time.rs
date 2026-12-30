use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// UTC instant stored as Unix seconds and sub-second nanoseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp {
    secs: i64,
    nanos: u32,
}

impl Timestamp {
    pub fn from_unix(secs: i64, nanos: u32) -> Self {
        let extra = i64::from(nanos / 1_000_000_000);
        Self { secs: secs.saturating_add(extra), nanos: nanos % 1_000_000_000 }
    }

    pub fn from_system_time(t: SystemTime) -> Self {
        match t.duration_since(UNIX_EPOCH) {
            Ok(d) => Self::from_unix(i64::try_from(d.as_secs()).unwrap_or(i64::MAX), d.subsec_nanos()),
            Err(e) => {
                let d = e.duration();
                let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
                let nanos = d.subsec_nanos();
                if nanos == 0 {
                    Self { secs: -secs, nanos: 0 }
                } else {
                    Self { secs: -secs - 1, nanos: 1_000_000_000 - nanos }
                }
            }
        }
    }

    pub fn now() -> Self {
        Self::from_system_time(SystemTime::now())
    }

    pub fn unix_secs(self) -> i64 {
        self.secs
    }

    pub fn nanos(self) -> u32 {
        self.nanos
    }

    pub fn sub_days(self, days: u32) -> Self {
        Self { secs: self.secs.saturating_sub(i64::from(days) * 86_400), nanos: self.nanos }
    }

    pub fn duration_ms_since(self, earlier: Self) -> i64 {
        let sec_diff = self.secs.saturating_sub(earlier.secs);
        let nano_diff = i64::from(self.nanos) - i64::from(earlier.nanos);
        sec_diff.saturating_mul(1000).saturating_add(nano_diff.div_euclid(1_000_000))
    }

    pub fn format_id_prefix(self) -> String {
        let (y, m, d, hh, mm, ss) = civil_from_secs(self.secs);
        format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}")
    }

    pub fn format_title_stamp(self) -> String {
        let (_, m, d, hh, mm, _) = civil_from_secs(self.secs);
        format!("{d:02}.{m:02} {hh:02}:{mm:02}")
    }

    pub fn format_local_title_stamp(self, zone_secs: i64) -> String {
        Self::from_unix(self.secs.saturating_add(zone_secs), 0).format_title_stamp()
    }

    pub fn current_local_zone_secs() -> i64 {
        #[cfg(windows)]
        {
            let (h, m, _, _) = echo_platform::uiloop::local_time();
            echo_core::recordings::zone_secs_from_local(Self::now().unix_secs(), h, m)
        }
        #[cfg(not(windows))]
        {
            0
        }
    }

    pub fn to_rfc3339(self) -> String {
        let (y, m, d, hh, mm, ss) = civil_from_secs(self.secs);
        if self.nanos == 0 {
            format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
        } else {
            let frac = format!("{:09}", self.nanos);
            let trimmed = frac.trim_end_matches('0');
            format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{trimmed}Z")
        }
    }

    pub fn parse_rfc3339(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.len() < 20 {
            return None;
        }
        let b = s.as_bytes();
        if b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't') || b[13] != b':' || b[16] != b':' {
            return None;
        }
        let y: i64 = s.get(0..4)?.parse().ok()?;
        let m: u32 = s.get(5..7)?.parse().ok()?;
        let d: u32 = s.get(8..10)?.parse().ok()?;
        let hh: u32 = s.get(11..13)?.parse().ok()?;
        let mm: u32 = s.get(14..16)?.parse().ok()?;
        let ss: u32 = s.get(17..19)?.parse().ok()?;

        if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) || hh > 23 || mm > 59 || ss > 59 {
            return None;
        }

        let mut rest = s.get(19..)?;
        let mut nanos = 0_u32;
        if let Some(after_dot) = rest.strip_prefix('.') {
            let digits_len = after_dot.bytes().take_while(u8::is_ascii_digit).count();
            if digits_len == 0 {
                return None;
            }
            let frac_str = &after_dot[..digits_len.min(9)];
            let mut val: u32 = frac_str.parse().ok()?;
            for _ in frac_str.len()..9 {
                val *= 10;
            }
            nanos = val;
            rest = &after_dot[digits_len..];
        }

        let offset_secs: i64 = if rest.eq_ignore_ascii_case("z") {
            0
        } else if rest.len() == 6 && (rest.starts_with('+') || rest.starts_with('-')) && rest.as_bytes()[3] == b':' {
            let sign: i64 = if rest.starts_with('-') { -1 } else { 1 };
            let oh: i64 = rest.get(1..3)?.parse().ok()?;
            let om: i64 = rest.get(4..6)?.parse().ok()?;
            if oh > 23 || om > 59 {
                return None;
            }
            sign * (oh * 3600 + om * 60)
        } else {
            return None;
        };

        let days = days_from_civil(y, m, d);
        let secs = days * 86_400 + i64::from(hh) * 3600 + i64::from(mm) * 60 + i64::from(ss) - offset_secs;
        Some(Self { secs, nanos })
    }
}

impl From<SystemTime> for Timestamp {
    fn from(t: SystemTime) -> Self {
        Self::from_system_time(t)
    }
}

impl From<Timestamp> for SystemTime {
    fn from(ts: Timestamp) -> Self {
        if ts.secs >= 0 {
            UNIX_EPOCH + Duration::new(ts.secs as u64, ts.nanos)
        } else {
            let abs = ts.secs.unsigned_abs();
            if ts.nanos == 0 {
                UNIX_EPOCH - Duration::from_secs(abs)
            } else {
                UNIX_EPOCH - Duration::new(abs - 1, 1_000_000_000 - ts.nanos)
            }
        }
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_rfc3339())
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_rfc3339())
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if s.is_empty() {
            return Ok(Self::default());
        }
        Self::parse_rfc3339(&s).ok_or_else(|| serde::de::Error::custom("invalid RFC3339 timestamp"))
    }
}

fn is_leap(y: i64) -> bool {
    y.rem_euclid(4) == 0 && (y.rem_euclid(100) != 0 || y.rem_euclid(400) == 0)
}

fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn civil_from_secs(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let (y, m, d) = civil_from_days(days);
    (y, m, d, rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m_adj = i64::from(m) + if m > 2 { -3 } else { 9 };
    let doy = (153 * m_adj + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_roundtrip_and_offsets() {
        let ts = Timestamp::from_unix(1_798_296_301, 123_450_000);
        let s = ts.to_rfc3339();
        assert_eq!(s, "2026-12-26T14:45:01.12345Z");
        assert_eq!(Timestamp::parse_rfc3339(&s), Some(ts));

        let with_tz = Timestamp::parse_rfc3339("2026-12-26T16:45:01.12345+02:00");
        assert_eq!(with_tz, Some(ts));
        assert_eq!(ts.format_id_prefix(), "20261226-144501");
        assert_eq!(ts.format_title_stamp(), "26.12 14:45");
    }

    #[test]
    fn go_zero_time_and_sub_days() {
        let zero = Timestamp::parse_rfc3339("0001-01-01T00:00:00Z").unwrap();
        assert_eq!(zero.to_rfc3339(), "0001-01-01T00:00:00Z");
        let t = Timestamp::from_unix(10 * 86_400, 0);
        assert_eq!(t.sub_days(5), Timestamp::from_unix(5 * 86_400, 0));
    }

    #[test]
    fn local_title_stamp_applies_timezone_offset() {
        let late_utc = Timestamp::parse_rfc3339("2026-12-26T22:30:00Z").unwrap();
        assert_eq!(late_utc.format_local_title_stamp(7200), "27.12 00:30");
        let early_utc = Timestamp::parse_rfc3339("2026-12-26T02:15:00Z").unwrap();
        assert_eq!(early_utc.format_local_title_stamp(-18_000), "25.12 21:15");
        assert_eq!(early_utc.format_local_title_stamp(19_800), "26.12 07:45");
    }
}
