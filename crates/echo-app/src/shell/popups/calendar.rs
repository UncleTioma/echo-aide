//! The clock's month calendar and read-only iCal agenda.

use std::time::Duration;

use echo_brain::feeds::ical::Problem;
use echo_core::{
    bar_faces,
    calendar::{days_in_month, month_grid, month_name, shift_month, weekday_labels, weekday_monday_first},
    chat::feed::wrap_plain,
    i18n::{self, tr, tr_args, tr_in, trn, Language},
    ics::{
        self,
        compose::{self, ComposeTarget},
        Calendar, Date, Event, LocalTime,
    },
    textbox::{char_to_byte, Changed, TextBox},
};
use echo_ui::{Color, Cursor, Rect, Role, ScrollModel, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};

use super::super::calendar::{CalendarCmd, CalendarNews};
use super::{button, ghost, lucide, text, BarData, Icon, Msg};

const UNCONNECTED_SIZE: (i32, i32) = (280, 334);
const CONNECTED_SIZE: (i32, i32) = (580, 362);

const LEFT_W: f32 = 280.0;
const INSET: f32 = 19.0;
const RIGHT_INSET: f32 = 18.0;
const GOOGLE_SETTINGS_URL: &str = "https://calendar.google.com/calendar/r/settings";
const REFRESH_AFTER: Duration = Duration::from_secs(5 * 60);
const PENDING_REFRESH_AFTER: Duration = Duration::from_secs(30);
const PENDING_TTL: Duration = Duration::from_secs(30 * 60);

const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarMsg {
    Shift(i32),
    SelectDay(Date),
    Today,
    OpenConnect,
    OpenSettings,
    OpenNewEvent,
    OpenGoogle,
    Submit,
    ToggleAllDay,
    SubmitNewEvent,
    DismissPending(u64),
    Disconnect,
    Back,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Agenda,
    Connect,
    Settings,
    NewEvent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NewField {
    #[default]
    Title,
    Start,
    End,
}

#[derive(Clone, Debug, Default)]
pub struct NewEventForm {
    pub title: TextBox,
    pub start: TextBox,
    pub end: TextBox,
    pub all_day: bool,
    pub focused: Option<NewField>,
    pub request_focus: bool,
    pub end_edited: bool,
    pub start_edited: bool,
    pub today_start_min: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingEvent {
    pub id: u64,
    pub event: Event,
    pub created_at: Duration,
}

pub type EventOpener<'a> = dyn Fn(&ComposeTarget, &compose::NewEvent, i64, &dyn Fn(i64) -> i64) -> bool + 'a;

#[derive(Clone, Debug, Default)]
pub struct CalendarState {
    /// Zero means today's month.
    pub year: u16,
    pub month: u16,
    /// `None` follows today (including across midnight).
    pub selected: Option<Date>,
    pub pane: Pane,
    pub form_input: TextBox,
    pub form_error: Option<&'static str>,
    pub new_event: NewEventForm,
    pub target: ComposeTarget,
    pub pending: Vec<PendingEvent>,
    next_pending_id: u64,
    pub connected: bool,
    pub loading: bool,
    pub refreshing: bool,
    pub busy: bool,
    pub seq: u64,
    connect_seq: u64,
    pending_connect: Option<u64>,
    pub calendar: Option<Calendar>,
    pub events: Vec<Event>,
    pub events_range: Option<(Date, Date)>,
    pub day_counts: Vec<u16>,
    pub problem: Option<Problem>,
    pub updated_hhmm: Option<String>,
    pub last_fetched: Option<Duration>,
    pub scroll: ScrollModel,
    pub auto_scroll: bool,
    pub sample_name: Option<String>,
}

impl CalendarState {
    pub fn resolved(&self, today: (u16, u16, u16, u16)) -> (u16, u16) {
        if self.year > 0 && (1..=12).contains(&self.month) {
            (self.year, self.month)
        } else {
            (today.0.max(1970), today.1.clamp(1, 12))
        }
    }

    pub fn resolved_selected(&self, today: (u16, u16, u16, u16)) -> Date {
        self.selected.unwrap_or_else(|| today_date(today))
    }

    pub fn calendar_name(&self) -> &str {
        if let Some(name) = &self.sample_name {
            return name;
        }
        self.calendar.as_ref().map_or("", Calendar::name)
    }

    pub fn open(&mut self, today: (u16, u16, u16, u16)) {
        self.open_with(today, &echo_platform::timefmt::local_offset_secs);
    }

    pub fn open_with(&mut self, today: (u16, u16, u16, u16), offset: &dyn Fn(i64) -> i64) {
        if self.pane == Pane::NewEvent {
            let draft = self.resolved_selected(today);
            if self.selected.is_none() {
                self.selected = Some(draft);
            }
            if self.year == 0 || !(1..=12).contains(&self.month) {
                self.year = draft.year;
                self.month = draft.month;
            }
            self.new_event.request_focus = self.new_event.focused.is_some();
            self.busy = false;
            self.ensure_events(today, offset);
            return;
        }
        self.year = 0;
        self.month = 0;
        self.selected = None;
        self.pane = Pane::Agenda;
        self.form_input = TextBox::new();
        self.new_event = NewEventForm::default();
        self.form_error = None;
        self.busy = false;
        self.scroll = ScrollModel::default();
        self.auto_scroll = true;
        self.ensure_events(today, offset);
    }

    pub fn needs_refresh(&self, now: Duration) -> bool {
        let after = if self.pending.is_empty() { REFRESH_AFTER } else { PENDING_REFRESH_AFTER };
        self.connected
            && !self.loading
            && !self.refreshing
            && !self.busy
            && self.last_fetched.is_none_or(|at| now.saturating_sub(at) >= after)
    }

    pub fn woke(&mut self) {
        self.last_fetched = None;
    }

    pub fn sync_date(&mut self, today: (u16, u16, u16, u16)) {
        self.ensure_events(today, &echo_platform::timefmt::local_offset_secs);
    }

    pub fn shift(&mut self, delta: i32, today: (u16, u16, u16, u16)) {
        self.shift_with(delta, today, &echo_platform::timefmt::local_offset_secs);
    }

    pub fn shift_with(&mut self, delta: i32, today: (u16, u16, u16, u16), offset: &dyn Fn(i64) -> i64) {
        let (year, month) = self.resolved(today);
        (self.year, self.month) = shift_month(year, month, delta);
        self.ensure_events(today, offset);
    }

    pub fn select_day(&mut self, day: Date, today: (u16, u16, u16, u16)) {
        self.select_day_with(day, today, &echo_platform::timefmt::local_offset_secs);
    }

    pub fn select_day_with(&mut self, day: Date, today: (u16, u16, u16, u16), offset: &dyn Fn(i64) -> i64) {
        let t = today_date(today);
        self.selected = if self.pane == Pane::NewEvent || day != t { Some(day) } else { None };
        let (shown_y, shown_m) = self.resolved(today);
        if (day.year, day.month) != (shown_y, shown_m) {
            self.year = day.year;
            self.month = day.month;
        }
        self.scroll = ScrollModel::default();
        self.auto_scroll = day == t;
        self.sync_new_event_date_defaults(today);
        self.ensure_events(today, offset);
    }

    pub fn go_today(&mut self, today: (u16, u16, u16, u16)) {
        self.go_today_with(today, &echo_platform::timefmt::local_offset_secs);
    }

    pub fn go_today_with(&mut self, today: (u16, u16, u16, u16), offset: &dyn Fn(i64) -> i64) {
        let t = today_date(today);
        if self.pane == Pane::NewEvent {
            self.year = t.year;
            self.month = t.month;
            self.selected = Some(t);
        } else {
            self.year = 0;
            self.month = 0;
            self.selected = None;
        }
        self.scroll = ScrollModel::default();
        self.auto_scroll = true;
        self.sync_new_event_date_defaults(today);
        self.ensure_events(today, offset);
    }

    fn sync_new_event_date_defaults(&mut self, today: (u16, u16, u16, u16)) {
        if self.pane != Pane::NewEvent {
            return;
        }
        self.form_error = None;
        if !self.new_event.start_edited {
            let chosen = self.resolved_selected(today);
            let start_min = if chosen == today_date(today) { self.new_event.today_start_min } else { 9 * 60 };
            self.new_event.start = TextBox::from_text(&fmt_time(start_min));
            if !self.new_event.end_edited {
                self.new_event.end = TextBox::from_text(&fmt_time((start_min + 60) % 1440));
            }
        }
    }

    pub fn open_connect(&mut self) {
        self.pane = Pane::Connect;
        self.form_input = TextBox::new();
        self.new_event = NewEventForm::default();
        self.form_error = None;
        self.busy = false;
    }

    pub fn open_settings(&mut self) {
        self.pane = Pane::Settings;
        self.form_error = None;
    }

    pub fn open_new_event(&mut self, today: (u16, u16, u16, u16), clock: &str) {
        let today_d = today_date(today);
        let today_start_min = next_full_hour(clock);
        let chosen = self.resolved_selected(today);
        let start_min = if chosen == today_d { today_start_min } else { 9 * 60 };
        let end_min = (start_min + 60) % 1440;
        self.selected = Some(chosen);
        self.year = chosen.year;
        self.month = chosen.month;
        self.pane = Pane::NewEvent;
        self.form_error = None;
        self.new_event = NewEventForm {
            title: TextBox::new(),
            start: TextBox::from_text(&fmt_time(start_min)),
            end: TextBox::from_text(&fmt_time(end_min)),
            all_day: false,
            focused: Some(NewField::Title),
            request_focus: true,
            end_edited: false,
            start_edited: false,
            today_start_min,
        };
    }

    pub fn toggle_all_day(&mut self) {
        self.new_event.all_day = !self.new_event.all_day;
        self.form_error = None;
        if self.new_event.all_day && matches!(self.new_event.focused, Some(NewField::Start | NewField::End)) {
            self.new_event.focused = None;
        }
    }

    pub fn dismiss_pending(&mut self, id: u64) {
        self.pending.retain(|p| p.id != id);
    }

    pub fn add_sample_pending(&mut self, title: &str, start: LocalTime, end: LocalTime, all_day: bool) {
        self.next_pending_id = self.next_pending_id.wrapping_add(1);
        self.pending.push(PendingEvent {
            id: self.next_pending_id,
            event: Event { title: title.to_string(), location: String::new(), all_day, start, end },
            created_at: Duration::ZERO,
        });
    }

    pub(super) fn edit_key_with(&mut self, apply: impl FnOnce(&mut TextBox) -> bool) -> bool {
        let Some(field) = self.new_event.focused else {
            return false;
        };
        let tb = match field {
            NewField::Title => &mut self.new_event.title,
            NewField::Start => &mut self.new_event.start,
            NewField::End => &mut self.new_event.end,
        };
        if apply(tb) {
            self.on_new_event_field_changed(field);
            true
        } else {
            false
        }
    }

    pub(super) fn on_new_event_field_changed(&mut self, field: NewField) {
        self.form_error = None;
        match field {
            NewField::Title => {}
            NewField::Start => {
                self.new_event.start_edited = true;
                if !self.new_event.end_edited {
                    if let Some(start_min) = compose::parse_time(self.new_event.start.text()) {
                        let end_min = (start_min + 60) % 1440;
                        self.new_event.end = TextBox::from_text(&fmt_time(end_min));
                    }
                }
            }
            NewField::End => {
                self.new_event.end_edited = true;
            }
        }
    }

    pub fn submit_new_event(&mut self, today: (u16, u16, u16, u16), now: Duration, now_unix: i64) -> bool {
        self.submit_new_event_with(today, now, now_unix, &echo_platform::timefmt::local_offset_secs, &launch_composed)
    }

    pub fn submit_new_event_with(
        &mut self,
        today: (u16, u16, u16, u16),
        now: Duration,
        now_unix: i64,
        offset: &dyn Fn(i64) -> i64,
        opener: &EventOpener<'_>,
    ) -> bool {
        let title = self.new_event.title.text().trim();
        if title.is_empty() {
            self.form_error = Some("Enter a title");
            return false;
        }
        let chosen = self.resolved_selected(today);
        let (start_minute, end_minute) = if self.new_event.all_day {
            (0, 0)
        } else {
            let Some(s) = compose::parse_time(self.new_event.start.text()) else {
                self.form_error = Some("Invalid start time");
                return false;
            };
            let Some(e) = compose::parse_time(self.new_event.end.text()) else {
                self.form_error = Some("Invalid end time");
                return false;
            };
            if s == e {
                self.form_error = Some("End time must differ from start");
                return false;
            }
            (s, e)
        };
        let spec = compose::NewEvent {
            title: title.to_string(),
            date: chosen,
            all_day: self.new_event.all_day,
            start_minute,
            end_minute,
        };
        if !opener(&self.target, &spec, now_unix, offset) {
            self.form_error = Some("Could not open the calendar");
            return false;
        }
        let end_date = spec.end_date();
        let event = Event {
            title: spec.title,
            location: String::new(),
            all_day: spec.all_day,
            start: LocalTime { date: chosen, minute: start_minute },
            end: LocalTime { date: end_date, minute: end_minute },
        };
        self.next_pending_id = self.next_pending_id.wrapping_add(1);
        self.pending.push(PendingEvent { id: self.next_pending_id, event, created_at: now });
        self.back();
        true
    }

    pub fn back(&mut self) {
        self.pane = Pane::Agenda;
        self.form_input = TextBox::new();
        self.new_event = NewEventForm::default();
        self.form_error = None;
        self.busy = false;
    }

    pub fn submit(&mut self) -> Option<CalendarCmd> {
        if self.busy {
            return None;
        }
        let Some(address) = ics::address(self.form_input.text()) else {
            self.form_error = Some("This is not a calendar link");
            return None;
        };
        self.connect_seq = self.connect_seq.wrapping_add(1);
        self.pending_connect = Some(self.connect_seq);
        self.busy = true;
        self.form_error = None;
        Some(CalendarCmd::Connect { seq: self.connect_seq, address })
    }

    pub fn disconnect(&mut self) -> CalendarCmd {
        self.seq = self.seq.wrapping_add(1);
        self.connect_seq = self.connect_seq.wrapping_add(1);
        self.pending_connect = None;
        self.connected = false;
        self.loading = false;
        self.refreshing = false;
        self.busy = false;
        self.calendar = None;
        self.sample_name = None;
        self.events.clear();
        self.events_range = None;
        self.day_counts = vec![0; 42];
        self.problem = None;
        self.updated_hhmm = None;
        self.last_fetched = None;
        self.pane = Pane::Agenda;
        self.form_input = TextBox::new();
        self.new_event = NewEventForm::default();
        self.target = ComposeTarget::IcsFile;
        self.pending.clear();
        self.form_error = None;
        self.scroll = ScrollModel::default();
        self.auto_scroll = false;
        CalendarCmd::Disconnect { seq: self.seq }
    }

    pub fn apply_news(&mut self, news: CalendarNews, today: (u16, u16, u16, u16), now: Duration, hhmm: &str) -> bool {
        self.apply_news_with(news, today, now, hhmm, &echo_platform::timefmt::local_offset_secs)
    }

    pub fn apply_news_with(
        &mut self,
        news: CalendarNews,
        today: (u16, u16, u16, u16),
        now: Duration,
        hhmm: &str,
        offset: &dyn Fn(i64) -> i64,
    ) -> bool {
        match news {
            CalendarNews::SavedAddress { seq, target } if seq == self.seq => {
                self.connected = true;
                self.target = target;
                if self.calendar.is_none() {
                    self.loading = true;
                }
                true
            }
            CalendarNews::NoSavedAddress { seq } if seq == self.seq => {
                self.loading = false;
                true
            }
            CalendarNews::Connected { seq, calendar, target } if self.pending_connect == Some(seq) => {
                self.seq = self.seq.wrapping_add(1);
                self.pending_connect = None;
                self.busy = false;
                self.refreshing = false;
                self.loading = false;
                self.connected = true;
                self.target = target;
                self.problem = None;
                self.form_error = None;
                self.form_input = TextBox::new();
                self.new_event = NewEventForm::default();
                self.pane = Pane::Agenda;
                self.reconcile_pending(&calendar, now, offset);
                self.calendar = Some(calendar);
                self.sample_name = None;
                self.events_range = None;
                self.last_fetched = Some(now);
                self.updated_hhmm = Some(hhmm.to_string());
                self.scroll = ScrollModel::default();
                self.auto_scroll = self.resolved_selected(today) == today_date(today);
                self.ensure_events(today, offset);
                true
            }
            CalendarNews::ConnectFailed { seq, problem } if self.pending_connect == Some(seq) => {
                self.pending_connect = None;
                if self.busy {
                    self.busy = false;
                    self.form_error = connect_error(problem);
                    true
                } else {
                    false
                }
            }
            CalendarNews::SaveFailed { seq } if self.pending_connect == Some(seq) => {
                self.pending_connect = None;
                if self.busy {
                    self.busy = false;
                    self.form_error = Some("Could not save the link");
                    true
                } else {
                    false
                }
            }
            CalendarNews::Refreshed { seq, result } if seq == self.seq && self.connected => {
                self.loading = false;
                self.refreshing = false;
                match result {
                    Ok(calendar) => {
                        let had_data = self.calendar.is_some() || self.sample_name.is_some();
                        self.reconcile_pending(&calendar, now, offset);
                        self.calendar = Some(calendar);
                        self.sample_name = None;
                        self.problem = None;
                        self.events_range = None;
                        self.last_fetched = Some(now);
                        self.updated_hhmm = Some(hhmm.to_string());
                        self.ensure_events(today, offset);
                        if !had_data && self.resolved_selected(today) == today_date(today) {
                            self.auto_scroll = true;
                        }
                    }
                    Err(Problem::Cancelled) => {}
                    Err(problem) => {
                        self.problem = Some(problem);
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn reconcile_pending(&mut self, calendar: &Calendar, now: Duration, offset: &dyn Fn(i64) -> i64) {
        if self.pending.is_empty() {
            return;
        }
        self.pending.retain(|p| {
            if now.saturating_sub(p.created_at) > PENDING_TTL {
                return false;
            }
            let day = p.event.start.date;
            let day_events = calendar.between(day, day.plus_days(1), offset);
            !day_events.iter().any(|ev| pending_matches(p, ev))
        });
    }

    pub fn pending_on(&self, day: Date) -> Vec<&PendingEvent> {
        self.pending.iter().filter(|p| p.event.on(day)).collect()
    }

    pub fn ensure_events(&mut self, today: (u16, u16, u16, u16), offset: &dyn Fn(i64) -> i64) {
        let (year, month) = self.resolved(today);
        let range = grid_range(year, month);
        if self.events_range == Some(range) {
            return;
        }
        if let Some(cal) = &self.calendar {
            self.events = cal.between(range.0, range.1, offset);
            self.events_range = Some(range);
            self.recount_days(range.0);
        }
    }

    pub fn set_sample(&mut self, name: &str, events: Vec<Event>, today: (u16, u16, u16, u16)) {
        let (year, month) = self.resolved(today);
        let range = grid_range(year, month);
        self.connected = true;
        self.loading = false;
        self.sample_name = Some(name.to_string());
        self.events = events;
        self.events_range = Some(range);
        self.scroll = ScrollModel::default();
        self.auto_scroll = self.resolved_selected(today) == today_date(today);
        self.recount_days(range.0);
    }

    fn recount_days(&mut self, from: Date) {
        let mut counts = vec![0u16; 42];
        for (i, c) in counts.iter_mut().enumerate() {
            let day = from.plus_days(i as i64);
            *c = self.events.iter().filter(|e| e.on(day)).count().min(u16::MAX as usize) as u16;
        }
        self.day_counts = counts;
    }

    pub fn day_count(&self, cell_index: usize, day: Date) -> usize {
        if self.events_range.is_some() {
            usize::from(self.day_counts.get(cell_index).copied().unwrap_or(0))
        } else {
            self.events.iter().filter(|e| e.on(day)).count()
        }
    }

    pub fn events_on(&self, day: Date) -> Vec<&Event> {
        let mut list: Vec<&Event> = self.events.iter().filter(|e| e.on(day)).collect();
        list.sort_by(|a, b| {
            let a_all = is_all_day_for(a, day);
            let b_all = is_all_day_for(b, day);
            b_all.cmp(&a_all).then_with(|| a.start.cmp(&b.start)).then_with(|| a.title.cmp(&b.title))
        });
        list
    }
}

pub fn size(cal: &CalendarState) -> (i32, i32) {
    if cal.connected || cal.pane != Pane::Agenda {
        CONNECTED_SIZE
    } else {
        UNCONNECTED_SIZE
    }
}

pub(super) fn escape(cal: &mut CalendarState) -> bool {
    if matches!(cal.pane, Pane::Agenda | Pane::NewEvent) {
        return false;
    }
    cal.back();
    true
}

pub(super) fn typed(cal: &mut CalendarState, text: &str) -> bool {
    match cal.pane {
        Pane::Connect if !cal.busy => {
            let changed = cal.form_input.insert(text) == Changed::Text;
            if changed {
                cal.form_error = None;
            }
            changed
        }
        Pane::NewEvent => cal.edit_key_with(|tb| tb.insert(text) == Changed::Text),
        _ => false,
    }
}

pub fn launch_google_calendar() {
    echo_platform::system_widgets::launch(GOOGLE_SETTINGS_URL);
}

fn launch_composed(
    target: &ComposeTarget,
    event: &compose::NewEvent,
    now_unix: i64,
    offset: &dyn Fn(i64) -> i64,
) -> bool {
    match target {
        ComposeTarget::IcsFile => {
            let path = std::env::temp_dir().join("echo-aide-event.ics");
            if !echo_platform::quiet::quiet() {
                let body = compose::compose_ics(event, now_unix, offset);
                if std::fs::write(&path, body.as_bytes()).is_err() {
                    return false;
                }
            }
            echo_platform::system_widgets::launch(&path.to_string_lossy())
        }
        _ => {
            let Some(url) = compose::compose_url(target, event, offset) else {
                return false;
            };
            echo_platform::system_widgets::launch(&url)
        }
    }
}

pub fn calendar_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let mut scroll = data.calendar.scroll;
    let mut auto_scroll = data.calendar.auto_scroll;
    let mut focus_update = None;
    let _ = paint_panel(ui, data, &mut scroll, &mut auto_scroll, &mut focus_update, r);
}

pub fn calendar_panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) -> bool {
    let mut scroll = data.calendar.scroll;
    let mut auto_scroll = data.calendar.auto_scroll;
    let mut focus_update = None;
    let again = paint_panel(ui, data, &mut scroll, &mut auto_scroll, &mut focus_update, r);
    data.calendar.scroll = scroll;
    data.calendar.auto_scroll = auto_scroll;
    if data.calendar.pane == Pane::NewEvent {
        if data.calendar.new_event.request_focus {
            data.calendar.new_event.request_focus = false;
            return true;
        }
        if let Some(focused) = focus_update {
            data.calendar.new_event.focused = focused;
        }
    }
    again
}

fn paint_panel(
    ui: &mut Ui<Msg>,
    data: &BarData,
    scroll: &mut ScrollModel,
    auto_scroll: &mut bool,
    focus_update: &mut Option<Option<NewField>>,
    r: Rect,
) -> bool {
    let two_pane = data.calendar.connected || data.calendar.pane != Pane::Agenda;
    let left_rect = Rect::new(r.x, r.y, if two_pane { LEFT_W } else { r.w }, r.h);
    draw_grid(ui, data, left_rect, two_pane);

    if !two_pane {
        draw_unconnected_footer(ui, left_rect);
        return false;
    }

    let t = ui.theme();
    ui.fill(Rect::new(r.x + LEFT_W, r.y + 16.0, 1.0, r.h - 32.0), 0.0, t.line);

    let right = Rect::new(
        r.x + LEFT_W + 1.0 + RIGHT_INSET,
        r.y + INSET,
        r.w - LEFT_W - 1.0 - RIGHT_INSET - INSET,
        r.h - 2.0 * INSET,
    );
    match data.calendar.pane {
        Pane::Agenda => {
            draw_agenda(ui, data, scroll, auto_scroll, right);
            false
        }
        Pane::Connect => {
            draw_connect(ui, &data.calendar, right);
            false
        }
        Pane::Settings => {
            draw_settings(ui, &data.calendar, right);
            false
        }
        Pane::NewEvent => {
            let hits = draw_new_event(ui, &data.calendar, data.system.date, right);
            if hits.title_focused {
                *focus_update = Some(Some(NewField::Title));
            } else if hits.start_focused {
                *focus_update = Some(Some(NewField::Start));
            } else if hits.end_focused {
                *focus_update = Some(Some(NewField::End));
            } else if ui.interaction().focus().is_some() {
                *focus_update = Some(None);
            }
            false
        }
    }
}

fn draw_grid(ui: &mut Ui<Msg>, data: &BarData, r: Rect, two_pane: bool) {
    let t = ui.theme();
    let cal = &data.calendar;
    let inner = Rect::new(r.x + INSET, r.y + INSET, r.w - 2.0 * INSET, r.h - 2.0 * INSET);
    let today = data.system.date;
    let today_d = today_date(today);
    let selected_d = cal.resolved_selected(today);
    let (year, month) = cal.resolved(today);

    let prev = Rect::new(inner.x, inner.y, 28.0, 28.0);
    let next = Rect::new(inner.right() - 28.0, inner.y, 28.0, 28.0);
    ghost(ui, "cal-prev", prev, tr("Previous month"), Msg::Calendar(CalendarMsg::Shift(-1)));
    lucide::draw(ui, Icon::ChevronLeft, prev, 16.0, t.text);
    ghost(ui, "cal-next", next, tr("Next month"), Msg::Calendar(CalendarMsg::Shift(1)));
    lucide::draw(ui, Icon::ChevronRight, next, 16.0, t.text);

    let title = format!("{} {year}", tr(month_name(month)));
    let title_r = Rect::new(inner.x + 32.0, inner.y, inner.w - 64.0, 28.0);
    if (year, month) != (today_d.year, today_d.month) {
        let today_name = format!("{title}, {}", tr("Today"));
        ghost(ui, "cal-today", title_r, &today_name, Msg::Calendar(CalendarMsg::Today));
    }
    text(ui, &title, title_r, 14.0, 600, t.text, TextAlign::Center);

    let width = (inner.w - 2.0 * 6.0) / 7.0;
    let column = |i: usize| inner.x + i as f32 * (width + 2.0);
    let week_y = inner.y + 38.0;
    let uk = i18n::language() == Language::Uk;
    for (i, name) in weekday_labels(uk).into_iter().enumerate() {
        text(ui, name, Rect::new(column(i), week_y, width, 24.0), 12.0, 400, t.text_dim, TextAlign::Center);
    }

    let row_h = if two_pane { 40.0 } else { 30.0 };
    let row_step = if two_pane { 44.0 } else { 32.0 };
    let grid_y = week_y + 26.0;
    let start = grid_start(year, month);
    for (i, cell) in month_grid(year, month).into_iter().enumerate() {
        let date = start.plus_days(i as i64);
        let rect = Rect::new(column(i % 7), grid_y + (i / 7) as f32 * row_step, width, row_h);
        let is_today = date == today_d;
        let is_selected = (cal.connected || cal.pane == Pane::NewEvent) && date == selected_d;
        let count = if cal.connected { cal.day_count(i, date) } else { 0 };
        let date_str = format_day_month(date.month, date.day, uk);
        let name = if cal.connected && count > 0 {
            format!("{date_str}, {}", trn(count as u64, "{n} event", "{n} events"))
        } else {
            date_str
        };

        ui.with_id(&("day", i), |ui| {
            let id = ui.make_id("cell");
            let spec = Spec::clickable(Role::Button, &name, Msg::Calendar(CalendarMsg::SelectDay(date)));
            let resp = ui.widget(id, rect, spec);
            if is_today {
                ui.fill(rect, 8.0, t.accent_bg);
            } else if resp.hovered || resp.pressed {
                ui.fill(rect, 8.0, t.hover);
            }
            if is_selected {
                ui.stroke(rect, 8.0, 1.5, t.accent);
            }
            if resp.focus_visible {
                ui.stroke(rect.inflate(1.5), 9.5, 2.0, t.accent);
            }
            let num_r = if two_pane { Rect::new(rect.x, rect.y + 6.0, rect.w, 20.0) } else { rect };
            let color = if cell.outside { t.text_faint } else { t.text };
            let weight = if is_today || is_selected { 600 } else { 400 };
            text(ui, &cell.day.to_string(), num_r, 12.0, weight, color, TextAlign::Center);

            if two_pane && count > 0 {
                let dots = count.min(3);
                let dot_sz = 3.5;
                let gap = 2.5;
                let total_w = dots as f32 * dot_sz + (dots - 1) as f32 * gap;
                let x0 = rect.x + (rect.w - total_w) / 2.0;
                let y0 = rect.y + 30.0;
                let dot_color = if cell.outside || date < today_d { t.accent.mul_alpha(0.45) } else { t.accent };
                for d in 0..dots {
                    let dot_r = Rect::new(x0 + d as f32 * (dot_sz + gap), y0, dot_sz, dot_sz);
                    ui.fill(dot_r, dot_sz / 2.0, dot_color);
                }
            }
        });
    }
}

fn draw_unconnected_footer(ui: &mut Ui<Msg>, r: Rect) {
    let t = ui.theme();
    let inner_x = r.x + INSET;
    let inner_w = r.w - 2.0 * INSET;
    let line_y = r.y + INSET + 38.0 + 26.0 + 5.0 * 32.0 + 30.0 + 8.0;
    ui.fill(Rect::new(inner_x, line_y, inner_w, 1.0), 0.0, t.line);

    let btn = Rect::new(inner_x, line_y + 8.0, inner_w, 30.0);
    let label = tr("Connect a calendar");
    let hovered = ghost(ui, "cal-connect-open", btn, label, Msg::Calendar(CalendarMsg::OpenConnect));
    let style = TextStyle::new(12.0, 400);
    let tw = ui.measure(label, &style).x;
    let total_w = (14.0 + 6.0 + tw).min(btn.w - 8.0);
    let sx = btn.x + (btn.w - total_w) / 2.0;
    let ink = if hovered { t.text } else { t.text_dim };
    lucide::draw(ui, Icon::Calendar, Rect::new(sx, btn.y, 14.0, btn.h), 14.0, ink);
    text(ui, label, Rect::new(sx + 20.0, btn.y, (total_w - 20.0).max(0.0), btn.h), 12.0, 400, ink, TextAlign::Start);
    if hovered {
        crate::shell::feature_marks::mark(&["popup:calendar.connect"]);
    } else if let Some(tone) = crate::shell::feature_marks::tone("popup:calendar.connect") {
        crate::shell::feature_marks::dot(ui, btn.right() - 12.0, btn.center().y, tone);
    }
}

fn draw_agenda(ui: &mut Ui<Msg>, data: &BarData, scroll: &mut ScrollModel, auto_scroll: &mut bool, r: Rect) {
    let t = ui.theme();
    let cal = &data.calendar;
    let today = data.system.date;
    let today_d = today_date(today);
    let chosen = cal.resolved_selected(today);
    let uk = i18n::language() == Language::Uk;

    let head = Rect::new(r.x, r.y, r.w, 28.0);
    let gear = Rect::new(head.right() - 28.0, head.y, 28.0, 28.0);
    let hovered = ghost(ui, "cal-settings", gear, tr("Calendar settings"), Msg::Calendar(CalendarMsg::OpenSettings));
    lucide::draw(ui, Icon::Sliders, gear, 15.0, if hovered { t.text } else { t.text_dim });

    let right_limit = if cal.connected {
        let add = Rect::new(gear.x - 30.0, head.y, 28.0, 28.0);
        let hovered = ghost(ui, "cal-new", add, tr("Add event"), Msg::Calendar(CalendarMsg::OpenNewEvent));
        lucide::draw(ui, Icon::Plus, add, 15.0, if hovered { t.text } else { t.text_dim });
        if hovered {
            crate::shell::feature_marks::mark(&["popup:calendar.new_event"]);
        } else if let Some(tone) = crate::shell::feature_marks::tone("popup:calendar.new_event") {
            crate::shell::feature_marks::dot(ui, add.right() - 5.0, add.y + 5.0, tone);
        }
        add.x
    } else {
        gear.x
    };

    let weekday = weekday_monday_first(chosen.year, chosen.month, chosen.day);
    let title = format!("{}, {}", tr(WEEKDAYS[weekday]), format_day_month(chosen.month, chosen.day, uk));
    let title_style = TextStyle::new(14.0, 600);
    let avail = (right_limit - head.x - 6.0).max(0.0);
    if chosen == today_d {
        let badge_txt = tr("Today");
        let badge_style = TextStyle::new(11.0, 600);
        let badge_w = ui.measure(badge_txt, &badge_style).x.ceil() + 12.0;
        let max_title_w = (avail - badge_w - 8.0).max(0.0);
        let title_w = ui.measure(&title, &title_style).x.ceil().min(max_title_w);
        text(ui, &title, Rect::new(head.x, head.y, title_w + 1.0, head.h), 14.0, 600, t.text, TextAlign::Start);
        let badge_r = Rect::new(head.x + title_w + 8.0, head.y + 4.0, badge_w, 20.0);
        ui.fill(badge_r, 6.0, t.accent_bg);
        text(ui, badge_txt, badge_r, 11.0, 600, t.accent, TextAlign::Center);
    } else {
        text(ui, &title, Rect::new(head.x, head.y, avail, head.h), 14.0, 600, t.text, TextAlign::Start);
    }

    let has_memory = cal.calendar.is_some() || cal.sample_name.is_some();
    let offline_footer = has_memory && matches!(cal.problem, Some(Problem::Offline | Problem::NotACalendar));
    let footer_h = if offline_footer { 22.0 } else { 0.0 };
    let body = Rect::new(r.x, r.y + 38.0, r.w, (r.h - 38.0 - footer_h).max(0.0));

    if offline_footer {
        let line = match &cal.updated_hhmm {
            Some(hhmm) => tr_args("Offline, updated {time}", &[("time", hhmm)]),
            None => tr("No connection").to_string(),
        };
        let foot_r = Rect::new(r.x, r.bottom() - 16.0, r.w, 16.0);
        let id = ui.make_id("cal-offline");
        ui.a11y_text(id, Role::Text, &line, foot_r);
        text(ui, &line, foot_r, 11.0, 400, t.text_faint, TextAlign::Start);
    }

    if cal.problem == Some(Problem::Refused) {
        draw_link_problem(ui, body, tr("The calendar link no longer works"));
        return;
    }
    if !has_memory && cal.problem == Some(Problem::NotACalendar) {
        draw_link_problem(ui, body, tr("No calendar at this link"));
        return;
    }
    if cal.loading && !has_memory {
        let msg = tr("Loading…");
        let id = ui.make_id("cal-loading");
        ui.a11y_text(id, Role::Text, msg, body);
        text(ui, msg, body, 13.0, 400, t.text_dim, TextAlign::Center);
        return;
    }

    let events = cal.events_on(chosen);
    let pending = cal.pending_on(chosen);
    if events.is_empty() && pending.is_empty() {
        if has_memory {
            *auto_scroll = false;
        }
        let (icon, msg) = if !has_memory && cal.problem == Some(Problem::Offline) {
            (Icon::WifiOff, tr("No connection"))
        } else {
            (Icon::Calendar, tr("No events"))
        };
        draw_empty_agenda(ui, body, icon, msg);
        return;
    }

    enum AgendaRow<'a> {
        Event(&'a Event),
        Pending(&'a PendingEvent),
    }

    impl AgendaRow<'_> {
        fn event(&self) -> &Event {
            match self {
                Self::Event(e) => e,
                Self::Pending(p) => &p.event,
            }
        }

        fn is_pending(&self) -> bool {
            matches!(self, Self::Pending(_))
        }
    }

    let mut rows: Vec<AgendaRow<'_>> =
        events.into_iter().map(AgendaRow::Event).chain(pending.into_iter().map(AgendaRow::Pending)).collect();
    rows.sort_by(|a, b| {
        let ae = a.event();
        let be = b.event();
        let a_all = is_all_day_for(ae, chosen);
        let b_all = is_all_day_for(be, chosen);
        b_all
            .cmp(&a_all)
            .then_with(|| ae.start.cmp(&be.start))
            .then_with(|| a.is_pending().cmp(&b.is_pending()))
            .then_with(|| ae.title.cmp(&be.title))
    });

    const ROW_H: f32 = 48.0;
    const ROW_GAP: f32 = 6.0;
    let content_h = rows.len() as f32 * ROW_H + rows.len().saturating_sub(1) as f32 * ROW_GAP;
    let scrolls = content_h > body.h;
    let row_w = body.w - if scrolls { 10.0 } else { 0.0 };
    let view_id = ui.make_id("cal-agenda-scroll");
    scroll.set_extent(content_h, body.h);
    let now = now_local_time(today, &data.clock);
    if *auto_scroll {
        *auto_scroll = false;
        if chosen == today_d {
            let row_events: Vec<&Event> = rows.iter().map(AgendaRow::event).collect();
            let target = match agenda_target(&row_events, now) {
                AgendaTarget::Row(row) => row as f32 * (ROW_H + ROW_GAP),
                AgendaTarget::End => scroll.max(),
            };
            scroll.scroll_to(target);
        }
    }
    ui.scroll_events(view_id, body, scroll, false);
    let mut spec = Spec::new(Role::Pane, tr("Calendar"));
    spec.scroll = true;
    spec.draggable = scroll.thumb(body).is_some();
    ui.widget(view_id, body, spec);

    let offset = scroll.offset();
    ui.clip(body, 0.0, |ui| {
        for (i, row) in rows.iter().enumerate() {
            let row_r = Rect::new(body.x, body.y - offset + i as f32 * (ROW_H + ROW_GAP), row_w, ROW_H);
            if row_r.bottom() < body.y || row_r.y > body.bottom() {
                continue;
            }
            match row {
                AgendaRow::Event(ev) => {
                    ui.with_id(&("ev", i), |ui| {
                        draw_event_row(ui, ev, chosen, now, row_r);
                    });
                }
                AgendaRow::Pending(p) => {
                    ui.with_id(&("pend", p.id), |ui| {
                        draw_pending_row(ui, p, chosen, row_r);
                    });
                }
            }
        }
    });
    ui.scroll_thumb(view_id, body, scroll);
}

fn draw_pending_row(ui: &mut Ui<Msg>, p: &PendingEvent, day: Date, row_r: Rect) {
    let t = ui.theme();
    let ev = &p.event;
    let title = if ev.title.trim().is_empty() { tr("(No title)") } else { ev.title.trim() };
    let time_str = event_time_label(ev, day);
    let waiting = tr("Waiting for the calendar");
    let sub = format!("{time_str} · {waiting}");

    let a11y = format!("{title}, {sub}");
    let id = ui.make_id("pending");
    ui.a11y_text(id, Role::ListItem, &a11y, row_r);

    let close_r = Rect::new(row_r.right() - 28.0, row_r.y + 13.0, 22.0, 22.0);
    let hovered = ghost(ui, "dismiss", close_r, tr("Dismiss"), Msg::Calendar(CalendarMsg::DismissPending(p.id)));

    ui.opacity(0.65, |ui| {
        ui.fill(row_r, 8.0, t.fill);
        ui.fill(Rect::new(row_r.x + 6.0, row_r.y + 7.0, 3.0, row_r.h - 14.0), 1.5, t.accent.mul_alpha(0.6));
        let tx = row_r.x + 16.0;
        let tw = (close_r.x - 6.0 - tx).max(0.0);
        text(ui, title, Rect::new(tx, row_r.y + 6.0, tw, 18.0), 13.0, 600, t.text_dim, TextAlign::Start);
        text(ui, &sub, Rect::new(tx, row_r.y + 26.0, tw, 16.0), 11.0, 400, t.text_faint, TextAlign::Start);
    });
    lucide::draw(ui, Icon::X, close_r, 12.0, if hovered { t.text } else { t.text_dim });
}

fn draw_event_row(ui: &mut Ui<Msg>, ev: &Event, day: Date, now: LocalTime, row_r: Rect) {
    let t = ui.theme();
    let all_day = is_all_day_for(ev, day);
    let running = !ev.all_day && ev.running(now);
    let over = if ev.all_day { ev.end.date <= now.date } else { ev.over(now) };
    let title = if ev.title.trim().is_empty() { tr("(No title)") } else { ev.title.trim() };
    let time_str = event_time_label(ev, day);
    let loc = ev.location.trim();
    let sub = if loc.is_empty() { time_str } else { format!("{time_str} · {loc}") };

    let a11y = if running { format!("{title}, {sub}, {}", tr("Now")) } else { format!("{title}, {sub}") };
    let id = ui.make_id("event");
    ui.a11y_text(id, Role::ListItem, &a11y, row_r);

    let paint = |ui: &mut Ui<Msg>| {
        if running {
            ui.fill(row_r, 8.0, t.accent_bg);
        } else if all_day {
            ui.fill(row_r, 8.0, t.fill);
        }
        ui.fill(Rect::new(row_r.x + 6.0, row_r.y + 7.0, 3.0, row_r.h - 14.0), 1.5, t.accent);

        let tx = row_r.x + 16.0;
        let mut tw = (row_r.right() - 8.0 - tx).max(0.0);
        if running {
            let now_lbl = tr("Now");
            let now_w = ui.measure(now_lbl, &TextStyle::new(10.5, 600)).x.ceil() + 12.0;
            let badge_r = Rect::new(row_r.right() - 8.0 - now_w, row_r.y + 6.0, now_w, 18.0);
            ui.fill(badge_r, 6.0, t.accent);
            text(ui, now_lbl, badge_r, 10.5, 600, t.on_accent, TextAlign::Center);
            tw = (badge_r.x - 6.0 - tx).max(0.0);
        }
        text(ui, title, Rect::new(tx, row_r.y + 6.0, tw, 18.0), 13.0, 600, t.text, TextAlign::Start);
        let sub_w = (row_r.right() - 8.0 - tx).max(0.0);
        text(ui, &sub, Rect::new(tx, row_r.y + 26.0, sub_w, 16.0), 11.0, 400, t.text_dim, TextAlign::Start);
    };

    if over {
        ui.opacity(0.62, paint);
    } else {
        paint(ui);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgendaTarget {
    Row(usize),
    End,
}

fn agenda_target(events: &[&Event], now: LocalTime) -> AgendaTarget {
    if let Some(i) = events.iter().position(|e| !e.all_day && e.running(now)) {
        return AgendaTarget::Row(i.saturating_sub(1));
    }
    if let Some(i) = events.iter().position(|e| !e.all_day && !e.over(now)) {
        return AgendaTarget::Row(i.saturating_sub(1));
    }
    if events.iter().any(|e| !e.all_day) {
        AgendaTarget::End
    } else {
        AgendaTarget::Row(0)
    }
}

fn draw_empty_agenda(ui: &mut Ui<Msg>, body: Rect, icon: Icon, msg: &str) {
    let t = ui.theme();
    let mid_y = body.y + (body.h - 48.0) / 2.0;
    lucide::draw(ui, icon, Rect::new(body.x, mid_y, body.w, 24.0), 22.0, t.text_faint);
    let label_r = Rect::new(body.x, mid_y + 30.0, body.w, 18.0);
    let id = ui.make_id("cal-empty");
    ui.a11y_text(id, Role::Text, msg, label_r);
    text(ui, msg, label_r, 13.0, 400, t.text_dim, TextAlign::Center);
}

fn draw_link_problem(ui: &mut Ui<Msg>, body: Rect, msg: &str) {
    let t = ui.theme();
    let style = TextStyle::new(12.5, 400);
    let lines = wrap_plain(msg, body.w - 16.0, |s| ui.measure(s, &style).x);
    let text_h = lines.len().max(1) as f32 * 17.0;
    let total_h = 24.0 + 10.0 + text_h + 14.0 + 30.0;
    let mut y = body.y + (body.h - total_h).max(0.0) / 2.0;
    lucide::draw(ui, Icon::AlertCircle, Rect::new(body.x, y, body.w, 24.0), 22.0, t.danger);
    y += 34.0;
    let text_r = Rect::new(body.x, y, body.w, text_h);
    let id = ui.make_id("cal-refused");
    ui.a11y_text(id, Role::Text, msg, text_r);
    for (i, line) in lines.iter().enumerate() {
        text(ui, line, Rect::new(body.x, y + i as f32 * 17.0, body.w, 17.0), 12.5, 400, t.text_dim, TextAlign::Center);
    }
    y += text_h + 14.0;
    let btn_lbl = tr("Change link");
    let btn_w = (ui.measure(btn_lbl, &TextStyle::new(12.0, 500)).x.ceil() + 28.0).clamp(110.0, body.w);
    let btn_r = Rect::new(body.x + (body.w - btn_w) / 2.0, y, btn_w, 30.0);
    let hovered = button(ui, "cal-change-link", btn_r, btn_lbl, Msg::Calendar(CalendarMsg::OpenConnect));
    ui.fill(btn_r, 8.0, if hovered { t.hover } else { t.accent_bg });
    text(ui, btn_lbl, btn_r, 12.0, 500, t.text, TextAlign::Center);
}

fn draw_connect(ui: &mut Ui<Msg>, cal: &CalendarState, r: Rect) {
    let t = ui.theme();
    let back_r = Rect::new(r.x, r.y, 24.0, 24.0);
    let hovered = ghost(ui, "cal-back", back_r, tr("Back"), Msg::Calendar(CalendarMsg::Back));
    lucide::draw(ui, Icon::ArrowLeft, back_r, 15.0, if hovered { t.text } else { t.text_dim });
    text(
        ui,
        tr("Connect a calendar"),
        Rect::new(r.x + 30.0, r.y, r.w - 30.0, 24.0),
        14.0,
        600,
        t.text,
        TextAlign::Start,
    );

    let mut y = r.y + 32.0;
    let step_style = TextStyle::new(11.5, 400);
    let steps = [
        tr("Open the settings of Google Calendar"),
        tr("Choose your calendar on the left"),
        tr("Copy “Secret address in iCal format” and paste it here"),
    ];
    for (idx, step) in steps.iter().enumerate() {
        let numbered = format!("{}. {step}", idx + 1);
        let lines = wrap_plain(&numbered, r.w, |s| ui.measure(s, &step_style).x);
        let block_h = lines.len().max(1) as f32 * 15.0;
        let id = ui.make_id(&("step", idx));
        ui.a11y_text(id, Role::Text, &numbered, Rect::new(r.x, y, r.w, block_h));
        for line in lines {
            text(ui, &line, Rect::new(r.x, y, r.w, 15.0), 11.5, 400, t.text_dim, TextAlign::Start);
            y += 15.0;
        }
        y += 3.0;
    }

    y += 5.0;
    let open_lbl = tr("Open Google Calendar");
    let open_r = Rect::new(r.x, y, r.w, 28.0);
    let open_hot = button(ui, "cal-google", open_r, open_lbl, Msg::Calendar(CalendarMsg::OpenGoogle));
    ui.fill(open_r, 8.0, if open_hot { t.hover } else { t.fill });
    let open_w = (ui.measure(open_lbl, &TextStyle::new(12.0, 500)).x + 20.0).min(open_r.w - 12.0);
    let ox = open_r.x + (open_r.w - open_w) / 2.0;
    lucide::draw(ui, Icon::ExternalLink, Rect::new(ox, open_r.y, 13.0, open_r.h), 13.0, t.text);
    text(
        ui,
        open_lbl,
        Rect::new(ox + 19.0, open_r.y, (open_w - 19.0).max(0.0), open_r.h),
        12.0,
        500,
        t.text,
        TextAlign::Start,
    );
    y += 36.0;

    let input_r = Rect::new(r.x, y, r.w, 31.0);
    let shade = if t.kind == ThemeKind::Light { 0.0 } else { 0.25 };
    ui.fill(input_r, 8.0, Color::rgba(0.0, 0.0, 0.0, shade));
    ui.stroke(input_r, 8.0, 1.0, if cal.form_error.is_some() { t.danger } else { t.accent });
    let text_r = Rect::new(input_r.x + 10.0, input_r.y, input_r.w - 20.0, input_r.h);
    secret_link_field(
        ui,
        text_r,
        tr("Calendar link"),
        &cal.form_input,
        tr("Paste iCal link…"),
        TextStyle::new(12.5, 400),
    );
    y += 35.0;

    if let Some(err) = cal.form_error {
        let err_txt = tr(err);
        let err_r = Rect::new(r.x, y, r.w, 16.0);
        let id = ui.make_id("cal-form-err");
        ui.a11y_text(id, Role::Text, err_txt, err_r);
        text(ui, err_txt, err_r, 11.0, 400, t.danger, TextAlign::Start);
        y += 20.0;
    } else {
        y += 6.0;
    }

    let connect_r = Rect::new(r.x, y, r.w, 30.0);
    let off = cal.busy || cal.form_input.text().trim().is_empty();
    ui.disabled(off, |ui| {
        let id = ui.make_id("cal-submit");
        let resp =
            ui.widget(id, connect_r, Spec::clickable(Role::Button, tr("Connect"), Msg::Calendar(CalendarMsg::Submit)));
        if resp.focus_visible {
            ui.stroke(connect_r, 8.0, 2.0, t.accent);
        }
        ui.fill(
            connect_r,
            8.0,
            if off {
                t.fill
            } else if resp.hovered {
                t.accent
            } else {
                t.accent_bg
            },
        );
        let label = if cal.busy { "…" } else { tr("Connect") };
        let ink = if off {
            t.text_faint
        } else if resp.hovered {
            t.on_accent
        } else {
            t.text
        };
        text(ui, label, connect_r, 12.5, 600, ink, TextAlign::Center);
    });
    y += 38.0;

    let note = tr("Outlook and other calendars with an iCal link work too. The link stays on this PC.");
    let note_style = TextStyle::new(11.0, 400);
    let note_lines = wrap_plain(note, r.w, |s| ui.measure(s, &note_style).x);
    let note_h = note_lines.len().max(1) as f32 * 14.0;
    let id = ui.make_id("cal-note");
    ui.a11y_text(id, Role::Text, note, Rect::new(r.x, y, r.w, note_h));
    for line in note_lines {
        if y + 14.0 <= r.bottom() {
            text(ui, &line, Rect::new(r.x, y, r.w, 14.0), 11.0, 400, t.text_faint, TextAlign::Start);
        }
        y += 14.0;
    }
}

fn draw_settings(ui: &mut Ui<Msg>, cal: &CalendarState, r: Rect) {
    let t = ui.theme();
    let back_r = Rect::new(r.x, r.y, 24.0, 24.0);
    let hovered = ghost(ui, "cal-back", back_r, tr("Back"), Msg::Calendar(CalendarMsg::Back));
    lucide::draw(ui, Icon::ArrowLeft, back_r, 15.0, if hovered { t.text } else { t.text_dim });
    text(
        ui,
        tr("Calendar settings"),
        Rect::new(r.x + 30.0, r.y, r.w - 30.0, 24.0),
        14.0,
        600,
        t.text,
        TextAlign::Start,
    );

    let name = cal.calendar_name();
    let name_text = if name.is_empty() { tr("Calendar") } else { name };
    let name_r = Rect::new(r.x, r.y + 42.0, r.w, 24.0);
    lucide::draw(ui, Icon::Calendar, Rect::new(name_r.x, name_r.y + 4.0, 16.0, 16.0), 16.0, t.accent);
    let name_txt_r = Rect::new(name_r.x + 24.0, name_r.y, (name_r.w - 24.0).max(0.0), name_r.h);
    let id = ui.make_id("cal-name");
    ui.a11y_text(id, Role::Text, name_text, name_r);
    text(ui, name_text, name_txt_r, 14.0, 600, if name.is_empty() { t.text_dim } else { t.text }, TextAlign::Start);

    let change_r = Rect::new(r.x, r.y + 84.0, r.w, 32.0);
    let change_lbl = tr("Change link");
    let change_hot = button(ui, "cal-change", change_r, change_lbl, Msg::Calendar(CalendarMsg::OpenConnect));
    ui.fill(change_r, 8.0, if change_hot { t.hover } else { t.fill });
    text(ui, change_lbl, change_r, 12.5, 500, t.text, TextAlign::Center);

    let disc_r = Rect::new(r.x, r.y + 124.0, r.w, 32.0);
    let disc_lbl = tr_in("calendar", "Disconnect");
    let disc_hot = button(ui, "cal-disconnect", disc_r, disc_lbl, Msg::Calendar(CalendarMsg::Disconnect));
    ui.fill(disc_r, 8.0, if disc_hot { t.danger.mul_alpha(0.18) } else { t.fill });
    text(ui, disc_lbl, disc_r, 12.5, 500, t.danger, TextAlign::Center);
}

struct NewEventHits {
    title_focused: bool,
    start_focused: bool,
    end_focused: bool,
}

fn draw_new_event(ui: &mut Ui<Msg>, cal: &CalendarState, today: (u16, u16, u16, u16), r: Rect) -> NewEventHits {
    let t = ui.theme();
    let mut y = r.y;

    let cancel_r = Rect::new(r.x, y, 24.0, 24.0);
    let cancel_lbl = tr("Cancel");
    let cancel_id = ui.make_id("cal-cancel");
    let mut cancel_spec = Spec::clickable(Role::Button, cancel_lbl, Msg::Calendar(CalendarMsg::Back));
    cancel_spec.tooltip = Some(cancel_lbl.into());
    let cancel_resp = ui.widget(cancel_id, cancel_r, cancel_spec);
    if cancel_resp.focus_visible {
        ui.stroke(cancel_r, 8.0, 2.0, t.accent);
    }
    let hovered = cancel_resp.hovered || cancel_resp.pressed;
    if hovered {
        ui.fill(cancel_r, 8.0, t.hover);
    }
    lucide::draw(ui, Icon::X, cancel_r, 15.0, if hovered { t.text } else { t.text_dim });
    text(
        ui,
        tr("New event"),
        Rect::new(r.x + 30.0, y, (r.w - 30.0).max(0.0), 24.0),
        14.0,
        600,
        t.text,
        TextAlign::Start,
    );
    y += 30.0;

    let chosen = cal.resolved_selected(today);
    let uk = i18n::language() == Language::Uk;
    let weekday = weekday_monday_first(chosen.year, chosen.month, chosen.day);
    let date_label =
        format!("{}, {} {}", tr(WEEKDAYS[weekday]), format_day_month(chosen.month, chosen.day, uk), chosen.year);
    let date_r = Rect::new(r.x, y, r.w, 18.0);
    let date_id = ui.make_id("cal-new-date");
    ui.a11y_text(date_id, Role::Text, &date_label, date_r);
    text(ui, &date_label, date_r, 12.0, 500, t.accent, TextAlign::Start);
    y += 24.0;

    let ne = &cal.new_event;
    text(ui, tr("Title"), Rect::new(r.x, y, r.w, 15.0), 11.0, 500, t.text_dim, TextAlign::Start);
    y += 17.0;
    let title_r = Rect::new(r.x, y, r.w, 31.0);
    let title_err = cal.form_error == Some("Enter a title");
    let title_resp = text_box(
        ui,
        title_r,
        tr("Title"),
        &ne.title,
        tr("Event title"),
        (ne.focused == Some(NewField::Title), title_err),
    );
    y += 38.0;

    let switch_r = Rect::new(r.x, y, r.w, 32.0);
    ui.region(switch_r, echo_ui::Dir::Column, 0.0, echo_ui::CrossAlign::Start, |ui| {
        ui.toggle(tr("All day"), ne.all_day, Msg::Calendar(CalendarMsg::ToggleAllDay));
    });
    y += 36.0;

    let mut start_resp = None;
    let mut end_resp = None;
    if !ne.all_day {
        let gap = 10.0;
        let col_w = ((r.w - gap) / 2.0).max(0.0);
        let start_x = r.x;
        let end_x = r.x + col_w + gap;
        text(ui, tr("Start time"), Rect::new(start_x, y, col_w, 15.0), 11.0, 500, t.text_dim, TextAlign::Start);
        text(ui, tr("End time"), Rect::new(end_x, y, col_w, 15.0), 11.0, 500, t.text_dim, TextAlign::Start);
        y += 17.0;

        let same_err = cal.form_error == Some("End time must differ from start");
        let start_err = same_err || cal.form_error == Some("Invalid start time");
        let end_err = same_err || cal.form_error == Some("Invalid end time");

        start_resp = Some(text_box(
            ui,
            Rect::new(start_x, y, col_w, 31.0),
            tr("Start time"),
            &ne.start,
            "09:00",
            (ne.focused == Some(NewField::Start), start_err),
        ));
        end_resp = Some(text_box(
            ui,
            Rect::new(end_x, y, col_w, 31.0),
            tr("End time"),
            &ne.end,
            "10:00",
            (ne.focused == Some(NewField::End), end_err),
        ));
        y += 38.0;
    }

    if let Some(err) = cal.form_error {
        let err_txt = tr(err);
        let err_r = Rect::new(r.x, y, r.w, 16.0);
        let id = ui.make_id("cal-new-err");
        ui.a11y_text(id, Role::Text, err_txt, err_r);
        text(ui, err_txt, err_r, 11.0, 400, t.danger, TextAlign::Start);
        y += 20.0;
    } else {
        y += 6.0;
    }

    let add_r = Rect::new(r.x, y, r.w, 32.0);
    let add_lbl = tr("Add to calendar");
    let id = ui.make_id("cal-add-submit");
    let resp = ui.widget(id, add_r, Spec::clickable(Role::Button, add_lbl, Msg::Calendar(CalendarMsg::SubmitNewEvent)));
    if resp.focus_visible {
        ui.stroke(add_r, 8.0, 2.0, t.accent);
    }
    ui.fill(add_r, 8.0, if resp.hovered { t.accent } else { t.accent_bg });
    let ink = if resp.hovered { t.on_accent } else { t.text };
    text(ui, add_lbl, add_r, 12.5, 600, ink, TextAlign::Center);
    y += 40.0;

    let note = if cal.target.opens_file() {
        tr("The event file will open.")
    } else {
        tr("Your browser will open. Press Save there.")
    };
    let note_style = TextStyle::new(11.0, 400);
    let note_lines = wrap_plain(note, r.w, |s| ui.measure(s, &note_style).x);
    let note_h = note_lines.len().max(1) as f32 * 14.0;
    let id = ui.make_id("cal-new-note");
    ui.a11y_text(id, Role::Text, note, Rect::new(r.x, y, r.w, note_h));
    for line in note_lines {
        if y + 14.0 <= r.bottom() {
            text(ui, &line, Rect::new(r.x, y, r.w, 14.0), 11.0, 400, t.text_faint, TextAlign::Start);
        }
        y += 14.0;
    }

    if ne.request_focus {
        let target = match ne.focused {
            Some(NewField::Title) => title_resp.id,
            Some(NewField::Start) => start_resp.and_then(|r| r.id),
            Some(NewField::End) => end_resp.and_then(|r| r.id),
            None => None,
        };
        if let Some(id) = target {
            ui.request_focus(id);
        }
    }

    NewEventHits {
        title_focused: title_resp.focused,
        start_focused: start_resp.is_some_and(|r| r.focused),
        end_focused: end_resp.is_some_and(|r| r.focused),
    }
}

fn text_box(
    ui: &mut Ui<Msg>,
    box_r: Rect,
    name: &str,
    tb: &TextBox,
    placeholder: &str,
    (focused_fallback, has_error): (bool, bool),
) -> echo_ui::Response {
    let t = ui.theme();
    let id = ui.make_id(name);
    let mut spec: Spec<Msg> = Spec::focusable(Role::Edit, name);
    spec.cursor = Cursor::IBeam;
    spec.value = Some(tb.text().to_string());
    let resp = ui.widget(id, box_r, spec);
    let active = if ui.interaction().focus().is_some() { resp.focused } else { focused_fallback };
    let shade = if t.kind == ThemeKind::Light { 0.0 } else { 0.25 };
    ui.fill(box_r, 8.0, Color::rgba(0.0, 0.0, 0.0, shade));
    let border = if has_error {
        t.danger
    } else if active {
        t.accent
    } else if resp.hovered {
        t.border
    } else {
        t.input_line
    };
    ui.stroke(box_r, 8.0, 1.0, border);
    let inner = Rect::new(box_r.x + 10.0, box_r.y, (box_r.w - 20.0).max(0.0), box_r.h);
    let style = TextStyle::new(12.5, 400);
    let value = tb.text();
    let prefix = |ui: &mut Ui<Msg>, chars: usize| ui.measure(&value[..char_to_byte(value, chars)], &style).x;
    let caret_x = prefix(ui, tb.caret());
    let shift = if active { (caret_x - inner.w).max(0.0) } else { 0.0 };
    let line = ui.measure("Ag", &style).y;
    let top = inner.y + (inner.h - line) / 2.0;
    ui.clip(Rect::new(inner.x, inner.y, inner.w + 2.0, inner.h), 0.0, |ui| {
        let origin = inner.x - shift;
        let selected = tb.selection();
        if active && !selected.is_empty() {
            let (a, b) = (prefix(ui, selected.start), prefix(ui, selected.end));
            ui.fill(Rect::new(origin + a, top, b - a, line), 2.0, t.selection);
        }
        let opts = TextOpts { align: TextAlign::Start, ellipsis: value.is_empty() || !active };
        if value.is_empty() {
            ui.draw_text(placeholder, inner, &style, t.text_dim, opts);
        } else {
            let width = ui.measure(value, &style).x.max(inner.w);
            ui.draw_text(value, Rect::new(origin, inner.y, width + 2.0, inner.h), &style, t.text, opts);
        }
        if active {
            ui.fill(Rect::new(origin + caret_x, top, 1.5, line), 0.0, t.text);
        }
    });
    resp
}

/// Keeps the scheme and host visible while replacing the secret path/query with dots.
pub fn mask_address(s: &str) -> String {
    let Some(scheme_end) = s.find("://") else {
        return "•".repeat(s.chars().count());
    };
    let after_scheme = scheme_end + 3;
    let rest = &s[after_scheme..];
    let host_end_rel = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if rest[..host_end_rel].contains('@') {
        return format!("{}{}", &s[..after_scheme], "•".repeat(rest.chars().count()));
    }
    let keep = after_scheme
        + match rest.as_bytes().get(host_end_rel) {
            Some(b'/') => host_end_rel + 1,
            _ => host_end_rel,
        };
    let mut out = String::with_capacity(s.len());
    out.push_str(&s[..keep]);
    for _ in s[keep..].chars() {
        out.push('•');
    }
    out
}

fn secret_link_field(ui: &mut Ui<Msg>, inner: Rect, name: &str, tb: &TextBox, placeholder: &str, style: TextStyle) {
    let t = ui.theme();
    let id = ui.make_id(name);
    let mut spec: Spec<Msg> = Spec::focusable(Role::Edit, name);
    spec.cursor = Cursor::IBeam;
    spec.password = true;
    spec.value = None;
    ui.widget(id, inner, spec);
    let masked = mask_address(tb.text());
    let prefix = |ui: &mut Ui<Msg>, chars: usize| ui.measure(&masked[..char_to_byte(&masked, chars)], &style).x;
    let caret_x = prefix(ui, tb.caret());
    let shift = (caret_x - inner.w).max(0.0);
    let line = ui.measure("Ag", &style).y;
    let top = inner.y + (inner.h - line) / 2.0;
    ui.clip(Rect::new(inner.x, inner.y, inner.w + 2.0, inner.h), 0.0, |ui| {
        let origin = inner.x - shift;
        let selected = tb.selection();
        if !selected.is_empty() {
            let (a, b) = (prefix(ui, selected.start), prefix(ui, selected.end));
            ui.fill(Rect::new(origin + a, top, b - a, line), 2.0, t.selection);
        }
        let opts = TextOpts { align: TextAlign::Start, ellipsis: masked.is_empty() };
        if masked.is_empty() {
            ui.draw_text(placeholder, inner, &style, t.text_dim, opts);
        } else {
            let width = ui.measure(&masked, &style).x.max(inner.w);
            ui.draw_text(&masked, Rect::new(origin, inner.y, width + 2.0, inner.h), &style, t.text, opts);
            ui.fill(Rect::new(origin + caret_x, top, 1.5, line), 0.0, t.text);
        }
    });
}

fn connect_error(problem: Problem) -> Option<&'static str> {
    match problem {
        Problem::Offline => Some("No connection"),
        Problem::Refused => Some("The link was refused"),
        Problem::NotACalendar => Some("No calendar at this link"),
        Problem::Cancelled => None,
    }
}

fn today_date(today: (u16, u16, u16, u16)) -> Date {
    let year = today.0.max(1970);
    let month = today.1.clamp(1, 12);
    let day = today.2.clamp(1, days_in_month(year, month).max(1));
    Date::new(year, month, day)
}

fn grid_start(year: u16, month: u16) -> Date {
    let offset = weekday_monday_first(year, month, 1) as i64;
    Date::new(year, month, 1).plus_days(-offset)
}

pub fn grid_range(year: u16, month: u16) -> (Date, Date) {
    let from = grid_start(year, month);
    (from, from.plus_days(42))
}

fn format_day_month(month: u16, day: u16, uk: bool) -> String {
    if uk {
        bar_faces::long_date(month, day, true)
    } else {
        format!("{day} {}", month_name(month))
    }
}

fn now_local_time(today: (u16, u16, u16, u16), clock: &str) -> LocalTime {
    let date = today_date(today);
    let minute = clock
        .split_once(':')
        .and_then(|(h, m)| Some(h.parse::<u16>().ok()? * 60 + m.parse::<u16>().ok()?))
        .unwrap_or(0)
        .min(1439);
    LocalTime { date, minute }
}

fn fmt_time(minute: u16) -> String {
    let m = minute % 1440;
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn next_full_hour(clock: &str) -> u16 {
    clock
        .split_once(':')
        .and_then(|(h, _)| h.trim().parse::<u16>().ok())
        .filter(|&h| h < 24)
        .map_or(9 * 60, |h| ((h + 1) % 24) * 60)
}

fn pending_matches(p: &PendingEvent, ev: &Event) -> bool {
    if ev.title.trim() != p.event.title.trim() {
        return false;
    }
    if p.event.all_day {
        ev.all_day && ev.start.date == p.event.start.date
    } else {
        !ev.all_day && ev.start == p.event.start
    }
}

fn is_all_day_for(ev: &Event, day: Date) -> bool {
    ev.all_day || (ev.start.date < day && ev.end >= LocalTime { date: day.plus_days(1), minute: 0 })
}

fn event_time_label(ev: &Event, day: Date) -> String {
    if is_all_day_for(ev, day) {
        return tr("All day").to_string();
    }
    let next_day = day.plus_days(1);
    let ends_after_day = ev.end.date > next_day || (ev.end.date == next_day && ev.end.minute > 0);
    if ev.start.date < day && ev.end.date == day {
        return tr_args("until {time}", &[("time", &fmt_time(ev.end.minute))]);
    }
    if ev.start.date == day && ends_after_day {
        return tr_args("from {time}", &[("time", &fmt_time(ev.start.minute))]);
    }
    if ev.start == ev.end {
        return fmt_time(ev.start.minute);
    }
    format!("{} – {}", fmt_time(ev.start.minute), fmt_time(ev.end.minute))
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Input, RecordingCanvas, Session, Theme};

    const TODAY: (u16, u16, u16, u16) = (2026, 12, 30, 3);
    const SAMPLE_ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\n\
        BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20261230\r\nDTEND;VALUE=DATE:20261231\r\nSUMMARY:Winter break\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nDTSTART:20261230T100000\r\nDTEND:20261230T113000\r\nSUMMARY:Standup\r\nLOCATION:Room 2\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nDTSTART:20270102T090000\r\nDTEND:20270102T100000\r\nSUMMARY:Planning\r\nEND:VEVENT\r\n\
        END:VCALENDAR\r\n";

    fn paint_calendar(data: &BarData) -> echo_ui::Frame<Msg> {
        let (w, h) = size(&data.calendar);
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.paint(
            &mut canvas,
            &Theme::dark(),
            1.0,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, w as f32, h as f32),
            |ui| {
                calendar_panel(ui, data, ui.remaining());
            },
        );
        session.frame().clone()
    }

    fn paint_calendar_mut(data: &mut BarData) -> echo_ui::Frame<Msg> {
        let (w, h) = size(&data.calendar);
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.paint(
            &mut canvas,
            &Theme::dark(),
            1.0,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, w as f32, h as f32),
            |ui| {
                calendar_panel_mut(ui, data, ui.remaining());
            },
        );
        session.frame().clone()
    }

    fn connect_cal(state: &mut CalendarState, cal: Calendar, today: (u16, u16, u16, u16), at: Duration) {
        state.open_connect();
        state.form_input = TextBox::from_text("https://example.com/cal.ics");
        let Some(CalendarCmd::Connect { seq, .. }) = state.submit() else { panic!("expected Connect") };
        assert!(state.apply_news_with(
            CalendarNews::Connected { seq, calendar: cal, target: ComposeTarget::IcsFile },
            today,
            at,
            "14:00",
            &|_| 0
        ));
    }

    #[test]
    fn size_does_not_change_with_day_month_or_events() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        let unconnected = size(&state);
        assert_eq!(unconnected, UNCONNECTED_SIZE);

        connect_cal(&mut state, cal, TODAY, Duration::from_secs(1));
        let connected = size(&state);
        assert_eq!(connected, CONNECTED_SIZE);

        state.select_day_with(Date::new(2026, 12, 25), TODAY, &|_| 0);
        assert_eq!(size(&state), connected);
        state.shift_with(1, TODAY, &|_| 0);
        assert_eq!(size(&state), connected);
        state.open_settings();
        assert_eq!(size(&state), connected);
        state.open_connect();
        assert_eq!(size(&state), connected);
    }

    #[test]
    fn choosing_a_day_in_another_month_moves_the_month() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        connect_cal(&mut state, cal, TODAY, Duration::from_secs(1));
        state.select_day_with(Date::new(2027, 1, 2), TODAY, &|_| 0);
        assert_eq!(state.resolved(TODAY), (2027, 1));
        assert_eq!(state.resolved_selected(TODAY), Date::new(2027, 1, 2));
        assert_eq!(state.events_on(Date::new(2027, 1, 2)).len(), 1);
    }

    #[test]
    fn dots_and_agenda_agree() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut data = BarData::default();
        data.system.date = TODAY;
        connect_cal(&mut data.calendar, cal, TODAY, Duration::from_secs(1));
        let f = paint_calendar(&data);
        let dec30 = f
            .hits
            .iter()
            .find(|h| h.action == Some(Msg::Calendar(CalendarMsg::SelectDay(Date::new(2026, 12, 30)))))
            .unwrap();
        assert_eq!(dec30.name, "30 December, 2 events");
        assert_eq!(data.calendar.events_on(Date::new(2026, 12, 30)).len(), 2);

        let dec29 = f
            .hits
            .iter()
            .find(|h| h.action == Some(Msg::Calendar(CalendarMsg::SelectDay(Date::new(2026, 12, 29)))))
            .unwrap();
        assert_eq!(dec29.name, "29 December");
        assert!(data.calendar.events_on(Date::new(2026, 12, 29)).is_empty());
    }

    #[test]
    fn opening_goes_back_to_today_and_keeps_data() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        connect_cal(&mut state, cal, TODAY, Duration::from_secs(1));
        state.shift_with(2, TODAY, &|_| 0);
        state.select_day_with(Date::new(2027, 2, 10), TODAY, &|_| 0);
        state.open_settings();

        state.open_with(TODAY, &|_| 0);
        assert!(state.connected);
        assert_eq!(state.pane, Pane::Agenda);
        assert_eq!(state.resolved(TODAY), (2026, 12));
        assert_eq!(state.resolved_selected(TODAY), Date::new(2026, 12, 30));
        assert_eq!(state.events_on(Date::new(2026, 12, 30)).len(), 2);
    }

    #[test]
    fn failed_connect_keeps_old_calendar_and_stale_answer_after_disconnect_is_ignored() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        connect_cal(&mut state, cal.clone(), TODAY, Duration::from_secs(1));
        state.open_connect();
        state.form_input = TextBox::from_text("not a url");
        assert!(state.submit().is_none());
        assert_eq!(state.form_error, Some("This is not a calendar link"));

        state.form_input = TextBox::from_text("https://bad.example/cal.ics");
        let cmd = state.submit().unwrap();
        let seq = match cmd {
            CalendarCmd::Connect { seq, .. } => seq,
            _ => unreachable!(),
        };
        assert!(state.apply_news_with(
            CalendarNews::ConnectFailed { seq, problem: Problem::Refused },
            TODAY,
            Duration::from_secs(2),
            "14:01",
            &|_| 0,
        ));
        assert!(state.connected);
        assert_eq!(state.form_error, Some("The link was refused"));
        assert!(state.calendar.is_some());

        let old_seq = state.seq;
        let _ = state.disconnect();
        assert!(!state.connected);
        assert!(state.calendar.is_none());
        assert!(state.events.is_empty());

        // Old in-flight refresh arrives after Disconnect: must be ignored.
        assert!(!state.apply_news_with(
            CalendarNews::Refreshed { seq: old_seq, result: Ok(cal.clone()) },
            TODAY,
            Duration::from_secs(3),
            "14:02",
            &|_| 0,
        ));
        assert!(!state.apply_news_with(
            CalendarNews::Connected { seq, calendar: cal, target: ComposeTarget::IcsFile },
            TODAY,
            Duration::from_secs(3),
            "14:02",
            &|_| 0,
        ));
        assert!(!state.connected);
        assert!(state.events.is_empty());
    }

    #[test]
    fn escape_leaves_form_first() {
        let mut state = CalendarState::default();
        assert!(!escape(&mut state));
        state.open_connect();
        assert!(escape(&mut state));
        assert_eq!(state.pane, Pane::Agenda);
        assert!(!escape(&mut state));
    }

    #[test]
    fn link_field_accessible_value_never_exposes_address() {
        let mut data = BarData::default();
        data.system.date = TODAY;
        data.calendar.open_connect();
        let secret = "https://calendar.google.com/calendar/ical/secret123/private-xyz/basic.ics";
        data.calendar.form_input = TextBox::from_text(secret);

        let masked = mask_address(secret);
        assert!(masked.starts_with("https://calendar.google.com/"));
        assert!(!masked.contains("secret123"));
        assert!(!masked.contains("private-xyz"));
        assert_eq!(masked.chars().count(), secret.chars().count());

        let frame = paint_calendar(&data);
        let edit = frame.a11y_nodes.iter().find(|n| n.role == Role::Edit).unwrap();
        assert!(edit.password);
        assert_eq!(edit.value, None);
        assert!(!format!("{:?}", frame.a11y_nodes).contains("secret123"));
        assert!(!format!("{:?}", frame.hits).contains("secret123"));
    }

    #[test]
    fn five_minute_rule_and_wake_from_sleep() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        assert!(!state.needs_refresh(Duration::from_secs(0)));

        connect_cal(&mut state, cal, TODAY, Duration::from_secs(100));
        assert!(!state.needs_refresh(Duration::from_secs(100)));
        assert!(!state.needs_refresh(Duration::from_secs(399)));
        assert!(state.needs_refresh(Duration::from_secs(400)));

        state.woke();
        assert!(state.needs_refresh(Duration::from_secs(101)));
    }

    #[test]
    fn refresh_and_startup_accepted_with_concurrent_connect_and_old_ignored_after_success() {
        let cal1 = ics::parse(SAMPLE_ICS).unwrap();
        let cal2 = ics::parse(
            "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Other\r\nBEGIN:VEVENT\r\nDTSTART:20261230T150000Z\r\nSUMMARY:New\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        )
        .unwrap();
        let mut state = CalendarState::default();

        assert!(state.apply_news_with(
            CalendarNews::SavedAddress { seq: 0, target: ComposeTarget::IcsFile },
            TODAY,
            Duration::from_secs(1),
            "14:00",
            &|_| 0
        ));
        assert!(state.connected && state.loading);

        state.open_connect();
        state.form_input = TextBox::from_text("https://bad.example/cal.ics");
        let Some(CalendarCmd::Connect { seq: c1, .. }) = state.submit() else { panic!("expected Connect") };

        assert!(state.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Ok(cal1.clone()) },
            TODAY,
            Duration::from_secs(2),
            "14:01",
            &|_| 0,
        ));
        assert!(!state.loading);
        assert_eq!(state.calendar_name(), "Work");

        assert!(state.apply_news_with(
            CalendarNews::ConnectFailed { seq: c1, problem: Problem::Offline },
            TODAY,
            Duration::from_secs(3),
            "14:02",
            &|_| 0,
        ));
        assert!(!state.busy);
        assert!(state.connected);
        assert_eq!(state.calendar_name(), "Work");

        state.refreshing = true;
        let refresh_seq = state.seq;
        state.open_connect();
        state.form_input = TextBox::from_text("https://bad2.example/cal.ics");
        let Some(CalendarCmd::Connect { seq: c2, .. }) = state.submit() else { panic!("expected Connect") };
        assert!(state.apply_news_with(
            CalendarNews::ConnectFailed { seq: c2, problem: Problem::Refused },
            TODAY,
            Duration::from_secs(4),
            "14:03",
            &|_| 0,
        ));
        assert!(state.apply_news_with(
            CalendarNews::Refreshed { seq: refresh_seq, result: Ok(cal1.clone()) },
            TODAY,
            Duration::from_secs(5),
            "14:04",
            &|_| 0,
        ));
        assert!(!state.refreshing);

        state.refreshing = true;
        let stale_seq = state.seq;
        state.open_connect();
        state.form_input = TextBox::from_text("https://good.example/cal.ics");
        let Some(CalendarCmd::Connect { seq: c3, .. }) = state.submit() else { panic!("expected Connect") };
        assert!(state.apply_news_with(
            CalendarNews::Connected { seq: c3, calendar: cal2, target: ComposeTarget::IcsFile },
            TODAY,
            Duration::from_secs(6),
            "14:05",
            &|_| 0,
        ));
        assert_eq!(state.calendar_name(), "Other");

        assert!(!state.apply_news_with(
            CalendarNews::Refreshed { seq: stale_seq, result: Ok(cal1) },
            TODAY,
            Duration::from_secs(7),
            "14:06",
            &|_| 0,
        ));
        assert_eq!(state.calendar_name(), "Other");
    }

    #[test]
    fn leaving_form_with_back_or_escape_ignores_late_failure_and_keeps_late_success() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();

        state.open_connect();
        state.form_input = TextBox::from_text("https://bad.example/cal.ics");
        let Some(CalendarCmd::Connect { seq: c1, .. }) = state.submit() else { panic!("expected Connect") };
        assert!(escape(&mut state));
        assert!(!state.busy);

        state.open_connect();
        assert!(!state.busy);
        assert_eq!(state.form_error, None);
        assert!(!state.apply_news_with(
            CalendarNews::ConnectFailed { seq: c1, problem: Problem::Refused },
            TODAY,
            Duration::from_secs(1),
            "14:00",
            &|_| 0,
        ));
        assert!(!state.busy);
        assert_eq!(state.form_error, None);

        state.form_input = TextBox::from_text("https://unsaveable.example/cal.ics");
        let Some(CalendarCmd::Connect { seq: c2, .. }) = state.submit() else { panic!("expected Connect") };
        state.back();
        assert!(!state.apply_news_with(
            CalendarNews::SaveFailed { seq: c2 },
            TODAY,
            Duration::from_secs(2),
            "14:01",
            &|_| 0,
        ));
        state.open_connect();
        assert!(!state.busy);
        assert_eq!(state.form_error, None);

        state.form_input = TextBox::from_text("https://good.example/cal.ics");
        let Some(CalendarCmd::Connect { seq: c3, .. }) = state.submit() else { panic!("expected Connect") };
        assert!(escape(&mut state));
        assert!(state.apply_news_with(
            CalendarNews::Connected { seq: c3, calendar: cal, target: ComposeTarget::IcsFile },
            TODAY,
            Duration::from_secs(3),
            "14:02",
            &|_| 0,
        ));
        assert!(state.connected);
        assert_eq!(state.calendar_name(), "Work");
    }

    #[test]
    fn save_failed_keeps_old_calendar_and_shows_error() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        connect_cal(&mut state, cal, TODAY, Duration::from_secs(1));

        state.open_connect();
        state.form_input = TextBox::from_text("https://new.example/cal.ics");
        let Some(CalendarCmd::Connect { seq, .. }) = state.submit() else { panic!("expected Connect") };
        assert!(state.apply_news_with(
            CalendarNews::SaveFailed { seq },
            TODAY,
            Duration::from_secs(2),
            "14:01",
            &|_| 0,
        ));
        assert!(!state.busy);
        assert!(state.connected);
        assert_eq!(state.calendar_name(), "Work");
        assert_eq!(state.form_error, Some("Could not save the link"));
    }

    #[test]
    fn not_a_calendar_without_memory_shows_error_and_change_link_button() {
        let mut data = BarData::default();
        data.system.date = TODAY;
        data.calendar.connected = true;
        assert!(data.calendar.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Err(Problem::NotACalendar) },
            TODAY,
            Duration::from_secs(1),
            "14:00",
            &|_| 0,
        ));
        let f = paint_calendar(&data);
        assert!(f.a11y_nodes.iter().any(|n| n.name == "No calendar at this link"));
        assert!(!f.a11y_nodes.iter().any(|n| n.name == "No events"));
        assert!(f.hits.iter().any(|h| h.action == Some(Msg::Calendar(CalendarMsg::OpenConnect))));

        let cal = ics::parse(SAMPLE_ICS).unwrap();
        connect_cal(&mut data.calendar, cal, TODAY, Duration::from_secs(2));
        let seq = data.calendar.seq;
        assert!(data.calendar.apply_news_with(
            CalendarNews::Refreshed { seq, result: Err(Problem::NotACalendar) },
            TODAY,
            Duration::from_secs(3),
            "14:05",
            &|_| 0,
        ));
        let f2 = paint_calendar(&data);
        assert!(f2.a11y_nodes.iter().any(|n| n.name == "Offline, updated 14:00"));
        assert!(!f2.a11y_nodes.iter().any(|n| n.name == "No calendar at this link"));
    }

    #[test]
    fn agenda_target_picks_running_next_or_end() {
        let d = Date::new(2026, 12, 30);
        let lt = |h: u16, m: u16| LocalTime { date: d, minute: h * 60 + m };
        let all_day = Event {
            title: "All day".into(),
            location: String::new(),
            all_day: true,
            start: lt(0, 0),
            end: LocalTime { date: d.plus_days(1), minute: 0 },
        };
        let timed = |h0, m0, h1, m1| Event {
            title: "Meeting".into(),
            location: String::new(),
            all_day: false,
            start: lt(h0, m0),
            end: lt(h1, m1),
        };
        let list = [all_day.clone(), timed(9, 0, 10, 0), timed(11, 0, 12, 0), timed(14, 0, 15, 0)];
        let refs: Vec<&Event> = list.iter().collect();

        assert_eq!(agenda_target(&[], lt(10, 0)), AgendaTarget::Row(0));
        assert_eq!(agenda_target(&[&all_day], lt(10, 0)), AgendaTarget::Row(0));
        assert_eq!(agenda_target(&refs[1..], lt(9, 30)), AgendaTarget::Row(0));
        assert_eq!(agenda_target(&refs, lt(11, 30)), AgendaTarget::Row(1));
        assert_eq!(agenda_target(&refs, lt(13, 0)), AgendaTarget::Row(2));
        assert_eq!(agenda_target(&refs[1..], lt(8, 0)), AgendaTarget::Row(0));
        assert_eq!(agenda_target(&refs, lt(16, 0)), AgendaTarget::End);
        assert_eq!(agenda_target(&refs[1..], lt(16, 0)), AgendaTarget::End);
    }

    #[test]
    fn today_agenda_scrolls_immediately_and_keeps_user_scroll_on_refresh_and_tick() {
        let mut ics = String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\n");
        ics.push_str("BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20261230\r\nDTEND;VALUE=DATE:20261231\r\n");
        ics.push_str("SUMMARY:Holiday\r\nEND:VEVENT\r\n");
        for h in 8..18 {
            ics.push_str(&format!(
                "BEGIN:VEVENT\r\nDTSTART:20261230T{h:02}0000\r\nDTEND:20261230T{h:02}4500\r\n\
                 SUMMARY:E{h}\r\nEND:VEVENT\r\n"
            ));
        }
        ics.push_str("BEGIN:VEVENT\r\nDTSTART:20261231T090000\r\nDTEND:20261231T100000\r\n");
        ics.push_str("SUMMARY:Tomorrow\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
        let cal = ics::parse(&ics).unwrap();

        let mut data = BarData::default();
        data.system.date = TODAY;
        data.clock = "11:15".into();
        assert!(data.calendar.apply_news_with(
            CalendarNews::SavedAddress { seq: 0, target: ComposeTarget::IcsFile },
            TODAY,
            Duration::from_secs(1),
            "11:15",
            &|_| 0,
        ));
        data.calendar.open_with(TODAY, &|_| 0);
        paint_calendar_mut(&mut data);
        assert!(data.calendar.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Ok(cal.clone()) },
            TODAY,
            Duration::from_secs(2),
            "11:15",
            &|_| 0,
        ));
        paint_calendar_mut(&mut data);
        let expected = 3.0 * 54.0;
        assert_eq!(data.calendar.scroll.offset(), expected);
        assert!(!data.calendar.scroll.is_moving());

        data.calendar.scroll.scroll_to(40.0);
        data.clock = "11:16".into();
        data.calendar.sync_date(TODAY);
        paint_calendar_mut(&mut data);
        assert_eq!(data.calendar.scroll.offset(), 40.0);

        assert!(data.calendar.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Ok(cal.clone()) },
            TODAY,
            Duration::from_secs(300),
            "11:20",
            &|_| 0,
        ));
        paint_calendar_mut(&mut data);
        assert_eq!(data.calendar.scroll.offset(), 40.0);

        data.calendar.select_day_with(Date::new(2026, 12, 31), TODAY, &|_| 0);
        paint_calendar_mut(&mut data);
        assert_eq!(data.calendar.scroll.offset(), 0.0);

        data.calendar.select_day_with(Date::new(2026, 12, 30), TODAY, &|_| 0);
        paint_calendar_mut(&mut data);
        assert_eq!(data.calendar.scroll.offset(), expected);

        data.calendar.shift_with(1, TODAY, &|_| 0);
        data.calendar.go_today_with(TODAY, &|_| 0);
        paint_calendar_mut(&mut data);
        assert_eq!(data.calendar.scroll.offset(), expected);

        data.clock = "20:00".into();
        data.calendar.open_with(TODAY, &|_| 0);
        paint_calendar_mut(&mut data);
        assert!(data.calendar.scroll.max() > 0.0);
        assert_eq!(data.calendar.scroll.offset(), data.calendar.scroll.max());
    }

    #[test]
    fn new_event_defaults_and_start_edit_preserves_duration_until_end_edited() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        connect_cal(&mut state, cal, TODAY, Duration::from_secs(1));

        state.open_new_event(TODAY, "14:32");
        assert_eq!(state.pane, Pane::NewEvent);
        assert_eq!(state.new_event.start.text(), "15:00");
        assert_eq!(state.new_event.end.text(), "16:00");
        assert!(!state.new_event.all_day);

        state.select_day_with(Date::new(2026, 12, 31), TODAY, &|_| 0);
        assert_eq!(state.pane, Pane::NewEvent);
        assert_eq!(state.new_event.start.text(), "09:00");
        assert_eq!(state.new_event.end.text(), "10:00");

        state.go_today_with(TODAY, &|_| 0);
        assert_eq!(state.new_event.start.text(), "15:00");
        assert_eq!(state.new_event.end.text(), "16:00");

        state.new_event.focused = Some(NewField::Start);
        state.new_event.start = TextBox::from_text("1730");
        state.on_new_event_field_changed(NewField::Start);
        assert_eq!(state.new_event.end.text(), "18:30");

        state.new_event.end = TextBox::from_text("20:00");
        state.on_new_event_field_changed(NewField::End);
        state.new_event.start = TextBox::from_text("18:00");
        state.on_new_event_field_changed(NewField::Start);
        assert_eq!(state.new_event.end.text(), "20:00");
    }

    #[test]
    fn new_event_validation_and_overnight_and_launch_error() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        connect_cal(&mut state, cal, TODAY, Duration::from_secs(1));
        state.open_new_event(TODAY, "14:32");

        assert!(!state.submit_new_event_with(TODAY, Duration::from_secs(10), 1000, &|_| 0, &|_, _, _, _| true));
        assert_eq!(state.form_error, Some("Enter a title"));
        assert_eq!(state.pane, Pane::NewEvent);

        state.new_event.title = TextBox::from_text("  Night shift  ");
        state.new_event.start = TextBox::from_text("bad");
        assert!(!state.submit_new_event_with(TODAY, Duration::from_secs(10), 1000, &|_| 0, &|_, _, _, _| true));
        assert_eq!(state.form_error, Some("Invalid start time"));

        state.new_event.start = TextBox::from_text("15.30");
        state.new_event.end = TextBox::from_text("nope");
        assert!(!state.submit_new_event_with(TODAY, Duration::from_secs(10), 1000, &|_| 0, &|_, _, _, _| true));
        assert_eq!(state.form_error, Some("Invalid end time"));

        state.new_event.end = TextBox::from_text("1530");
        assert!(!state.submit_new_event_with(TODAY, Duration::from_secs(10), 1000, &|_| 0, &|_, _, _, _| true));
        assert_eq!(state.form_error, Some("End time must differ from start"));

        state.new_event.start = TextBox::from_text("23");
        state.new_event.end = TextBox::from_text("1");
        assert!(!state.submit_new_event_with(TODAY, Duration::from_secs(10), 1000, &|_| 0, &|_, _, _, _| false));
        assert_eq!(state.form_error, Some("Could not open the calendar"));
        assert_eq!(state.pane, Pane::NewEvent);
        assert!(state.pending.is_empty());

        assert!(state.submit_new_event_with(TODAY, Duration::from_secs(10), 1000, &|_| 0, &|_, ev, _, _| {
            assert_eq!(ev.title, "Night shift");
            assert_eq!(ev.date, Date::new(2026, 12, 30));
            assert_eq!(ev.end_date(), Date::new(2026, 12, 31));
            true
        }));
        assert_eq!(state.pane, Pane::Agenda);
        assert_eq!(state.pending.len(), 1);
        assert_eq!(state.pending[0].event.title, "Night shift");
        assert_eq!(state.pending[0].event.start, LocalTime { date: Date::new(2026, 12, 30), minute: 23 * 60 });
        assert_eq!(state.pending[0].event.end, LocalTime { date: Date::new(2026, 12, 31), minute: 60 });
    }

    #[test]
    fn pending_events_match_expire_dismiss_refresh_and_disconnect() {
        let cal = ics::parse(SAMPLE_ICS).unwrap();
        let mut state = CalendarState::default();
        assert!(state.apply_news_with(
            CalendarNews::SavedAddress { seq: 0, target: ComposeTarget::Google { calendar_id: "u@gmail.com".into() } },
            TODAY,
            Duration::from_secs(10),
            "14:00",
            &|_| 0,
        ));
        assert!(state.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Ok(cal.clone()) },
            TODAY,
            Duration::from_secs(100),
            "14:00",
            &|_| 0,
        ));

        state.open_new_event(TODAY, "14:32");
        state.new_event.title = TextBox::from_text("  Coffee  ");
        state.new_event.start = TextBox::from_text("16");
        state.new_event.end = TextBox::from_text("17");
        assert!(state.submit_new_event_with(TODAY, Duration::from_secs(110), 1000, &|_| 0, &|target, ev, _, _| {
            let url = compose::compose_url(target, ev, &|_| 0).unwrap();
            url.starts_with("https://calendar.google.com/calendar/render?") && url.contains("text=Coffee")
        }));

        state.select_day_with(Date::new(2027, 2, 5), TODAY, &|_| 0);
        state.open_new_event(TODAY, "14:32");
        state.toggle_all_day();
        state.new_event.title = TextBox::from_text("Trip");
        assert!(state.submit_new_event_with(TODAY, Duration::from_secs(120), 1000, &|_| 0, &|_, _, _, _| true));

        state.open_new_event(TODAY, "14:32");
        state.new_event.title = TextBox::from_text("Dismiss me");
        assert!(state.submit_new_event_with(TODAY, Duration::from_secs(125), 1000, &|_| 0, &|_, _, _, _| true));
        assert_eq!(state.pending.len(), 3);

        let dismiss_id = state.pending[2].id;
        state.dismiss_pending(dismiss_id);
        assert_eq!(state.pending.len(), 2);

        assert!(!state.needs_refresh(Duration::from_secs(129)));
        assert!(state.needs_refresh(Duration::from_secs(130)));

        // Switch back to Dec 2026 so Feb 2027 is outside the visible grid; match must still see it.
        state.go_today_with(TODAY, &|_| 0);
        let updated = ics::parse(
            "BEGIN:VCALENDAR\r\n\
             BEGIN:VEVENT\r\nDTSTART:20261230T160000Z\r\nDTEND:20261230T170000Z\r\nSUMMARY:  Coffee \r\nEND:VEVENT\r\n\
             END:VCALENDAR\r\n",
        )
        .unwrap();
        assert!(state.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Ok(updated) },
            TODAY,
            Duration::from_secs(200),
            "14:02",
            &|_| 0,
        ));
        assert_eq!(state.pending.len(), 1);
        assert_eq!(state.pending[0].event.title, "Trip");

        // At exactly 30 minutes it stays; after 30 minutes it expires on the next successful refresh.
        assert!(state.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Ok(cal.clone()) },
            TODAY,
            Duration::from_secs(120 + 30 * 60),
            "14:32",
            &|_| 0,
        ));
        assert_eq!(state.pending.len(), 1);

        assert!(state.apply_news_with(
            CalendarNews::Refreshed { seq: 0, result: Ok(cal) },
            TODAY,
            Duration::from_secs(120 + 30 * 60 + 1),
            "14:33",
            &|_| 0,
        ));
        assert!(state.pending.is_empty());

        state.open_new_event(TODAY, "14:32");
        state.new_event.title = TextBox::from_text("Stay until disconnect");
        assert!(state.submit_new_event_with(TODAY, Duration::from_secs(2000), 1000, &|_| 0, &|_, _, _, _| true));
        assert_eq!(state.pending.len(), 1);
        let _ = state.disconnect();
        assert!(state.pending.is_empty());
        assert_eq!(state.target, ComposeTarget::IcsFile);
    }
}
