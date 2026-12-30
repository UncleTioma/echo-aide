//! The clock's month calendar.

use echo_core::{
    calendar::{month_grid, month_name, shift_month, weekday_labels},
    i18n::{self, tr, Language},
};
use echo_ui::{Rect, TextAlign, Ui};

use super::{ghost, lucide, text, BarData, Icon, Msg};

pub const SIZE: (i32, i32) = (280, 293);

/// The month on screen; zero means today's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CalendarState {
    pub year: u16,
    pub month: u16,
}

impl CalendarState {
    pub fn resolved(&self, today: (u16, u16, u16, u16)) -> (u16, u16) {
        if self.year > 0 && (1..=12).contains(&self.month) {
            (self.year, self.month)
        } else {
            (today.0.max(1970), today.1.clamp(1, 12))
        }
    }

    pub fn shift(&mut self, delta: i32, today: (u16, u16, u16, u16)) {
        let (year, month) = self.resolved(today);
        (self.year, self.month) = shift_month(year, month, delta);
    }
}

pub fn calendar_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let inner = Rect::new(r.x + 19.0, r.y + 19.0, r.w - 38.0, r.h - 38.0);
    let (today_year, today_month, today, _) = data.system.date;
    let (year, month) = data.calendar.resolved(data.system.date);

    let prev = Rect::new(inner.x, inner.y, 28.0, 28.0);
    let next = Rect::new(inner.right() - 28.0, inner.y, 28.0, 28.0);
    ghost(ui, "cal-prev", prev, tr("Previous month"), Msg::CalendarShift(-1));
    lucide::draw(ui, Icon::ChevronLeft, prev, 16.0, t.text);
    ghost(ui, "cal-next", next, tr("Next month"), Msg::CalendarShift(1));
    lucide::draw(ui, Icon::ChevronRight, next, 16.0, t.text);
    let title = format!("{} {year}", tr(month_name(month)));
    text(ui, &title, Rect::new(inner.x + 32.0, inner.y, inner.w - 64.0, 28.0), 14.0, 600, t.text, TextAlign::Center);

    let width = (inner.w - 2.0 * 6.0) / 7.0;
    let column = |i: usize| inner.x + i as f32 * (width + 2.0);
    let week_y = inner.y + 38.0;
    for (i, name) in weekday_labels(i18n::language() == Language::Uk).into_iter().enumerate() {
        text(ui, name, Rect::new(column(i), week_y, width, 24.0), 12.0, 400, t.text_dim, TextAlign::Center);
    }
    for (i, cell) in month_grid(year, month).into_iter().enumerate() {
        let rect = Rect::new(column(i % 7), week_y + 26.0 + (i / 7) as f32 * 32.0, width, 30.0);
        let is_today = !cell.outside && (year, month, cell.day) == (today_year, today_month, today);
        if is_today {
            ui.fill(rect, 8.0, t.accent_bg);
        }
        let color = if cell.outside { t.text_faint } else { t.text };
        let weight = if is_today { 600 } else { 400 };
        text(ui, &cell.day.to_string(), rect, 12.0, weight, color, TextAlign::Center);
    }
}
