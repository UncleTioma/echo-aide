//! Gregorian calendar cells, Monday first. Empty cells are zero.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarDay {
    pub day: u16,
    pub outside: bool,
}

pub fn days_in_month(year: u16, month: u16) -> u16 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    }
}

/// Monday = 0 .. Sunday = 6.
pub fn weekday_monday_first(year: u16, month: u16, day: u16) -> usize {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_since_epoch = era * 146_097 + doe - 719_468;
    // 1970-01-01 was Thursday (index 3 in Monday-first).
    (days_since_epoch + 3).rem_euclid(7) as usize
}

pub fn shift_month(year: u16, month: u16, delta: i32) -> (u16, u16) {
    let total = i32::from(year) * 12 + i32::from(month.clamp(1, 12)) - 1 + delta;
    let next_year = total.div_euclid(12).clamp(1, 9999) as u16;
    let next_month = (total.rem_euclid(12) + 1) as u16;
    (next_year, next_month)
}

pub fn month_name(month: u16) -> &'static str {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    MONTHS.get(month.saturating_sub(1) as usize).copied().unwrap_or("Calendar")
}

/// Column headings, Monday first. Not `tr` keys: "Sun" already means something else there.
pub fn weekday_labels(uk: bool) -> [&'static str; 7] {
    if uk {
        ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Нд"]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    }
}

/// Six Monday-first weeks covering `(year, month)`; leading/trailing days have `outside = true`.
pub fn month_grid(year: u16, month: u16) -> [CalendarDay; 42] {
    let mut cells = [CalendarDay { day: 0, outside: true }; 42];
    let days = days_in_month(year, month);
    if days == 0 {
        return cells;
    }
    let offset = weekday_monday_first(year, month, 1);
    let (prev_year, prev_month) = shift_month(year, month, -1);
    let prev_days = days_in_month(prev_year, prev_month);
    for (i, cell) in cells.iter_mut().enumerate() {
        if i < offset {
            *cell = CalendarDay { day: prev_days - (offset - 1 - i) as u16, outside: true };
        } else if i < offset + usize::from(days) {
            *cell = CalendarDay { day: (i - offset + 1) as u16, outside: false };
        } else {
            *cell = CalendarDay { day: (i - offset - usize::from(days) + 1) as u16, outside: true };
        }
    }
    cells
}

pub fn month_cells(year: u16, month: u16, day: u16, sunday_weekday: u16) -> [u16; 42] {
    let mut cells = [0; 42];
    if !(1..=12).contains(&month) || day == 0 || sunday_weekday > 6 {
        return cells;
    }
    let days = days_in_month(year, month);
    if day > days {
        return cells;
    }
    let first = (i32::from(sunday_weekday) + 6 - i32::from(day - 1)).rem_euclid(7) as usize;
    for d in 1..=days {
        cells[first + usize::from(d - 1)] = d;
    }
    cells
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saturday_december_26_2026() {
        let c = month_cells(2026, 12, 26, 6);
        assert_eq!(&c[..8], &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(c.iter().filter(|&&d| d > 0).count(), 31);
    }
    #[test]
    fn leap_centuries_and_invalid_dates() {
        assert!(month_cells(2000, 2, 1, 2).contains(&29));
        assert!(!month_cells(2100, 2, 1, 1).contains(&29));
        assert_eq!(month_cells(2026, 13, 1, 0), [0; 42]);
        assert_eq!(month_cells(2026, 2, 30, 0), [0; 42]);
    }

    #[test]
    fn december_2026_grid_matches_reference() {
        let g = month_grid(2026, 12);
        assert_eq!(g[0], CalendarDay { day: 30, outside: true });
        assert_eq!(g[1], CalendarDay { day: 1, outside: false });
        assert_eq!(g[31], CalendarDay { day: 31, outside: false });
        assert_eq!(g[32], CalendarDay { day: 1, outside: true });
        assert_eq!(g[41], CalendarDay { day: 10, outside: true });
        assert_eq!(weekday_monday_first(2026, 12, 26), 5);
    }

    #[test]
    fn shift_month_wraps_years() {
        assert_eq!(shift_month(2026, 12, 1), (2027, 1));
        assert_eq!(shift_month(2026, 1, -1), (2025, 12));
        assert_eq!(shift_month(2026, 6, -6), (2025, 12));
    }
}
