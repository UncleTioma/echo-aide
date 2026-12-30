//! UTC time as text without a date/time crate.

use std::time::{SystemTime, UNIX_EPOCH};

/// `2026-12-26 14:03:09.123` (UTC) for a point in time.
pub fn format_utc(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    format_unix_millis(d.as_millis() as u64)
}

pub fn now_utc() -> String {
    format_utc(SystemTime::now())
}

pub fn format_unix_millis(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}.{:03}", rem / 3600, rem % 3600 / 60, rem % 60, ms % 1000)
}

// Howard Hinnant's days-to-civil algorithm.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch() {
        assert_eq!(format_unix_millis(0), "1970-01-01 00:00:00.000");
    }

    #[test]
    fn known_dates() {
        // 2000-02-29 12:34:56.789 UTC
        assert_eq!(format_unix_millis(951_827_696_789), "2000-02-29 12:34:56.789");
        // 2026-12-26 00:00:00 UTC
        assert_eq!(format_unix_millis(1_798_243_200_000), "2026-12-26 00:00:00.000");
    }
}
