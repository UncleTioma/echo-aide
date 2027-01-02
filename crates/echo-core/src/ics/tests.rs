use super::*;

fn d(y: u16, m: u16, day: u16) -> Date {
    Date::new(y, m, day)
}

fn lt(y: u16, m: u16, day: u16, hour: u16, min: u16) -> LocalTime {
    LocalTime { date: d(y, m, day), minute: hour * 60 + min }
}

fn utc_offset(_: i64) -> i64 {
    0
}

fn kyiv_offset_2026(unix: i64) -> i64 {
    // 2026-03-29 01:00:00 UTC and 2026-10-25 01:00:00 UTC.
    const SPRING_2026: i64 = 1_774_746_000;
    const FALL_2026: i64 = 1_792_890_000;
    if (SPRING_2026..FALL_2026).contains(&unix) {
        10_800
    } else {
        7_200
    }
}

const KYIV_VTIMEZONE: &str = "\
BEGIN:VTIMEZONE\r\n\
TZID:Europe/Kyiv\r\n\
X-LIC-LOCATION:Europe/Kyiv\r\n\
BEGIN:DAYLIGHT\r\n\
TZOFFSETFROM:+0200\r\n\
TZOFFSETTO:+0300\r\n\
TZNAME:EEST\r\n\
DTSTART:19700329T030000\r\n\
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\n\
END:DAYLIGHT\r\n\
BEGIN:STANDARD\r\n\
TZOFFSETFROM:+0300\r\n\
TZOFFSETTO:+0200\r\n\
TZNAME:EET\r\n\
DTSTART:19701025T040000\r\n\
RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\n\
END:STANDARD\r\n\
END:VTIMEZONE\r\n";

#[test]
fn address_validation() {
    assert_eq!(
        address("  webcal://calendar.example.com/ical/secret/basic.ics  "),
        Some("https://calendar.example.com/ical/secret/basic.ics".into())
    );
    assert_eq!(address("WEBCAL://example.com/a.ics?tok=1"), Some("https://example.com/a.ics?tok=1".into()));
    assert_eq!(address("HTTPS://example.com:8443/cal.ics"), Some("https://example.com:8443/cal.ics".into()));
    assert_eq!(address("https://[::1]:8443/cal.ics"), Some("https://[::1]:8443/cal.ics".into()));

    for bad in [
        "",
        "   ",
        "http://example.com/cal.ics",
        "ftp://example.com/cal.ics",
        "https://",
        "https:///cal.ics",
        "https://:443/cal.ics",
        "https://./cal.ics",
        "https://example.com/my cal.ics",
        "https://example.com/cal\n.ics",
        "https://example.com/cal\0.ics",
        "webcal://",
        "calendar.example.com/cal.ics",
    ] {
        assert_eq!(address(bad), None, "{bad:?}");
    }
}

#[test]
fn event_on_over_running() {
    let midnight_end = Event {
        title: "Late".into(),
        location: String::new(),
        all_day: false,
        start: lt(2026, 3, 10, 22, 0),
        end: lt(2026, 3, 11, 0, 0),
    };
    assert!(midnight_end.on(d(2026, 3, 10)));
    assert!(!midnight_end.on(d(2026, 3, 11)));
    assert!(!midnight_end.running(lt(2026, 3, 10, 21, 59)));
    assert!(midnight_end.running(lt(2026, 3, 10, 22, 0)));
    assert!(!midnight_end.running(lt(2026, 3, 11, 0, 0)));
    assert!(midnight_end.over(lt(2026, 3, 11, 0, 0)));

    let zero_len = Event {
        title: "Ping".into(),
        location: String::new(),
        all_day: false,
        start: lt(2026, 3, 10, 10, 0),
        end: lt(2026, 3, 10, 10, 0),
    };
    assert!(zero_len.on(d(2026, 3, 10)));
    assert!(!zero_len.on(d(2026, 3, 11)));
    assert!(!zero_len.over(lt(2026, 3, 10, 9, 59)));
    assert!(zero_len.over(lt(2026, 3, 10, 10, 0)));
    assert!(!zero_len.running(lt(2026, 3, 10, 10, 0)));
}

#[test]
fn folding_escapes_bom_and_params() {
    let ics = "\u{feff}BEGIN:VCALENDAR\n\
        X-WR-CALNAME:Team\\, Cal\\; 2026\n\
        begin:vevent\n\
        uid:fold-1@example.com\n\
        dtstart;tzid=\"Example/Zone:1;2,3\":20260315T090000\n\
        dtend:20260315T100000\n\
        summary:Planning\\, Step 1\\; Part A\n\x20\\nLine 2\\\\End\n\t! Привіт\n\
        location:Room 4\\nFloor 2\n\
        description:Secret notes dropped\n\
        end:vevent\n\
        END:VCALENDAR\n";

    let cal = parse(ics).unwrap();
    assert_eq!(cal.name(), "Team, Cal; 2026");
    let evs = cal.between(d(2026, 3, 15), d(2026, 3, 16), &utc_offset);
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].title, "Planning, Step 1; Part A Line 2\\End! Привіт");
    assert_eq!(evs[0].location, "Room 4 Floor 2");
}

#[test]
fn all_day_multi_day_and_sorting() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:a1@example.com\r\n\
DTSTART;VALUE=DATE:20260310\r\n\
DTEND;VALUE=DATE:20260313\r\n\
SUMMARY:Conf\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:a2@example.com\r\n\
DTSTART:20260310T000000\r\n\
DURATION:PT1H\r\n\
SUMMARY:Midnight Call\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:a3@example.com\r\n\
DTSTART;VALUE=DATE:20260310\r\n\
SUMMARY:Alpha Day\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:a4@example.com\r\n\
DTSTART:20260309T230000\r\n\
DTEND:20260310T010000\r\n\
SUMMARY:Overnight\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 3, 10), d(2026, 3, 12), &utc_offset);
    let titles: Vec<&str> = evs.iter().map(|e| e.title.as_str()).collect();
    // Overnight starts Mar 9, then Mar 10 all-days sorted by title before Mar 10 00:00 timed.
    assert_eq!(titles, ["Overnight", "Alpha Day", "Conf", "Midnight Call"]);
    assert!(evs[1].all_day && evs[1].end == lt(2026, 3, 11, 0, 0));
    assert!(evs[2].all_day && evs[2].end == lt(2026, 3, 13, 0, 0));
    assert!(evs[2].on(d(2026, 3, 12)));
    assert!(!evs[2].on(d(2026, 3, 13)));
}

#[test]
fn utc_event_shown_in_plus_2_and_plus_3() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:u1@example.com\r\n\
DTSTART:20260329T080000Z\r\n\
DTEND:20260329T093000Z\r\n\
SUMMARY:Sync\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:u2@example.com\r\n\
DTSTART;VALUE=DATE:20260329\r\n\
SUMMARY:Holiday\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let winter = cal.between(d(2026, 3, 29), d(2026, 3, 30), &|_| 7_200);
    assert_eq!(winter[0].title, "Holiday");
    assert_eq!(winter[0].start, lt(2026, 3, 29, 0, 0));
    assert_eq!(winter[1].start, lt(2026, 3, 29, 10, 0));
    assert_eq!(winter[1].end, lt(2026, 3, 29, 11, 30));

    let summer = cal.between(d(2026, 3, 29), d(2026, 3, 30), &|_| 10_800);
    assert_eq!(summer[0].start, lt(2026, 3, 29, 0, 0));
    assert_eq!(summer[1].start, lt(2026, 3, 29, 11, 0));
    assert_eq!(summer[1].end, lt(2026, 3, 29, 12, 30));
}

#[test]
fn kyiv_vtimezone_weekly_across_march_and_october_dst() {
    let ics = format!(
        "BEGIN:VCALENDAR\r\n{KYIV_VTIMEZONE}\
         BEGIN:VEVENT\r\n\
         UID:weekly-kyiv@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20260322T100000\r\n\
         DURATION:PT1H\r\n\
         RRULE:FREQ=WEEKLY\r\n\
         SUMMARY:Standup\r\n\
         END:VEVENT\r\n\
         END:VCALENDAR\r\n"
    );
    let cal = parse(&ics).unwrap();

    // Viewed in Kyiv local time: 10:00 stays 10:00 across both DST transitions.
    let march = cal.between(d(2026, 3, 22), d(2026, 4, 6), &kyiv_offset_2026);
    assert_eq!(
        march.iter().map(|e| e.start).collect::<Vec<_>>(),
        [lt(2026, 3, 22, 10, 0), lt(2026, 3, 29, 10, 0), lt(2026, 4, 5, 10, 0)]
    );
    let oct = cal.between(d(2026, 10, 18), d(2026, 11, 2), &kyiv_offset_2026);
    assert_eq!(
        oct.iter().map(|e| e.start).collect::<Vec<_>>(),
        [lt(2026, 10, 18, 10, 0), lt(2026, 10, 25, 10, 0), lt(2026, 11, 1, 10, 0)]
    );

    // Viewed in fixed UTC: 08:00Z before spring -> 07:00Z in summer -> 08:00Z in autumn.
    let march_utc = cal.between(d(2026, 3, 22), d(2026, 4, 6), &utc_offset);
    assert_eq!(
        march_utc.iter().map(|e| e.start).collect::<Vec<_>>(),
        [lt(2026, 3, 22, 8, 0), lt(2026, 3, 29, 7, 0), lt(2026, 4, 5, 7, 0)]
    );
    let oct_utc = cal.between(d(2026, 10, 18), d(2026, 11, 2), &utc_offset);
    assert_eq!(
        oct_utc.iter().map(|e| e.start).collect::<Vec<_>>(),
        [lt(2026, 10, 18, 7, 0), lt(2026, 10, 25, 8, 0), lt(2026, 11, 1, 8, 0)]
    );
}

#[test]
fn spring_gap_and_autumn_overlap() {
    let ics = format!(
        "BEGIN:VCALENDAR\r\n{KYIV_VTIMEZONE}\
         BEGIN:VEVENT\r\n\
         UID:gap@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20260329T033000\r\n\
         DURATION:PT30M\r\n\
         SUMMARY:Gap\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:overlap@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20261025T033000\r\n\
         DURATION:PT30M\r\n\
         SUMMARY:Overlap\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:float-overlap@example.com\r\n\
         DTSTART:20261025T033000\r\n\
         DURATION:PT30M\r\n\
         SUMMARY:FloatOverlap\r\n\
         END:VEVENT\r\n\
         END:VCALENDAR\r\n"
    );
    let cal = parse(&ics).unwrap();

    // Spring gap 03:30 Kyiv moves forward to 04:30 Kyiv (01:30 UTC).
    let gap = cal.between(d(2026, 3, 29), d(2026, 3, 30), &utc_offset);
    assert_eq!(gap[0].start, lt(2026, 3, 29, 1, 30));
    let gap_kyiv = cal.between(d(2026, 3, 29), d(2026, 3, 30), &kyiv_offset_2026);
    assert_eq!(gap_kyiv[0].start, lt(2026, 3, 29, 4, 30));

    // Autumn overlap 03:30 takes the first occurrence (00:30 UTC, not 01:30 UTC).
    let ov_utc = cal.between(d(2026, 10, 25), d(2026, 10, 26), &utc_offset);
    assert_eq!(ov_utc.len(), 2);
    assert_eq!(ov_utc[0].title, "Overlap");
    assert_eq!(ov_utc[0].start, lt(2026, 10, 25, 0, 30));

    // Floating time with Kyiv offset also picks the first occurrence (00:30 UTC -> 03:30 Kyiv).
    let ov_kyiv = cal.between(d(2026, 10, 25), d(2026, 10, 26), &kyiv_offset_2026);
    let float_ev = ov_kyiv.iter().find(|e| e.title == "FloatOverlap").unwrap();
    assert_eq!(float_ev.start, lt(2026, 10, 25, 3, 30));
}

#[test]
fn count_and_until_rules() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:c1@example.com\r\n\
DTSTART:20260301T090000Z\r\n\
RRULE:FREQ=DAILY;COUNT=3\r\n\
SUMMARY:Count3\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:u1@example.com\r\n\
DTSTART:20260301T090000Z\r\n\
RRULE:FREQ=WEEKLY;UNTIL=20260315T090000Z\r\n\
SUMMARY:Until\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 3, 1), d(2026, 4, 1), &utc_offset);
    let count_dates: Vec<Date> = evs.iter().filter(|e| e.title == "Count3").map(|e| e.start.date).collect();
    assert_eq!(count_dates, [d(2026, 3, 1), d(2026, 3, 2), d(2026, 3, 3)]);

    let until_dates: Vec<Date> = evs.iter().filter(|e| e.title == "Until").map(|e| e.start.date).collect();
    assert_eq!(until_dates, [d(2026, 3, 1), d(2026, 3, 8), d(2026, 3, 15)]);
}

#[test]
fn monthly_ordinals_monthday_bysetpos_and_leap_year() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:m1@example.com\r\n\
DTSTART;VALUE=DATE:20260101\r\n\
RRULE:FREQ=MONTHLY;BYDAY=2TU\r\n\
SUMMARY:2TU\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:m2@example.com\r\n\
DTSTART;VALUE=DATE:20260101\r\n\
RRULE:FREQ=MONTHLY;BYDAY=-1FR\r\n\
SUMMARY:-1FR\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:m3@example.com\r\n\
DTSTART;VALUE=DATE:20260131\r\n\
RRULE:FREQ=MONTHLY;BYMONTHDAY=31\r\n\
SUMMARY:Day31\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:m4@example.com\r\n\
DTSTART;VALUE=DATE:20260131\r\n\
RRULE:FREQ=MONTHLY;BYMONTHDAY=-1\r\n\
SUMMARY:LastDay\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:m5@example.com\r\n\
DTSTART;VALUE=DATE:20260101\r\n\
RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1\r\n\
SUMMARY:LastWeekday\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:y1@example.com\r\n\
DTSTART;VALUE=DATE:20240229\r\n\
RRULE:FREQ=YEARLY\r\n\
SUMMARY:LeapDay\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 2, 1), d(2026, 7, 1), &utc_offset);
    let dates_for =
        |name: &str| -> Vec<Date> { evs.iter().filter(|e| e.title == name).map(|e| e.start.date).collect() };

    // 2TU in Jun 2026 is Jun 9; in Mar 2026 is Mar 10.
    assert!(dates_for("2TU").contains(&d(2026, 3, 10)));
    assert!(dates_for("2TU").contains(&d(2026, 6, 9)));
    // -1FR in Mar 2026 is Mar 27; in Jun 2026 is Jun 26.
    assert!(dates_for("-1FR").contains(&d(2026, 3, 27)));
    assert!(dates_for("-1FR").contains(&d(2026, 6, 26)));
    // BYMONTHDAY=31 skips Feb, Apr, Jun.
    assert_eq!(dates_for("Day31"), [d(2026, 3, 31), d(2026, 5, 31)]);
    // BYMONTHDAY=-1 hits Feb 28, Mar 31, Apr 30, May 31, Jun 30.
    assert_eq!(dates_for("LastDay"), [d(2026, 2, 28), d(2026, 3, 31), d(2026, 4, 30), d(2026, 5, 31), d(2026, 6, 30)]);
    // Last weekday of May 2026 (May 31 is Sun, May 30 is Sat -> May 29 Fri).
    assert!(dates_for("LastWeekday").contains(&d(2026, 5, 29)));
    assert!(dates_for("LastWeekday").contains(&d(2026, 3, 31)));

    // 29 February yearly skips 2025/2026/2027 and hits 2028.
    assert!(dates_for("LeapDay").is_empty());
    let leap_2028 = cal.between(d(2028, 1, 1), d(2029, 1, 1), &utc_offset);
    assert_eq!(leap_2028.iter().filter(|e| e.title == "LeapDay").count(), 1);
    assert_eq!(leap_2028.iter().find(|e| e.title == "LeapDay").unwrap().start.date, d(2028, 2, 29));
}

#[test]
fn weekly_interval2_two_byday_and_wkst() {
    // 2026-03-15 is Sunday.
    let make = |wkst: &str| {
        format!(
            "BEGIN:VCALENDAR\r\n\
             BEGIN:VEVENT\r\n\
             UID:w@example.com\r\n\
             DTSTART;VALUE=DATE:20260315\r\n\
             RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=SU,WE;WKST={wkst};COUNT=4\r\n\
             SUMMARY:W\r\n\
             END:VEVENT\r\n\
             END:VCALENDAR\r\n"
        )
    };
    let sun_start = parse(&make("SU")).unwrap().between(d(2026, 3, 1), d(2026, 4, 30), &utc_offset);
    assert_eq!(
        sun_start.iter().map(|e| e.start.date).collect::<Vec<_>>(),
        [d(2026, 3, 15), d(2026, 3, 18), d(2026, 3, 29), d(2026, 4, 1)]
    );

    let mon_start = parse(&make("MO")).unwrap().between(d(2026, 3, 1), d(2026, 4, 30), &utc_offset);
    assert_eq!(
        mon_start.iter().map(|e| e.start.date).collect::<Vec<_>>(),
        [d(2026, 3, 15), d(2026, 3, 25), d(2026, 3, 29), d(2026, 4, 8)]
    );
}

#[test]
fn exdate_rdate_and_recurrence_id_moved_and_cancelled() {
    let ics = format!(
        "BEGIN:VCALENDAR\r\n{KYIV_VTIMEZONE}\
         BEGIN:VEVENT\r\n\
         UID:series@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20260301T100000\r\n\
         DURATION:PT1H\r\n\
         RRULE:FREQ=WEEKLY;COUNT=6\r\n\
         EXDATE;TZID=Europe/Kyiv:20260308T100000\r\n\
         EXDATE;VALUE=DATE:20260322\r\n\
         RDATE;TZID=Europe/Kyiv:20260310T100000\r\n\
         SUMMARY:Series\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:series@example.com\r\n\
         RECURRENCE-ID;TZID=Europe/Kyiv:20260315T100000\r\n\
         DTSTART;TZID=Europe/Kyiv:20260410T140000\r\n\
         DURATION:PT1H\r\n\
         SUMMARY:Series Moved Out\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:series@example.com\r\n\
         RECURRENCE-ID;TZID=Europe/Kyiv:20260405T100000\r\n\
         DTSTART;TZID=Europe/Kyiv:20260320T160000\r\n\
         DURATION:PT1H\r\n\
         SUMMARY:Series Moved In\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:series@example.com\r\n\
         RECURRENCE-ID;TZID=Europe/Kyiv:20260329T100000\r\n\
         STATUS:CANCELLED\r\n\
         END:VEVENT\r\n\
         END:VCALENDAR\r\n"
    );

    let cal = parse(&ics).unwrap();
    let march = cal.between(d(2026, 3, 1), d(2026, 4, 1), &kyiv_offset_2026);
    let summary_dates: Vec<(&str, LocalTime)> = march.iter().map(|e| (e.title.as_str(), e.start)).collect();
    assert_eq!(
        summary_dates,
        [
            ("Series", lt(2026, 3, 1, 10, 0)),
            // Mar 8 excluded by EXDATE TZID.
            ("Series", lt(2026, 3, 10, 10, 0)),
            // Mar 15 moved to Apr 10 (out of March range).
            // Apr 5 moved into Mar 20 16:00.
            ("Series Moved In", lt(2026, 3, 20, 16, 0)),
            // Mar 22 excluded by EXDATE VALUE=DATE.
            // Mar 29 cancelled by RECURRENCE-ID + STATUS:CANCELLED.
        ]
    );

    let april = cal.between(d(2026, 4, 1), d(2026, 5, 1), &kyiv_offset_2026);
    assert_eq!(april.len(), 1);
    assert_eq!(april[0].title, "Series Moved Out");
    assert_eq!(april[0].start, lt(2026, 4, 10, 14, 0));
}

#[test]
fn old_daily_event_is_fast() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:old@example.com\r\n\
DTSTART:20050101T080000Z\r\n\
DURATION:PT30M\r\n\
RRULE:FREQ=DAILY\r\n\
SUMMARY:Daily Habit\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 12, 1), d(2026, 12, 10), &utc_offset);
    assert_eq!(evs.len(), 9);
    assert_eq!(evs[0].start, lt(2026, 12, 1, 8, 0));
    assert_eq!(evs[8].start, lt(2026, 12, 9, 8, 0));
}

#[test]
fn valarm_does_not_leak_and_broken_event_is_skipped() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:good@example.com\r\n\
DTSTART:20260315T120000Z\r\n\
SUMMARY:\r\n\
BEGIN:VALARM\r\n\
ACTION:DISPLAY\r\n\
SUMMARY:Alarm Title Should Not Leak\r\n\
DESCRIPTION:Alarm Desc\r\n\
DURATION:PT15M\r\n\
TRIGGER:-PT10M\r\n\
END:VALARM\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:broken-no-start@example.com\r\n\
SUMMARY:Broken\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:broken-bad-date@example.com\r\n\
DTSTART:20260230T100000Z\r\n\
SUMMARY:BadDate\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:cancelled@example.com\r\n\
DTSTART:20260315T140000Z\r\n\
STATUS:CANCELLED\r\n\
SUMMARY:Cancelled\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 3, 15), d(2026, 3, 16), &utc_offset);
    assert_eq!(evs.len(), 1);
    // Empty title stays "", VALARM DURATION did not turn zero-length event into 15m.
    assert_eq!(evs[0].title, "");
    assert_eq!(evs[0].start, lt(2026, 3, 15, 12, 0));
    assert_eq!(evs[0].end, lt(2026, 3, 15, 12, 0));
}

#[test]
fn unsupported_rrule_shows_only_dtstart() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:unsup1@example.com\r\n\
DTSTART:20260315T090000Z\r\n\
RRULE:FREQ=HOURLY\r\n\
SUMMARY:Hourly\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:unsup2@example.com\r\n\
DTSTART:20260315T100000Z\r\n\
RRULE:FREQ=YEARLY;BYYEARDAY=74\r\n\
SUMMARY:YearDay\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 3, 15), d(2026, 3, 17), &utc_offset);
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[0].start, lt(2026, 3, 15, 9, 0));
    assert_eq!(evs[1].start, lt(2026, 3, 15, 10, 0));
}

#[test]
fn garbage_and_extreme_values_never_panic() {
    assert_eq!(parse(""), Err(NotACalendar));
    assert_eq!(parse("<html>not a calendar</html>"), Err(NotACalendar));

    let extreme = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:y0@example.com\r\n\
DTSTART:00000101T000000Z\r\n\
DURATION:PT1H\r\n\
SUMMARY:Year Zero\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:y9999@example.com\r\n\
DTSTART:99991231T230000Z\r\n\
DURATION:PT2H\r\n\
SUMMARY:Year 9999\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:huge@example.com\r\n\
DTSTART:20260101T000000Z\r\n\
RRULE:FREQ=DAILY;INTERVAL=99999999999999999999999;COUNT=99999999999999999999999\r\n\
SUMMARY:Huge\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:bad-dur@example.com\r\n\
DTSTART:20260101T000000Z\r\n\
DURATION:P99999999999999999999999D\r\n\
SUMMARY:BadDur\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:utf8@example.com\r\n\
DTSTART:20260301T000000Z\r\n\
RRULE:FREQ=DAILY;BYDAY=😀\r\n\
SUMMARY:EmojiRule\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(extreme).unwrap();
    let y0 = cal.between(d(0, 1, 1), d(0, 1, 2), &utc_offset);
    assert_eq!(y0.len(), 1);
    assert_eq!(y0[0].title, "Year Zero");

    let y9999 = cal.between(d(9999, 12, 30), d(9999, 12, 31), &utc_offset);
    assert!(y9999.iter().all(|e| e.title != "BadDur"));

    let _ = cal.between(d(9999, 12, 31), Date::new(10000, 1, 1), &utc_offset);
    let _ = Date::new(0, 1, 1).plus_days(i64::MIN);
    let _ = Date::new(9999, 12, 31).plus_days(i64::MAX);
}

#[test]
fn vtimezone_after_vevent_rdate_and_unknown_tzid() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:after@example.com\r\n\
DTSTART;TZID=Test/Rdate:20260601T120000\r\n\
DURATION:PT1H\r\n\
SUMMARY:AfterZone\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:unknown@example.com\r\n\
DTSTART;TZID=NoSuch/Zone:20260601T150000\r\n\
DURATION:PT30M\r\n\
SUMMARY:UnknownZone\r\n\
END:VEVENT\r\n\
BEGIN:VTIMEZONE\r\n\
TZID:Test/Rdate\r\n\
BEGIN:STANDARD\r\n\
TZOFFSETFROM:+0100\r\n\
TZOFFSETTO:+0100\r\n\
DTSTART:20260101T000000\r\n\
END:STANDARD\r\n\
BEGIN:DAYLIGHT\r\n\
TZOFFSETFROM:+0100\r\n\
TZOFFSETTO:+0200\r\n\
DTSTART:20260401T020000\r\n\
RDATE:20260401T020000\r\n\
END:DAYLIGHT\r\n\
END:VTIMEZONE\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 6, 1), d(2026, 6, 2), &utc_offset);
    assert_eq!(evs.len(), 2);
    // Test/Rdate in June is +0200 -> 12:00 local = 10:00 UTC.
    assert_eq!(evs[0].title, "AfterZone");
    assert_eq!(evs[0].start, lt(2026, 6, 1, 10, 0));
    // Unknown TZID falls back to PC offset (0 -> 15:00).
    assert_eq!(evs[1].title, "UnknownZone");
    assert_eq!(evs[1].start, lt(2026, 6, 1, 15, 0));
}

#[test]
fn yearly_bymonthday_without_bymonth_matches_every_month() {
    let ics = "\
BEGIN:VCALENDAR\r\n\
BEGIN:VEVENT\r\n\
UID:ym1@example.com\r\n\
DTSTART;VALUE=DATE:20260115\r\n\
RRULE:FREQ=YEARLY;BYMONTHDAY=15\r\n\
SUMMARY:MidMonth\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:ym2@example.com\r\n\
DTSTART;VALUE=DATE:20260131\r\n\
RRULE:FREQ=YEARLY;BYMONTHDAY=31\r\n\
SUMMARY:Day31\r\n\
END:VEVENT\r\n\
BEGIN:VEVENT\r\n\
UID:ym3@example.com\r\n\
DTSTART;VALUE=DATE:20260213\r\n\
RRULE:FREQ=YEARLY;BYMONTHDAY=13;BYDAY=FR\r\n\
SUMMARY:Fri13\r\n\
END:VEVENT\r\n\
END:VCALENDAR\r\n";

    let cal = parse(ics).unwrap();
    let evs = cal.between(d(2026, 1, 1), d(2027, 1, 1), &utc_offset);
    let dates_for =
        |name: &str| -> Vec<Date> { evs.iter().filter(|e| e.title == name).map(|e| e.start.date).collect() };

    assert_eq!(dates_for("MidMonth"), (1..=12).map(|m| d(2026, m, 15)).collect::<Vec<_>>());
    assert_eq!(
        dates_for("Day31"),
        [
            d(2026, 1, 31),
            d(2026, 3, 31),
            d(2026, 5, 31),
            d(2026, 7, 31),
            d(2026, 8, 31),
            d(2026, 10, 31),
            d(2026, 12, 31)
        ]
    );
    assert_eq!(dates_for("Fri13"), [d(2026, 2, 13), d(2026, 3, 13), d(2026, 11, 13)]);
}

#[test]
fn between_skips_distant_events_without_changing_boundary_results() {
    let minus12 = "\
BEGIN:VTIMEZONE\r\n\
TZID:Test/Minus12\r\n\
BEGIN:STANDARD\r\n\
TZOFFSETFROM:-1200\r\n\
TZOFFSETTO:-1200\r\n\
DTSTART:19700101T000000\r\n\
END:STANDARD\r\n\
END:VTIMEZONE\r\n";
    let ics = format!(
        "BEGIN:VCALENDAR\r\n{KYIV_VTIMEZONE}{minus12}\
         BEGIN:VEVENT\r\n\
         UID:old-single@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20200501T100000\r\n\
         DTEND;TZID=Europe/Kyiv:20200501T110000\r\n\
         SUMMARY:OldSingle\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:future-single@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20270501T100000\r\n\
         DTEND;TZID=Europe/Kyiv:20270501T110000\r\n\
         SUMMARY:FutureSingle\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:too-old-edge@example.com\r\n\
         DTSTART;TZID=Test/Minus12:20261128T230000\r\n\
         DURATION:PT1H\r\n\
         SUMMARY:TooOldEdge\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:edge-before@example.com\r\n\
         DTSTART;TZID=Test/Minus12:20261129T230000\r\n\
         DURATION:PT1H\r\n\
         SUMMARY:EdgeBefore\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:old-until@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20200101T100000\r\n\
         DURATION:PT1H\r\n\
         RRULE:FREQ=DAILY;UNTIL=20220101T000000Z\r\n\
         SUMMARY:OldUntil\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:until-span@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20261120T100000\r\n\
         DURATION:P3D\r\n\
         RRULE:FREQ=DAILY;UNTIL=20261128T100000Z\r\n\
         SUMMARY:UntilSpan\r\n\
         END:VEVENT\r\n\
         BEGIN:VEVENT\r\n\
         UID:until-with-rdate@example.com\r\n\
         DTSTART;TZID=Europe/Kyiv:20200101T100000\r\n\
         DURATION:PT1H\r\n\
         RRULE:FREQ=DAILY;UNTIL=20210101T000000Z\r\n\
         RDATE;TZID=Europe/Kyiv:20261205T100000\r\n\
         SUMMARY:WithRdate\r\n\
         END:VEVENT\r\n\
         END:VCALENDAR\r\n"
    );

    let cal = parse(&ics).unwrap();
    let evs = cal.between(d(2026, 12, 1), d(2026, 12, 10), &|_| 14 * 3600);
    let titles: Vec<&str> = evs.iter().map(|e| e.title.as_str()).collect();
    assert_eq!(titles, ["UntilSpan", "EdgeBefore", "WithRdate"]);
}
