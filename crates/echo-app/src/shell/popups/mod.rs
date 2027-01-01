//! Bar widget popups (timer, password, calendar): state, behaviour and shared drawing.

mod battery;
pub mod calendar;
pub mod downloads;
mod ipcalc;
mod music;
mod network;
mod notifications;
mod password;
mod player;
mod projects;
mod recorder;
mod sysload;
mod timer;
mod tools;
pub mod tooltip;
pub mod update;
pub mod weather;
pub use tools::{calculator_mut, panel as tools_panel};

use std::time::{Duration, Instant};

pub use battery::battery_panel;
pub use calendar::{calendar_panel, calendar_panel_mut, CalendarMsg, CalendarState};
pub use downloads::{downloads_panel, downloads_panel_mut};
use echo_core::{
    bar_actions::{seek_step, MediaCommand},
    i18n::tr,
    textbox::{char_to_byte, Changed, TextBox},
};
use echo_ui::{Color, Cursor, Key, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};
pub use ipcalc::{ipcalc_panel_mut, IpCalcUi};
pub use music::music_panel;
pub use network::{network_panel, sample as speed_sample, SpeedCard, SpeedMsg, SpeedNews};
pub use notifications::{notifications_panel_mut, NotifMsg, NotificationsCard};
pub use password::{password_panel, slider_msg, PasswordMsg};
pub use player::{player_panel, player_panel_mut, PlayerCard, PlayerMsg};
pub use recorder::{recorder_panel, recorder_panel_size};
pub use sysload::system_load_panel;
pub use timer::{timer_panel, timer_panel_mut};
pub use weather::{weather_panel, weather_panel_mut, WeatherMsg};

use super::actions_view::ActionMsg;
use super::lucide::{self, Icon};
use super::view::{BarData, Msg, PanelKind};

/// Corner radius of the popup cards, as `--bar-radius-lg`.
pub const RADIUS: f32 = 18.0;
/// How long "Copied!" stays.
const COPIED_FOR: Duration = Duration::from_secs(2);

pub fn is_popup(kind: PanelKind) -> bool {
    matches!(
        kind,
        PanelKind::Battery
            | PanelKind::Calendar
            | PanelKind::Timer
            | PanelKind::Password
            | PanelKind::Calculator
            | PanelKind::IpCalc
            | PanelKind::Projects
            | PanelKind::Downloads
            | PanelKind::Recorder
            | PanelKind::Weather
            | PanelKind::Music
            | PanelKind::Player
            | PanelKind::SystemLoad
            | PanelKind::Network
            | PanelKind::Notifications
            | PanelKind::Quota(_)
            | PanelKind::Update
    )
}

/// Card size in DIPs.
pub fn size(kind: PanelKind, data: &BarData) -> Option<(i32, i32)> {
    match kind {
        PanelKind::Battery => Some(battery::size(data)),
        PanelKind::Calculator => Some((420, 560)),
        PanelKind::Music => Some(music::SIZE),
        PanelKind::Player => Some(player::size(data)),
        PanelKind::SystemLoad => Some(sysload::size(data)),
        PanelKind::Network => Some(network::size(&data.speed)),
        PanelKind::Notifications => Some(notifications::size(data)),
        PanelKind::IpCalc => Some(ipcalc::size(data)),
        PanelKind::Projects => {
            let l = data.tools.card.layout(data.tools.projects.len(), data.tools.projects_error.is_some());
            Some((echo_core::bar_projects::WIDTH as i32, l.height.ceil() as i32))
        }
        PanelKind::Downloads => Some(downloads::size(data)),
        PanelKind::Calendar => Some(calendar::size(&data.calendar)),
        PanelKind::Timer => Some(timer::size(data)),
        PanelKind::Password => Some(password::size(data)),
        PanelKind::Recorder => Some(recorder::recorder_panel_size(&data.actions)),
        PanelKind::Weather => Some(weather::size(&data.weather_card)),
        PanelKind::Quota(i) => Some(super::quota_view::size(data, usize::from(i).min(2))),
        PanelKind::Update => {
            let (w, h) = data.update.size();
            Some((w.ceil() as i32, h.ceil() as i32))
        }
        _ => None,
    }
}

/// Minutes typed into "Custom min", as seconds.
fn custom_secs(text: &str) -> Option<u64> {
    let minutes: f64 = text.trim().replace(',', ".").parse().ok()?;
    (minutes > 0.0 && minutes <= 24.0 * 60.0).then(|| (minutes * 60.0).round().max(1.0) as u64)
}

/// Where an arrow, Home or End takes the track.
fn seek_key(key: Key, data: &BarData) -> Option<u64> {
    let m = data.actions.music.as_ref().filter(|m| m.can_seek)?;
    let at = (m.progress? * m.duration_ms as f32).round() as u64;
    Some(match key {
        Key::Home => 0,
        Key::End => m.duration_ms,
        _ => seek_step(at, m.duration_ms, key == Key::Right),
    })
}

/// Applies one editing key; returns true when the text changed.
fn edit_key(tb: &mut TextBox, key: Key, shift: bool, ctrl: bool, paste: Option<&str>) -> bool {
    let changed = match key {
        Key::Left if ctrl => tb.word_left(shift),
        Key::Right if ctrl => tb.word_right(shift),
        Key::Left => tb.left(shift),
        Key::Right => tb.right(shift),
        Key::Home => tb.home(shift),
        Key::End => tb.end(shift),
        Key::Backspace if ctrl => tb.delete_word_left(),
        Key::Delete if ctrl => tb.delete_word_right(),
        Key::Backspace => tb.backspace(),
        Key::Delete => tb.delete(),
        Key::Char('A') if ctrl => tb.select_all(),
        Key::Char('V') if ctrl => paste.map_or(Changed::None, |p| tb.paste(p.trim_end_matches(['\r', '\n']))),
        Key::Char('Z') if ctrl && shift => tb.redo(),
        Key::Char('Z') if ctrl => tb.undo(),
        Key::Char('Y') if ctrl => tb.redo(),
        _ => Changed::None,
    };
    changed == Changed::Text
}

/// What a key press did to the open popup.
#[derive(Debug, PartialEq)]
pub enum KeyOutcome {
    Handled,
    Send(Msg),
    /// Focus movement and button activation: the panel's own input handles it.
    Panel,
}

/// Behaviour behind the popups; the state they show lives in `BarData`.
#[derive(Default)]
pub struct Popups {
    city: weather::CityCheck,
    copied_until: Option<Instant>,
}

impl Popups {
    /// Every opening starts fresh, except the password history which stays in memory for this session.
    pub fn opened(&mut self, kind: PanelKind, data: &mut BarData) {
        match kind {
            PanelKind::Calculator => data.tools.calculator = Default::default(),
            PanelKind::IpCalc => {
                data.tools.ip = Default::default();
                data.tools.ip_ui = Default::default();
            }
            PanelKind::Calendar => data.calendar.open(data.system.date),
            PanelKind::Timer => data.timer_custom = TextBox::new(),
            PanelKind::Downloads => data.tools.downloads_scroll.scroll_to(0.0),
            PanelKind::Password => {
                data.password.reopen();
                self.copied_until = None;
                password::regenerate(data);
            }
            PanelKind::Weather => {
                data.weather_card = weather::Card {
                    now: data.weather_card.now.take(),
                    forecast: echo_core::weather::Forecast::Now,
                    ..Default::default()
                };
            }
            PanelKind::Quota(_) => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let now = now.map_or(0, |d| d.as_secs() as i64);
                let tz_offset = super::slash_exec::local_tz_offset_secs(now);
                data.quota = super::quota_view::QuotaCard { now, tz_offset, busy: false };
            }
            _ => {}
        }
    }

    pub fn password(&mut self, msg: PasswordMsg, data: &mut BarData) {
        if password::apply(msg, data) {
            self.copied_until = Some(Instant::now() + COPIED_FOR);
        }
    }

    pub fn weather(&mut self, msg: WeatherMsg, data: &mut BarData) {
        weather::apply(msg, &mut data.weather_card, &mut self.city);
    }

    /// A new city that turned out to exist: the caller saves it.
    pub fn new_city(&mut self, data: &mut BarData) -> Option<String> {
        self.city.receive(&mut data.weather_card)
    }

    /// Escape that stays inside the popup.
    pub fn escape(&mut self, kind: PanelKind, data: &mut BarData) -> bool {
        match kind {
            PanelKind::Calendar => calendar::escape(&mut data.calendar),
            PanelKind::Weather => weather::escape(&mut data.weather_card),
            PanelKind::IpCalc => ipcalc::escape(data),
            PanelKind::Player => data.actions.player.escape(),
            _ => false,
        }
    }

    pub fn key(
        &mut self,
        kind: PanelKind,
        (key, shift, ctrl): (Key, bool, bool),
        paste: Option<&str>,
        data: &mut BarData,
    ) -> KeyOutcome {
        match kind {
            PanelKind::Timer if key == Key::Enter => match custom_secs(data.timer_custom.text()) {
                Some(secs) => {
                    data.timer_custom = TextBox::new();
                    KeyOutcome::Send(Msg::Action(ActionMsg::CustomTimer(secs)))
                }
                None => KeyOutcome::Panel,
            },
            PanelKind::Calendar
                if key == Key::Enter
                    && data.calendar.pane == calendar::Pane::Connect
                    && !data.calendar.form_input.text().trim().is_empty() =>
            {
                KeyOutcome::Send(Msg::Calendar(CalendarMsg::Submit))
            }
            PanelKind::Calendar
                if key == Key::Enter
                    && data.calendar.pane == calendar::Pane::NewEvent
                    && data.calendar.new_event.focused.is_some() =>
            {
                KeyOutcome::Send(Msg::Calendar(CalendarMsg::SubmitNewEvent))
            }
            PanelKind::Weather if key == Key::Enter && data.weather_card.edit.is_some() => {
                KeyOutcome::Send(Msg::Weather(WeatherMsg::Save))
            }
            PanelKind::IpCalc => KeyOutcome::Panel,
            PanelKind::Update => data.update.key(key),
            PanelKind::Player => data.actions.player.key((key, shift, ctrl), paste),
            PanelKind::Music if matches!(key, Key::Left | Key::Right | Key::Home | Key::End) => seek_key(key, data)
                .map_or(KeyOutcome::Handled, |at| {
                    KeyOutcome::Send(Msg::Action(ActionMsg::Media(MediaCommand::Seek(at))))
                }),
            _ if matches!(key, Key::Tab | Key::Enter) => KeyOutcome::Panel,
            PanelKind::Calendar if data.calendar.pane == calendar::Pane::Connect => {
                if !data.calendar.busy && edit_key(&mut data.calendar.form_input, key, shift, ctrl, paste) {
                    data.calendar.form_error = None;
                }
                KeyOutcome::Handled
            }
            PanelKind::Calendar
                if data.calendar.pane == calendar::Pane::NewEvent && data.calendar.new_event.focused.is_some() =>
            {
                data.calendar.edit_key_with(|tb| edit_key(tb, key, shift, ctrl, paste));
                KeyOutcome::Handled
            }
            PanelKind::Weather if data.weather_card.edit.is_some() => {
                if let Some(city) = &mut data.weather_card.edit {
                    edit_key(city, key, shift, ctrl, paste);
                }
                KeyOutcome::Handled
            }
            PanelKind::Calculator => {
                edit_key(&mut data.tools.calculator.input, key, shift, ctrl, paste);
                KeyOutcome::Handled
            }
            PanelKind::Timer => {
                edit_key(&mut data.timer_custom, key, shift, ctrl, paste);
                KeyOutcome::Handled
            }
            _ if key == Key::Space => KeyOutcome::Panel,
            _ => KeyOutcome::Handled,
        }
    }

    pub fn typed(&mut self, kind: PanelKind, ch: char, data: &mut BarData) {
        if ch.is_control() {
            return;
        }
        let text = ch.to_string();
        match kind {
            PanelKind::Calendar => drop(calendar::typed(&mut data.calendar, &text)),
            PanelKind::Calculator => drop(data.tools.calculator.input.insert(&text)),
            PanelKind::IpCalc => {
                data.tools.ip.input.insert(&text);
                data.tools.ip.on_input_changed();
            }
            PanelKind::Player => data.actions.player.typed(&text),
            PanelKind::Timer => drop(data.timer_custom.insert(&text)),
            PanelKind::Weather => drop(weather::typed(&mut data.weather_card, &text)),
            _ => {}
        }
    }

    /// Takes "Copied!" back once its time is over.
    pub fn expire(&mut self, data: &mut BarData) -> bool {
        if self.copied_until.is_none_or(|at| Instant::now() < at) {
            return false;
        }
        self.copied_until = None;
        std::mem::take(&mut data.password.copied)
    }

    pub fn next_wake(&self) -> Option<Duration> {
        self.copied_until.map(|at| at.saturating_duration_since(Instant::now()))
    }
}

fn text(ui: &mut Ui<Msg>, s: &str, r: Rect, size: f32, weight: u16, color: Color, align: TextAlign) {
    ui.draw_text(s, r, &TextStyle::new(size, weight), color, TextOpts { align, ellipsis: true });
}

/// A clickable area with its own picture drawn by the caller. Returns true while hovered.
fn button(ui: &mut Ui<Msg>, key: &str, r: Rect, name: &str, action: Msg) -> bool {
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, name, action));
    if resp.focus_visible {
        let t = ui.theme();
        ui.stroke(r, 8.0, 2.0, t.accent);
    }
    resp.hovered || resp.pressed
}

/// A button with a hover background.
fn ghost(ui: &mut Ui<Msg>, key: &str, r: Rect, name: &str, action: Msg) -> bool {
    let hovered = button(ui, key, r, name, action);
    if hovered {
        let t = ui.theme();
        ui.fill(r, 8.0, t.hover);
    }
    hovered
}

/// The browser checkbox of the old popups with its label.
fn check_box(ui: &mut Ui<Msg>, r: Rect, label: &str, checked: bool, action: Msg, ink: Color) {
    let id = ui.make_id(label);
    let mut spec = Spec::clickable(Role::CheckBox, label, action);
    spec.checked = Some(checked);
    let resp = ui.widget(id, r, spec);
    let bx = Rect::new(r.x, r.y + (r.h - 16.0) / 2.0, 16.0, 16.0);
    if checked {
        ui.fill(bx, 3.0, Color::hex(0x0075ff, 1.0));
        lucide::draw(ui, Icon::Check, bx.inflate(-1.0), 13.0, Color::hex(0xffffff, 1.0));
    } else {
        ui.fill(bx, 3.0, Color::hex(0xffffff, 1.0));
        ui.stroke(bx, 3.0, 1.0, Color::hex(0x767676, 1.0));
    }
    if resp.focus_visible {
        let t = ui.theme();
        ui.stroke(bx.inflate(2.0), 4.0, 2.0, t.accent);
    }
    let label_r = Rect::new(bx.right() + 8.0, r.y, (r.w - 24.0).max(0.0), r.h);
    text(ui, label, label_r, 12.0, 400, ink, TextAlign::Start);
}

/// Header of the tool popups (icon, title, close). Returns the body below it.
fn tool_header(ui: &mut Ui<Msg>, r: Rect, icon: Icon, title: &str, close: Msg) -> Rect {
    let t = ui.theme();
    let head = Rect::new(r.x, r.y, r.w, 53.0);
    let body = Rect::new(r.x, head.bottom(), r.w, (r.h - head.h).max(0.0));
    if t.kind == ThemeKind::Dark {
        ui.clip(r, RADIUS, |ui| {
            ui.fill(head, 0.0, Color::hex(0x18181b, 0.96));
            ui.fill(body, 0.0, Color::hex(0x202022, 0.96));
        });
    }
    ui.fill(Rect::new(r.x, head.bottom() - 1.0, r.w, 1.0), 0.0, t.fill);
    ui.stroke(r, RADIUS, 1.0, t.accent_line);
    lucide::draw(ui, icon, Rect::new(r.x + 17.0, r.y + 18.0, 16.0, 16.0), 16.0, t.text);
    text(ui, title, Rect::new(r.x + 41.0, r.y, r.w - 90.0, 52.0), 13.0, 600, t.text, TextAlign::Start);
    let close_r = Rect::new(r.right() - 45.0, r.y + 12.0, 28.0, 28.0);
    let hovered = ghost(ui, "close", close_r, tr("Close popup"), close);
    lucide::draw(ui, Icon::X, close_r, 18.0, if hovered { t.text_strong } else { t.text_dim });
    body
}

/// A single-line field drawn with a caret. Its keys and characters arrive through `Popups`.
fn field(ui: &mut Ui<Msg>, inner: Rect, name: &str, tb: &mut TextBox, placeholder: &str, style: TextStyle) {
    let t = ui.theme();
    let id = ui.make_id(name);
    let takes_keys = !ui.is_disabled();
    let prefix =
        |ui: &mut Ui<Msg>, value: &str, chars: usize| ui.measure(&value[..char_to_byte(value, chars)], &style).x;
    let mut shift = (prefix(ui, tb.text(), tb.caret()) - inner.w).max(0.0);
    if takes_keys {
        ui.place_caret(id, inner, shift, tb, &style);
    }
    let mut spec: Spec<Msg> = Spec::focusable(Role::Edit, name);
    spec.cursor = Cursor::IBeam;
    spec.draggable = true;
    spec.value = Some(tb.text().to_string());
    ui.widget(id, inner, spec);
    let value = tb.text();
    let caret_x = prefix(ui, value, tb.caret());
    shift = (caret_x - inner.w).max(0.0);
    let line = ui.measure("Ag", &style).y;
    let top = inner.y + (inner.h - line) / 2.0;
    ui.clip(Rect::new(inner.x, inner.y, inner.w + 2.0, inner.h), 0.0, |ui| {
        let origin = inner.x - shift;
        let selected = tb.selection();
        if takes_keys && !selected.is_empty() {
            let (a, b) = (prefix(ui, value, selected.start), prefix(ui, value, selected.end));
            ui.fill(Rect::new(origin + a, top, b - a, line), 2.0, t.selection);
        }
        let opts = TextOpts { align: TextAlign::Start, ellipsis: value.is_empty() };
        if value.is_empty() {
            ui.draw_text(placeholder, inner, &style, t.text_dim, opts);
        } else {
            let width = ui.measure(value, &style).x.max(inner.w);
            ui.draw_text(value, Rect::new(origin, inner.y, width + 2.0, inner.h), &style, t.text, opts);
        }
        if takes_keys {
            ui.fill(Rect::new(origin + caret_x, top, 1.5, line), 0.0, t.text);
        }
    });
}

#[cfg(test)]
mod tests;
