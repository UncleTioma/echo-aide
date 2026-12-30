//! `/timer` and `/remind` argument parsing (port of Go `ParseTimerInputForLang`).

use crate::i18n::Language;
use std::time::Duration;

const DAY_MS: i64 = 86_400_000;

/// "Now" as the parser needs it: absolute time plus the local time of day, so the core needs no
/// time-zone database. The caller reads both from the OS clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalClock {
    pub unix_ms: i64,
    /// Milliseconds since local midnight, `0..86_400_000`.
    pub ms_of_day: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedTimer {
    pub duration: Duration,
    pub label: String,
    pub is_remind: bool,
    /// The input named a clock time ("18:30"), not a length of time.
    pub at_clock_time: bool,
}

fn pick(lang: Language, en: &str, uk: &str) -> String {
    if lang == Language::Uk { uk } else { en }.to_string()
}

/// Go `time.Duration.String()` for the values timers use (`15m0s`, `1h20m0s`, `30s`, `1.5s`).
pub fn go_duration(d: Duration) -> String {
    let total_ns = d.as_nanos();
    if total_ns == 0 {
        return "0s".into();
    }
    if total_ns < 1_000_000_000 {
        return if total_ns < 1_000 {
            format!("{total_ns}ns")
        } else if total_ns < 1_000_000 {
            frac(total_ns, 1_000, "µs")
        } else {
            frac(total_ns, 1_000_000, "ms")
        };
    }
    let secs = d.as_secs();
    let sub = d.subsec_nanos();
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    let mut sec_part = s.to_string();
    if sub > 0 {
        let f = format!("{sub:09}");
        sec_part.push('.');
        sec_part.push_str(f.trim_end_matches('0'));
    }
    if h > 0 {
        format!("{h}h{m}m{sec_part}s")
    } else if m > 0 {
        format!("{m}m{sec_part}s")
    } else {
        format!("{sec_part}s")
    }
}

fn frac(v: u128, unit: u128, suffix: &str) -> String {
    let whole = v / unit;
    let rem = v % unit;
    if rem == 0 {
        return format!("{whole}{suffix}");
    }
    let width = unit.to_string().len() - 1;
    let f = format!("{rem:0width$}");
    format!("{whole}.{}{suffix}", f.trim_end_matches('0'))
}

fn unit_seconds(unit: &str) -> Option<f64> {
    match unit {
        "h" | "hour" | "hours" | "год" => Some(3600.0),
        "m" | "min" | "mins" | "хв" => Some(60.0),
        "s" | "sec" | "secs" | "сек" => Some(1.0),
        "ms" => Some(0.001),
        _ => None,
    }
}

/// `15m`, `1h30m`, `2.5h`, `45сек`, `10хв`. A bare number is not a duration.
pub fn parse_single_duration(s: &str) -> Option<Duration> {
    let s = s.trim().to_lowercase();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut total = 0.0f64;
    let mut any = false;
    while i < chars.len() {
        let start = i;
        while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
            i += 1;
        }
        let num: String = chars[start..i].iter().collect();
        let value: f64 = num.parse().ok()?;
        let ustart = i;
        while i < chars.len() && !(chars[i].is_ascii_digit() || chars[i] == '.') {
            i += 1;
        }
        let unit: String = chars[ustart..i].iter().collect();
        total += value * unit_seconds(&unit)?;
        any = true;
    }
    if !any || !total.is_finite() || total < 0.0 || total > 1e9 {
        return None;
    }
    Some(Duration::from_secs_f64(total))
}

fn has_unit_suffix(p: &str) -> bool {
    ["h", "m", "s", "min", "sec", "хв", "год", "сек"].iter().any(|u| p.ends_with(u))
}

const AT_PREFIXES: &[&str] =
    &["tomorrow at", "завтра о", "завтра в", "today at", "сьогодні о", "сьогодні в", "at", "о", "в"];

fn lower_chars(s: &str) -> Vec<char> {
    s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

fn starts_with_at(chars: &[char], i: usize, pat: &str) -> Option<usize> {
    let mut j = i;
    for pc in pat.chars() {
        if chars.get(j) != Some(&pc) {
            return None;
        }
        j += 1;
    }
    Some(j)
}

/// `\s*(\d{1,2})[:.](\d{2})` at `i`; returns (end, hour, minute).
fn match_clock(chars: &[char], mut i: usize) -> Option<(usize, u32, u32)> {
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    let d = |k: usize| chars.get(k).and_then(|c| c.to_digit(10)).filter(|_| chars[k].is_ascii_digit());
    for hour_digits in [2usize, 1] {
        let mut h = 0;
        let mut ok = true;
        for k in 0..hour_digits {
            match d(i + k) {
                Some(v) => h = h * 10 + v,
                None => ok = false,
            }
        }
        if !ok {
            continue;
        }
        let sep = i + hour_digits;
        if !matches!(chars.get(sep), Some(':') | Some('.')) {
            continue;
        }
        if let (Some(a), Some(b)) = (d(sep + 1), d(sep + 2)) {
            return Some((sep + 3, h, a * 10 + b));
        }
    }
    None
}

/// Leftmost match of the Go `timeAtRegex`; `(start, end, hour, minute)`.
fn find_clock_time(chars: &[char]) -> Option<(usize, usize, u32, u32)> {
    for start in 0..chars.len() {
        for pre in AT_PREFIXES {
            if let Some(after) = starts_with_at(chars, start, pre) {
                // `\s+` after the multi-word prefixes, `\s*` is covered by match_clock.
                if let Some((end, h, m)) = match_clock(chars, after) {
                    return Some((start, end, h, m));
                }
            }
        }
        if let Some((end, h, m)) = match_clock(chars, start) {
            return Some((start, end, h, m));
        }
    }
    None
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head: String = s.chars().take(prefix.chars().count()).collect();
    if head.to_lowercase() == prefix {
        Some(&s[head.len()..])
    } else {
        None
    }
}

pub fn parse_timer_input(input: &str, lang: Language, clock: LocalClock) -> Result<ParsedTimer, String> {
    let mut s = input.trim().to_string();
    let mut is_remind = false;
    if let Some(rest) = strip_prefix_ci(&s, "remind ") {
        is_remind = true;
        s = rest.trim().to_string();
    } else if let Some(rest) = strip_prefix_ci(&s, "timer ") {
        s = rest.trim().to_string();
    }

    if is_remind {
        let lower = s.to_lowercase();
        let tomorrow = lower.contains("tomorrow") || lower.contains("завтра");
        let chars: Vec<char> = s.chars().collect();
        let lchars = lower_chars(&s);
        if let Some((start, end, h, m)) = find_clock_time(&lchars) {
            if h < 24 && m < 60 {
                let target = i64::from(h) * 3_600_000 + i64::from(m) * 60_000;
                let mut delta = target - i64::from(clock.ms_of_day);
                // "tomorrow" or a time that has already passed today.
                if tomorrow || delta <= 0 {
                    delta += DAY_MS;
                }
                let before: String = chars[..start].iter().collect();
                let after: String = chars[end..].iter().collect();
                let mut rest = format!("{} {}", before.trim(), after.trim()).trim().to_string();
                for p in ["про ", "на ", "to ", "about "] {
                    if let Some(r) = strip_prefix_ci(&rest, p) {
                        rest = r.trim().to_string();
                        break;
                    }
                }
                if rest.is_empty() {
                    rest = match lang {
                        Language::Uk => format!("Нагадування на {h:02}:{m:02}"),
                        Language::En => format!("Reminder for {h:02}:{m:02}"),
                    };
                }
                return Ok(ParsedTimer {
                    duration: Duration::from_millis(delta as u64),
                    label: rest,
                    is_remind: true,
                    at_clock_time: true,
                });
            }
        }
    }

    for p in ["in ", "через "] {
        if let Some(r) = strip_prefix_ci(&s, p) {
            s = r.trim().to_string();
            break;
        }
    }

    let parts: Vec<&str> = s.split_whitespace().collect();
    let Some(first) = parts.first() else {
        return Err(pick(lang, "specify timer duration", "вкажіть тривалість таймера"));
    };

    let mut total = Duration::ZERO;
    let mut consumed = 0;
    for (i, part) in parts.iter().enumerate().take(3) {
        let p = part.to_lowercase();
        if has_unit_suffix(&p) {
            if let Some(d) = parse_single_duration(&p).filter(|d| !d.is_zero()) {
                total += d;
                consumed = i + 1;
                continue;
            }
        }
        break;
    }
    if total.is_zero() {
        if let Some(d) = parse_single_duration(first).filter(|d| !d.is_zero()) {
            total = d;
            consumed = 1;
        }
    }
    if total.is_zero() {
        let prefix = pick(lang, "invalid duration: ", "некоректна тривалість: ");
        return Err(format!("{prefix}{first}"));
    }
    let mut label = parts[consumed..].join(" ");
    if label.is_empty() {
        label = match lang {
            Language::Uk => format!("Таймер на {}", go_duration(total)),
            Language::En => format!("Timer for {}", go_duration(total)),
        };
    }
    Ok(ParsedTimer { duration: total, label, is_remind, at_clock_time: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: LocalClock = LocalClock { unix_ms: 1_700_000_000_000, ms_of_day: 12 * 3_600_000 };

    fn p(input: &str) -> Result<ParsedTimer, String> {
        parse_timer_input(input, Language::En, NOON)
    }

    #[test]
    fn go_table() {
        let cases: &[(&str, u64, &str, bool, bool)] = &[
            ("15m Чайник", 900, "Чайник", false, false),
            ("30s", 30, "Timer for 30s", false, false),
            ("1h 20m Працювати", 4800, "Працювати", false, false),
            ("remind in 2h зустріч", 7200, "зустріч", true, false),
            ("invalid duration", 0, "", false, true),
        ];
        for (input, secs, title, remind, err) in cases {
            let r = p(input);
            if *err {
                assert!(r.is_err(), "{input}");
                continue;
            }
            let r = r.unwrap();
            assert_eq!(r.duration.as_secs(), *secs, "{input}");
            assert_eq!(r.label, *title, "{input}");
            assert_eq!(r.is_remind, *remind, "{input}");
        }
    }

    #[test]
    fn ukrainian_default_label() {
        let r = parse_timer_input("30s", Language::Uk, NOON).unwrap();
        assert_eq!((r.duration.as_secs(), r.label.as_str(), r.is_remind), (30, "Таймер на 30s", false));
    }

    #[test]
    fn prefixes_and_units() {
        assert_eq!(p("timer 10хв чай").unwrap().duration.as_secs(), 600);
        assert!(p("через 5 хв").is_err());
        assert_eq!(p("через 5хв").unwrap().duration.as_secs(), 300);
        assert_eq!(p("in 1h30m").unwrap().duration.as_secs(), 5400);
        assert_eq!(p("2h 30m 15s x").unwrap().duration.as_secs(), 9015);
        assert_eq!(p("1.5h").unwrap().duration.as_secs(), 5400);
        assert_eq!(p("90сек").unwrap().duration.as_secs(), 90);
        assert_eq!(p("15min Tea").unwrap().label, "Tea");
        assert!(p("").is_err());
        assert!(p("   ").is_err());
        assert!(p("0s").is_err());
        assert!(p("abc").is_err());
        assert!(p("5").is_err());
    }

    #[test]
    fn remind_at_clock_time() {
        let r = p("remind tomorrow at 10:00 Meeting").unwrap();
        // noon -> 10:00 tomorrow = 22h
        assert_eq!(r.duration, Duration::from_secs(22 * 3600));
        assert_eq!((r.label.as_str(), r.is_remind, r.at_clock_time), ("Meeting", true, true));
        let r = p("remind 18:30").unwrap();
        assert_eq!(r.duration, Duration::from_secs(6 * 3600 + 1800));
        assert_eq!(r.label, "Reminder for 18:30");
        // already passed today -> next day
        let r = p("remind at 09.15 to call mom").unwrap();
        assert_eq!(r.duration, Duration::from_secs(21 * 3600 + 15 * 60));
        assert_eq!(r.label, "call mom");
        let r = parse_timer_input("remind завтра о 8:05 про зустріч", Language::Uk, NOON).unwrap();
        assert_eq!(r.duration, Duration::from_secs(20 * 3600 + 5 * 60));
        assert_eq!(r.label, "зустріч");
        let r = parse_timer_input("remind 7:00", Language::Uk, NOON).unwrap();
        assert_eq!(r.label, "Нагадування на 07:00");
        // invalid clock falls through to duration parsing and fails
        assert!(p("remind 25:99").is_err());
        // label before the time is kept
        assert_eq!(p("remind meeting at 18:30").unwrap().label, "meeting");
    }

    #[test]
    fn go_duration_format() {
        assert_eq!(go_duration(Duration::from_secs(30)), "30s");
        assert_eq!(go_duration(Duration::from_secs(900)), "15m0s");
        assert_eq!(go_duration(Duration::from_secs(4800)), "1h20m0s");
        assert_eq!(go_duration(Duration::from_millis(1500)), "1.5s");
        assert_eq!(go_duration(Duration::from_millis(500)), "500ms");
        assert_eq!(go_duration(Duration::ZERO), "0s");
    }
}
