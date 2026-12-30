use super::{civil_from_days_clamped, zone::local_to_utc_pc, Date, NaiveDateTime};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ComposeTarget {
    Google {
        calendar_id: String,
    },
    OutlookLive,
    OutlookOffice,
    #[default]
    IcsFile,
}

impl ComposeTarget {
    pub fn opens_file(&self) -> bool {
        matches!(self, Self::IcsFile)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEvent {
    pub title: String,
    pub date: Date,
    pub all_day: bool,
    pub start_minute: u16,
    pub end_minute: u16,
}

impl NewEvent {
    pub fn end_date(&self) -> Date {
        if self.all_day || self.end_minute < self.start_minute {
            self.date.plus_days(1)
        } else {
            self.date
        }
    }
}

pub fn target_from_address(address: &str) -> ComposeTarget {
    let Some((_, rest)) = address.trim().split_once("://") else {
        return ComposeTarget::IcsFile;
    };
    let (authority, path_rest) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    let host = if let Some(after) = host_port.strip_prefix('[') {
        after.split_once(']').map_or("", |(inside, _)| inside)
    } else {
        host_port.split_once(':').map_or(host_port, |(h, _)| h)
    };
    let host = host.to_ascii_lowercase();
    let path = path_rest.split(['?', '#']).next().unwrap_or("");
    match host.as_str() {
        "calendar.google.com" => {
            if let Some(after) = path.strip_prefix("/calendar/ical/") {
                let raw_id = after.split('/').next().unwrap_or("");
                let calendar_id = percent_decode(raw_id);
                if !calendar_id.is_empty() {
                    return ComposeTarget::Google { calendar_id };
                }
            }
            ComposeTarget::IcsFile
        }
        "outlook.live.com" => ComposeTarget::OutlookLive,
        "outlook.office365.com" | "outlook.office.com" => ComposeTarget::OutlookOffice,
        _ => ComposeTarget::IcsFile,
    }
}

pub fn parse_time(input: &str) -> Option<u16> {
    let s = input.trim();
    if s.is_empty() || !s.is_ascii() {
        return None;
    }
    let (h, m) = if let Some((hs, ms)) = s.split_once(':').or_else(|| s.split_once('.')) {
        if hs.is_empty() || hs.len() > 2 || ms.len() != 2 {
            return None;
        }
        if !hs.bytes().all(|b| b.is_ascii_digit()) || !ms.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        (hs.parse::<u16>().ok()?, ms.parse::<u16>().ok()?)
    } else {
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        match s.len() {
            1 | 2 => (s.parse::<u16>().ok()?, 0),
            3 => (s[..1].parse::<u16>().ok()?, s[1..].parse::<u16>().ok()?),
            4 => (s[..2].parse::<u16>().ok()?, s[2..].parse::<u16>().ok()?),
            _ => return None,
        }
    };
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0f)]));
        }
    }
    out
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn unix_to_utc_parts(unix: i64) -> (Date, u8, u8, u8) {
    let days = unix.div_euclid(86_400);
    let rem = unix.rem_euclid(86_400);
    let (year, month, day) = civil_from_days_clamped(days);
    (Date::new(year, month, day), (rem / 3600) as u8, ((rem % 3600) / 60) as u8, (rem % 60) as u8)
}

fn local_to_utc_parts(date: Date, minute_of_day: u16, offset: &dyn Fn(i64) -> i64) -> (Date, u8, u8, u8) {
    let m = minute_of_day % 1440;
    let dt = NaiveDateTime { date, hour: (m / 60) as u8, minute: (m % 60) as u8, second: 0 };
    let utc = local_to_utc_pc(dt.to_secs(), offset);
    unix_to_utc_parts(utc)
}

pub fn compose_url(target: &ComposeTarget, event: &NewEvent, offset: &dyn Fn(i64) -> i64) -> Option<String> {
    let title = percent_encode(event.title.trim());
    let end_date = event.end_date();
    match target {
        ComposeTarget::Google { calendar_id } => {
            let dates = if event.all_day {
                format!(
                    "{:04}{:02}{:02}/{:04}{:02}{:02}",
                    event.date.year, event.date.month, event.date.day, end_date.year, end_date.month, end_date.day
                )
            } else {
                let (sd, sh, sm, ss) = local_to_utc_parts(event.date, event.start_minute, offset);
                let (ed, eh, em, es) = local_to_utc_parts(end_date, event.end_minute, offset);
                format!(
                    "{:04}{:02}{:02}T{sh:02}{sm:02}{ss:02}Z/{:04}{:02}{:02}T{eh:02}{em:02}{es:02}Z",
                    sd.year, sd.month, sd.day, ed.year, ed.month, ed.day
                )
            };
            let src = percent_encode(calendar_id);
            Some(format!(
                "https://calendar.google.com/calendar/render?action=TEMPLATE&text={title}&dates={dates}&src={src}"
            ))
        }
        ComposeTarget::OutlookLive | ComposeTarget::OutlookOffice => {
            let base = match target {
                ComposeTarget::OutlookLive => "https://outlook.live.com/calendar/0/deeplink/compose",
                ComposeTarget::OutlookOffice => "https://outlook.office.com/calendar/0/deeplink/compose",
                _ => unreachable!(),
            };
            if event.all_day {
                let startdt = format!("{:04}-{:02}-{:02}", event.date.year, event.date.month, event.date.day);
                let enddt = format!("{:04}-{:02}-{:02}", end_date.year, end_date.month, end_date.day);
                Some(format!(
                    "{base}?path=/calendar/action/compose&rru=addevent&subject={title}&startdt={startdt}&enddt={enddt}&allday=true"
                ))
            } else {
                let (sd, sh, sm, ss) = local_to_utc_parts(event.date, event.start_minute, offset);
                let (ed, eh, em, es) = local_to_utc_parts(end_date, event.end_minute, offset);
                let startdt = format!("{:04}-{:02}-{:02}T{sh:02}:{sm:02}:{ss:02}Z", sd.year, sd.month, sd.day);
                let enddt = format!("{:04}-{:02}-{:02}T{eh:02}:{em:02}:{es:02}Z", ed.year, ed.month, ed.day);
                Some(format!(
                    "{base}?path=/calendar/action/compose&rru=addevent&subject={title}&startdt={startdt}&enddt={enddt}"
                ))
            }
        }
        ComposeTarget::IcsFile => None,
    }
}

pub fn compose_ics(event: &NewEvent, now_unix: i64, offset: &dyn Fn(i64) -> i64) -> String {
    let (td, th, tm, ts) = unix_to_utc_parts(now_unix);
    let dtstamp = format!("{:04}{:02}{:02}T{th:02}{tm:02}{ts:02}Z", td.year, td.month, td.day);
    let uid = format!("echo-{now_unix}-{:016x}@echo-aide", event_hash(event));
    let end_date = event.end_date();
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".to_string(),
        "PRODID:-//Echo Aide//Calendar//EN".to_string(),
        "CALSCALE:GREGORIAN".to_string(),
        "BEGIN:VEVENT".to_string(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{dtstamp}"),
    ];
    if event.all_day {
        lines.push(format!("DTSTART;VALUE=DATE:{:04}{:02}{:02}", event.date.year, event.date.month, event.date.day));
        lines.push(format!("DTEND;VALUE=DATE:{:04}{:02}{:02}", end_date.year, end_date.month, end_date.day));
    } else {
        let (sd, sh, sm, ss) = local_to_utc_parts(event.date, event.start_minute, offset);
        let (ed, eh, em, es) = local_to_utc_parts(end_date, event.end_minute, offset);
        lines.push(format!("DTSTART:{:04}{:02}{:02}T{sh:02}{sm:02}{ss:02}Z", sd.year, sd.month, sd.day));
        lines.push(format!("DTEND:{:04}{:02}{:02}T{eh:02}{em:02}{es:02}Z", ed.year, ed.month, ed.day));
    }
    lines.push(format!("SUMMARY:{}", escape_ics_text(event.title.trim())));
    lines.push("END:VEVENT".to_string());
    lines.push("END:VCALENDAR".to_string());

    let mut out = String::new();
    for line in &lines {
        fold_line(line, &mut out);
    }
    out
}

fn event_hash(event: &NewEvent) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(event.title.as_bytes());
    feed(&event.date.year.to_be_bytes());
    feed(&event.date.month.to_be_bytes());
    feed(&event.date.day.to_be_bytes());
    feed(&[u8::from(event.all_day)]);
    feed(&event.start_minute.to_be_bytes());
    feed(&event.end_minute.to_be_bytes());
    h
}

fn escape_ics_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            _ => out.push(c),
        }
    }
    out
}

fn fold_line(line: &str, out: &mut String) {
    let mut rest = line;
    let mut limit = 75usize;
    while rest.len() > limit {
        let mut cut = 0usize;
        for (idx, ch) in rest.char_indices() {
            let next = idx + ch.len_utf8();
            if next > limit {
                break;
            }
            cut = next;
        }
        if cut == 0 {
            cut = rest.chars().next().map_or(0, char::len_utf8);
        }
        out.push_str(&rest[..cut]);
        out.push_str("\r\n ");
        rest = &rest[cut..];
        limit = 74;
    }
    out.push_str(rest);
    out.push_str("\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ics::{parse, LocalTime};

    fn kyiv_offset_2026(unix: i64) -> i64 {
        const SPRING_2026: i64 = 1_774_746_000;
        const FALL_2026: i64 = 1_792_890_000;
        if (SPRING_2026..FALL_2026).contains(&unix) {
            10_800
        } else {
            7_200
        }
    }

    #[test]
    fn target_from_address_strips_secrets_and_routes_providers() {
        assert_eq!(
            target_from_address("https://calendar.google.com/calendar/ical/user%40gmail.com/private-abc123/basic.ics"),
            ComposeTarget::Google { calendar_id: "user@gmail.com".into() }
        );
        assert_eq!(
            target_from_address(
                "https://calendar.google.com/calendar/ical/team%251%40group.calendar.google.com/public/basic.ics"
            ),
            ComposeTarget::Google { calendar_id: "team%1@group.calendar.google.com".into() }
        );
        assert_eq!(
            target_from_address("https://calendar.google.com/calendar/ical//private-x/basic.ics"),
            ComposeTarget::IcsFile
        );
        assert_eq!(
            target_from_address("https://outlook.live.com/owa/calendar/secret/calendar.ics"),
            ComposeTarget::OutlookLive
        );
        assert_eq!(
            target_from_address("https://outlook.office365.com/owa/calendar/secret/calendar.ics"),
            ComposeTarget::OutlookOffice
        );
        assert_eq!(
            target_from_address("https://outlook.office.com/owa/calendar/secret/calendar.ics"),
            ComposeTarget::OutlookOffice
        );
        assert_eq!(
            target_from_address("https://calendar.proton.me/api/calendar/v1/url/secret/calendar.ics"),
            ComposeTarget::IcsFile
        );
    }

    #[test]
    fn time_parsing_accepts_expected_formats_and_rejects_bad_input() {
        assert_eq!(parse_time("15"), Some(15 * 60));
        assert_eq!(parse_time("15:30"), Some(15 * 60 + 30));
        assert_eq!(parse_time("15.30"), Some(15 * 60 + 30));
        assert_eq!(parse_time("1530"), Some(15 * 60 + 30));
        assert_eq!(parse_time("9"), Some(9 * 60));
        assert_eq!(parse_time(" 930 "), Some(9 * 60 + 30));
        assert_eq!(parse_time("0"), Some(0));
        assert_eq!(parse_time("23:59"), Some(23 * 60 + 59));

        for bad in ["", "   ", "24", "24:00", "12:60", "15:3", "15.3", "999", "12345", "ab:cd", "-1"] {
            assert_eq!(parse_time(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn percent_encoding_handles_utf8_ukrainian_and_reserved_chars() {
        assert_eq!(percent_encode("A&B #1 + 2"), "A%26B%20%231%20%2B%202");
        assert_eq!(percent_encode("Зустріч"), "%D0%97%D1%83%D1%81%D1%82%D1%80%D1%96%D1%87");
        assert_eq!(percent_decode("user%40gmail.com"), "user@gmail.com");
        assert_eq!(percent_decode("%D0%9A%D0%B8%D1%97%D0%B2"), "Київ");
    }

    #[test]
    fn google_url_handles_timed_dst_year_rollover_and_all_day() {
        let target = ComposeTarget::Google { calendar_id: "user@gmail.com".into() };

        let timed_winter = NewEvent {
            title: "Sync & Review #1 + QA".into(),
            date: Date::new(2026, 12, 31),
            all_day: false,
            start_minute: 23 * 60 + 30,
            end_minute: 30,
        };
        let url = compose_url(&target, &timed_winter, &kyiv_offset_2026).unwrap();
        assert_eq!(
            url,
            "https://calendar.google.com/calendar/render?action=TEMPLATE&text=Sync%20%26%20Review%20%231%20%2B%20QA&dates=20261231T213000Z/20261231T223000Z&src=user%40gmail.com"
        );

        let timed_summer = NewEvent {
            title: "Літо".into(),
            date: Date::new(2026, 7, 1),
            all_day: false,
            start_minute: 10 * 60,
            end_minute: 11 * 60,
        };
        let summer_url = compose_url(&target, &timed_summer, &kyiv_offset_2026).unwrap();
        assert_eq!(
            summer_url,
            "https://calendar.google.com/calendar/render?action=TEMPLATE&text=%D0%9B%D1%96%D1%82%D0%BE&dates=20260701T070000Z/20260701T080000Z&src=user%40gmail.com"
        );

        let all_day = NewEvent {
            title: "New Year".into(),
            date: Date::new(2026, 12, 31),
            all_day: true,
            start_minute: 0,
            end_minute: 0,
        };
        let ad_url = compose_url(&target, &all_day, &kyiv_offset_2026).unwrap();
        assert_eq!(
            ad_url,
            "https://calendar.google.com/calendar/render?action=TEMPLATE&text=New%20Year&dates=20261231/20270101&src=user%40gmail.com"
        );
    }

    #[test]
    fn outlook_urls_handle_timed_and_all_day_rollover() {
        let ev = NewEvent {
            title: "Зустріч & Плани".into(),
            date: Date::new(2026, 1, 31),
            all_day: false,
            start_minute: 23 * 60,
            end_minute: 60,
        };
        let live = compose_url(&ComposeTarget::OutlookLive, &ev, &kyiv_offset_2026).unwrap();
        assert_eq!(
            live,
            "https://outlook.live.com/calendar/0/deeplink/compose?path=/calendar/action/compose&rru=addevent&subject=%D0%97%D1%83%D1%81%D1%82%D1%80%D1%96%D1%87%20%26%20%D0%9F%D0%BB%D0%B0%D0%BD%D0%B8&startdt=2026-01-31T21:00:00Z&enddt=2026-01-31T23:00:00Z"
        );

        let all_day = NewEvent {
            title: "Holiday".into(),
            date: Date::new(2026, 2, 28),
            all_day: true,
            start_minute: 0,
            end_minute: 0,
        };
        let office = compose_url(&ComposeTarget::OutlookOffice, &all_day, &kyiv_offset_2026).unwrap();
        assert_eq!(
            office,
            "https://outlook.office.com/calendar/0/deeplink/compose?path=/calendar/action/compose&rru=addevent&subject=Holiday&startdt=2026-02-28&enddt=2026-03-01&allday=true"
        );
    }

    #[test]
    fn ics_file_has_crlf_folding_escaping_uid_dtstamp_and_roundtrips() {
        let long_title = "Зустріч, обговорення; деталі \\ план — ".repeat(3);
        let ev = NewEvent {
            title: long_title.clone(),
            date: Date::new(2026, 12, 31),
            all_day: false,
            start_minute: 23 * 60 + 30,
            end_minute: 30,
        };
        let ics = compose_ics(&ev, 1_798_675_200, &kyiv_offset_2026);
        assert!(ics.ends_with("\r\n"));
        for raw_line in ics.split("\r\n") {
            assert!(raw_line.len() <= 75, "line too long ({} bytes): {raw_line}", raw_line.len());
        }
        assert!(ics.contains("\r\nUID:echo-1798675200-"));
        assert!(ics.contains("\r\nDTSTAMP:20261231T000000Z\r\n"));
        assert!(ics.contains("\r\nDTSTART:20261231T213000Z\r\n"));
        assert!(ics.contains("\r\nDTEND:20261231T223000Z\r\n"));
        assert!(ics.contains("\\,"));
        assert!(ics.contains("\\;"));
        assert!(ics.contains("\\\\"));

        let cal = parse(&ics).unwrap();
        let parsed = cal.between(Date::new(2026, 12, 31), Date::new(2027, 1, 2), &kyiv_offset_2026);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].title, long_title.trim());
        assert_eq!(parsed[0].start, LocalTime { date: Date::new(2026, 12, 31), minute: 23 * 60 + 30 });
        assert_eq!(parsed[0].end, LocalTime { date: Date::new(2027, 1, 1), minute: 30 });

        let ad = NewEvent {
            title: "День".into(),
            date: Date::new(2026, 12, 31),
            all_day: true,
            start_minute: 0,
            end_minute: 0,
        };
        let ad_ics = compose_ics(&ad, 1_798_675_200, &kyiv_offset_2026);
        assert!(ad_ics.contains("\r\nDTSTART;VALUE=DATE:20261231\r\n"));
        assert!(ad_ics.contains("\r\nDTEND;VALUE=DATE:20270101\r\n"));
    }
}
