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

#[cfg(any(windows, test))]
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(m);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Seconds east of UTC for `unix` in the PC's current time zone, using that year's DST rules.
#[cfg(windows)]
pub fn local_offset_secs(unix: i64) -> i64 {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTimeEx;

    let days = unix.div_euclid(86_400);
    let rem = unix.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    if !(1601..=30827).contains(&y) {
        return 0;
    }
    let utc = SYSTEMTIME {
        wYear: y as u16,
        wMonth: m as u16,
        wDay: d as u16,
        wHour: (rem / 3600) as u16,
        wMinute: ((rem % 3600) / 60) as u16,
        wSecond: (rem % 60) as u16,
        ..Default::default()
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: `utc` and `local` are valid SYSTEMTIME values; `None` selects the local dynamic time zone.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(None, &utc, &mut local) }.is_err() {
        return 0;
    }
    let local_days = days_from_civil(i64::from(local.wYear), u32::from(local.wMonth), u32::from(local.wDay));
    let local_secs =
        local_days * 86_400 + i64::from(local.wHour) * 3600 + i64::from(local.wMinute) * 60 + i64::from(local.wSecond);
    local_secs - unix
}

#[cfg(not(windows))]
pub fn local_offset_secs(_unix: i64) -> i64 {
    0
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

    #[test]
    fn civil_roundtrip() {
        for days in [-150_000, -1, 0, 1, 11_016, 20_813, 100_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }

    #[test]
    fn local_offset_properties() {
        // Out of Windows SYSTEMTIME range returns 0.
        assert_eq!(local_offset_secs(i64::MIN), 0);
        assert_eq!(local_offset_secs(i64::MAX), 0);
        assert_eq!(local_offset_secs(-20_000_000_000), 0);
        assert_eq!(local_offset_secs(1_000_000_000_000), 0);

        // Every IANA/Windows zone sits within [-12h, +14h] and on whole minutes.
        for t in [0_i64, 951_827_696, 1_768_478_400, 1_784_116_800, 1_798_243_200] {
            let off = local_offset_secs(t);
            assert!((-12 * 3600..=14 * 3600).contains(&off), "offset out of range at {t}: {off}");
            assert_eq!(off % 60, 0, "offset not whole minutes at {t}: {off}");
        }

        // Daily step never jumps by more than 2 hours.
        let jan1 = 1_767_225_600_i64;
        for day in 0..365 {
            let a = local_offset_secs(jan1 + day * 86_400);
            let b = local_offset_secs(jan1 + (day + 1) * 86_400);
            assert!((b - a).abs() <= 7200, "unexpected jump on day {day}: {a} -> {b}");
        }
    }
}
