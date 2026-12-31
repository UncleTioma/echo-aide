//! The empty-chat hub. Rendering only; workers and shared sources supply its data.
use super::icons::{GAMEPAD, MAP_PIN};
use super::{
    style::{self, hex, text, Palette},
    view::{ChatData, ChatView, Msg},
};
use echo_core::{
    hub::{self, Card, Edit, Size},
    i18n::tr,
    settings::Settings,
    widgets::{Load, Widget},
};
use echo_ui::{Point, Rect, Ui};
use std::{collections::HashMap, sync::mpsc::Receiver, time::Instant};

pub type AgendaKey = (u64, Option<std::time::Duration>, echo_core::ics::Date);

/// Main widgets of the empty chat: id, title, subtitle, icon, icon colour, tint.
pub const HOME: [(&str, &str, &str, char, u32, u32); 12] = [
    ("filesearch", "File Search", "Built-in index (<50 ms)", '\u{E721}', 0x38bdf8, 0x0ea5e9),
    ("timer", "Timers & Stopwatch", "Countdown, reminders", '\u{E823}', 0xc084fc, 0xa855f7),
    ("weather", "Weather", "City forecast", '\u{E706}', 0xfacc15, 0xeab308),
    ("news", "News & Articles", "Feed by topic", '\u{E8A1}', 0x2dd4bf, 0x14b8a6),
    ("currency", "Exchange Rates", "Currencies & Crypto", style::COINS, 0xfbbf24, 0xf59e0b),
    ("map", "Map", "OpenStreetMap", MAP_PIN, 0xf87171, 0xef4444),
    ("hardware", "System Monitor", "CPU, RAM, disks", '\u{E950}', 0x22d3ee, 0x06b6d4),
    ("calculator", "Calculator", "Instant math", '\u{E8EF}', 0x34d399, 0x10b981),
    ("projects", "IDE Projects", "VS Code, Cursor, AGY", style::CODE, 0xa78bfa, 0x8b5cf6),
    ("ipcalc", "IP Calculator", "CIDR, masks, subnets", '\u{E968}', 0x818cf8, 0x6366f1),
    ("password", "Passwords", "Generator & Passphrases", '\u{E8D7}', 0x34d399, 0x10b981),
    ("sudoku", "Sudoku", "9x9 puzzle", GAMEPAD, 0xf472b6, 0xec4899),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub big: String,
    pub note: String,
    pub rows: Vec<(String, String)>,
}

pub struct State {
    pub cards: Vec<Card>,
    pub name: String,
    pub account: String,
    pub account_loaded: bool,
    pub account_rx: Option<Receiver<String>>,
    pub agenda_key: Option<AgendaKey>,
    pub agenda_rx: Option<Receiver<(AgendaKey, Vec<echo_core::ics::Event>)>>,
    pub agenda: Option<Content>,
    pub editing: bool,
    pub visible: bool,
    pub offset: f32,
    pub max_scroll: f32,
    pub viewport: Rect,
    pub due: Option<Instant>,
    pub open: Option<&'static str>,
    pub external: HashMap<&'static str, Content>,
    pub tools: Vec<&'static str>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            cards: hub::defaults(),
            name: String::new(),
            account: String::new(),
            account_loaded: false,
            account_rx: None,
            agenda_key: None,
            agenda_rx: None,
            agenda: None,
            editing: false,
            visible: false,
            offset: 0.0,
            max_scroll: 0.0,
            viewport: Rect::default(),
            due: None,
            open: None,
            external: HashMap::new(),
            tools: hub::TOOLS.to_vec(),
        }
    }
}
impl State {
    pub fn configure(&mut self, settings: &Settings) {
        if self.cards != settings.hub_cards {
            self.cards = settings.hub_cards.clone();
            self.due = None;
        }
        self.name = settings.hub_name.clone();
        self.tools = hub::tools(&settings.enabled_home_widgets, &settings.home_widgets_order);
    }
}

fn appearance(id: &str) -> (&'static str, char, u32, u32, &'static str) {
    match id {
        "today" => ("Today", '\u{E787}', 0x38bdf8, 0x0ea5e9, "Connect a calendar"),
        "newyear" => ("New Year", '\u{E734}', 0xf472b6, 0xec4899, "Open calendar"),
        "limits" => ("AI limits", '\u{E950}', 0xf87171, 0xef4444, "Connect AI limits"),
        "music" => ("Now playing", '\u{E8D6}', 0xf472b6, 0xec4899, "Play music in your player"),
        other => {
            let widget = match other {
                "rates" => "currency",
                "system" => "hardware",
                _ => other,
            };
            let c = HOME.iter().find(|c| c.0 == widget).unwrap_or(&HOME[0]);
            let title = match other {
                "timer" => "Timer",
                "projects" => "Projects",
                "rates" => "Rates",
                "system" => "System",
                "news" => "News",
                _ => c.1,
            };
            let empty = match other {
                "weather" => "Pick a city",
                "timer" => "Start a timer",
                "projects" => "Choose project folders",
                "rates" => "Choose currencies",
                "system" => "Open system monitor",
                "news" => "Choose a news topic",
                "sudoku" => "Start a puzzle",
                _ => "Open",
            };
            (title, c.3, c.4, c.5, empty)
        }
    }
}
fn action(id: &str) -> Msg {
    match id {
        "today" | "newyear" => Msg::HubOpen("calendar"),
        "limits" => Msg::HubOpen("limits"),
        "music" => Msg::HubOpen("music"),
        "rates" => Msg::OpenWidget("currency"),
        "system" => Msg::OpenWidget("hardware"),
        other => Msg::OpenWidget(HOME.iter().find(|c| c.0 == other).map_or("timer", |c| c.0)),
    }
}
fn control(ui: &mut Ui<'_, Msg>, id: &str, label: &str, accessible: &str, r: Rect, msg: Msg, selected: bool) {
    let p = Palette::of(ui.theme());
    let hit = style::hit(ui, id, r, accessible, msg);
    ui.fill(
        r,
        7.0,
        if selected { ui.theme().accent.with_alpha(0.25) } else { p.tint(if hit.hovered { 0.16 } else { 0.08 }) },
    );
    style::centered(ui, label, r, text(11.0, 600), p.ink1);
    style::focus_ring(ui, &hit, 7.0);
}
fn content(widget: Option<&Widget>, now: i64) -> Content {
    let Some(widget) = widget else { return Content::default() };
    // Loading and failures keep an actionable empty state, never a fabricated value.
    let ready = matches!(
        widget,
        Widget::Weather { state: Load::Ready(_), .. }
            | Widget::Currency { state: Load::Ready(_), .. }
            | Widget::Hardware { state: Load::Ready(_), .. }
            | Widget::Projects { state: Load::Ready(_), .. }
            | Widget::News { state: Load::Ready(_), .. }
            | Widget::Timer { .. }
    );
    if !ready {
        return Content::default();
    }
    if let Widget::Currency { state: Load::Ready(rates), .. } = widget {
        if let Some(rate) = rates.items.iter().find(|r| r.code.eq_ignore_ascii_case(&rates.from)) {
            return Content {
                big: echo_core::widgets::format_money(rate.rate),
                note: format!("{} → {} · {}", rates.from, rates.to, rates.note),
                rows: Vec::new(),
            };
        }
    }
    if let Widget::Hardware { state: Load::Ready(hw) } = widget {
        if hw.ram_total_gb > 0.0 {
            return Content {
                big: format!("{:.0}%", 100.0 * hw.ram_used_gb / hw.ram_total_gb),
                note: format!("{} · {:.1} / {:.1} {}", tr("Memory"), hw.ram_used_gb, hw.ram_total_gb, tr("GB")),
                rows: Vec::new(),
            };
        }
    }
    let card = widget.card(now);
    Content {
        big: card.hero,
        note: card.note,
        rows: card.rows.into_iter().map(|r| (r.label, if r.detail.is_empty() { r.value } else { r.detail })).collect(),
    }
}
impl ChatView {
    pub(super) fn paint_home(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>, rect: Rect) {
        let p = Palette::of(ui.theme());
        self.hub.viewport = rect;
        let w = (rect.w - 40.0).clamp(200.0, 1100.0);
        let columns = if w >= 760.0 { 4 } else { 2 };
        let cw = (w - 8.0 * (columns as f32 - 1.0)) / columns as f32;
        let placements = hub::place(&self.hub.cards, columns);
        let rows = placements.iter().map(|p| p.row + p.height).max().unwrap_or(0);
        let spare: Vec<_> =
            hub::CATALOGUE.into_iter().filter(|id| !self.hub.cards.iter().any(|c| c.id == *id)).collect();
        let add_cols = (w / 165.0).floor().max(1.0) as usize;
        let add_h = if self.hub.editing { 24.0 + spare.len().div_ceil(add_cols) as f32 * 42.0 } else { 0.0 };
        let tool_cols = if columns == 4 { 6 } else { 3 };
        let total = 126.0 + rows as f32 * 172.0 + add_h + 52.0 + self.hub.tools.len().div_ceil(tool_cols) as f32 * 64.0;
        self.hub.max_scroll = (total - rect.h).max(0.0);
        self.hub.offset = self.hub.offset.clamp(0.0, self.hub.max_scroll);
        let x = rect.x + (rect.w - w) / 2.0;
        let top = rect.y + 18.0 - self.hub.offset;
        let (date, hour, minute) = hub::local_date((data.now / 1_000_000_000) as i64 + data.zone_secs);
        let date_string = format!("{:04}-{:02}-{:02}", date.year, date.month, date.day);
        let weekday = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
            [echo_core::calendar::weekday_monday_first(date.year, date.month, date.day)];
        let date_line = format!(
            "{}, {} {} · {hour:02}:{minute:02}",
            tr(weekday),
            tr(echo_core::calendar::month_name(date.month)),
            date.day
        )
        .to_uppercase();
        let name = hub::display_name(&self.hub.name, &self.hub.account);
        let hello = format!("{}{}", tr(hub::greeting(hour)), if name.is_empty() { "" } else { ", " });
        let hs = text(if w < 550.0 { 26.0 } else { 36.0 }, 700);
        let hw = style::width_of(ui, &hello, hs);
        let projects = data
            .widgets
            .get("hub:projects")
            .and_then(|w| match w {
                Widget::Projects { state: Load::Ready(p) } => Some(p.len()),
                _ => None,
            })
            .unwrap_or(0);
        let events = self.hub.external.get("today").map_or(0, |c| c.rows.len());
        let timer = self.hub.external.get("timer").is_some_and(|c| !c.big.is_empty());
        ui.clip(rect, 0.0, |ui| {
            style::sparkles(ui, Point::new(x + 9.0, top + 8.0), 18.0, ui.theme().accent);
            style::label(ui, &date_line, Rect::new(x + 26.0, top, w - 130.0, 18.0), text(12.0, 700), p.ink3);
            style::label(ui, &hello, Rect::new(x, top + 23.0, hw, 44.0), hs, p.ink1);
            style::label(ui, name, Rect::new(x + hw, top + 23.0, (w - hw).max(0.0), 44.0), hs, ui.theme().accent);
            style::label(
                ui,
                tr(hub::summary(events, projects, timer)),
                Rect::new(x, top + 73.0, w - 115.0, 23.0),
                text(15.0, 400),
                p.ink3,
            );
            control(
                ui,
                "customize",
                tr(if self.hub.editing { "Done" } else { "Customize" }),
                tr(if self.hub.editing { "Done" } else { "Customize" }),
                Rect::new(x + w - 100.0, top + 67.0, 100.0, 34.0),
                Msg::HubCustomize,
                self.hub.editing,
            );
            let grid_y = top + 118.0;
            for (i, (card, place)) in self.hub.cards.iter().zip(&placements).enumerate() {
                let r = Rect::new(
                    x + place.column as f32 * (cw + 8.0),
                    grid_y + place.row as f32 * 172.0,
                    place.width as f32 * (cw + 8.0) - 8.0,
                    place.height as f32 * 172.0 - 8.0,
                );
                ui.with_id(&card.id, |ui| {
                    let (title, glyph, color, tint, empty) = appearance(&card.id);
                    let color = if ui.theme().kind == echo_ui::ThemeKind::Light { hex(tint) } else { hex(color) };
                    let hit = style::hit(ui, "open", r, tr(title), action(&card.id));
                    ui.fill(r, 12.0, p.surface1);
                    style::gradient(ui, r, 12.0, hex(tint), [0.26, 0.09, 0.02]);
                    ui.stroke(r, 12.0, 1.0, hex(tint).with_alpha(if hit.hovered { 0.7 } else { 0.42 }));
                    let tile = Rect::new(r.x + 12.0, r.y + 12.0, 28.0, 28.0);
                    ui.fill(tile, 8.0, p.tint(0.07));
                    style::glyph(ui, glyph, tile.center(), 17.0, color);
                    style::label(
                        ui,
                        tr(title),
                        Rect::new(r.x + 50.0, r.y + 12.0, r.w - 62.0, 28.0),
                        text(13.0, 700),
                        p.ink1,
                    );
                    let key = format!("hub:{}", card.id);
                    let mut value = self
                        .hub
                        .external
                        .get(card.id.as_str())
                        .cloned()
                        .unwrap_or_else(|| content(data.widgets.get(&key), (data.now / 1_000_000) as i64));
                    if card.id == "newyear" {
                        value.big = hub::days_to_new_year(date).to_string();
                        value.note = tr("Days until New Year").into();
                    }
                    let inner = Rect::new(
                        r.x + 12.0,
                        r.y + 50.0,
                        r.w - 24.0,
                        r.h - 62.0 - if self.hub.editing { 42.0 } else { 0.0 },
                    );
                    ui.clip(inner, 0.0, |ui| {
                        let weather = data.widgets.get(&key).and_then(|w| match w {
                            Widget::Weather { state: Load::Ready(w), .. } => Some(w),
                            _ => None,
                        });
                        if let Some(weather) = weather.filter(|w| !w.hourly.is_empty()) {
                            let hours = hub::next_hours(&weather.hourly, &date_string, hour);
                            let count = hours.len().min(if place.width == 1 { 3 } else { 7 });
                            if count == 0 {
                                style::label(ui, tr("Open weather forecast"), inner, text(13.0, 500), p.ink3);
                            }
                            for (j, h) in hours.iter().take(count).enumerate() {
                                let col = inner.w / count as f32;
                                let hx = inner.x + j as f32 * col;
                                style::centered(
                                    ui,
                                    h.time.get(11..16).unwrap_or(""),
                                    Rect::new(hx, inner.y, col, 18.0),
                                    text(11.0, 400),
                                    p.ink3,
                                );
                                let emoji = crate::shell::popups::weather::emoji(h.code, h.is_day);
                                let lang = if echo_core::i18n::language() == echo_core::i18n::Language::Uk {
                                    "uk"
                                } else {
                                    "en"
                                };
                                let description = format!(
                                    "{}: {}, {:.0}°",
                                    h.time.get(11..16).unwrap_or(""),
                                    echo_brain::feeds::weather::condition(h.code, lang),
                                    h.temp
                                );
                                let hour_id = ui.make_id(&format!("hour-{j}"));
                                ui.a11y_text(
                                    hour_id,
                                    echo_ui::Role::Text,
                                    &description,
                                    Rect::new(hx, inner.y, col, 82.0),
                                );
                                style::centered(
                                    ui,
                                    emoji,
                                    Rect::new(hx, inner.y + 24.0, col, 28.0),
                                    text(22.0, 400),
                                    color,
                                );
                                style::centered(
                                    ui,
                                    &format!("{:.0}°", h.temp),
                                    Rect::new(hx, inner.y + 58.0, col, 24.0),
                                    text(16.0, 700),
                                    p.ink1,
                                );
                            }
                        } else if !value.rows.is_empty() {
                            for (j, (label, note)) in value.rows.iter().take((inner.h / 52.0) as usize).enumerate() {
                                let row = Rect::new(inner.x, inner.y + j as f32 * 52.0, inner.w, 46.0);
                                ui.fill(row, 10.0, p.tint(0.04));
                                ui.stroke(row, 10.0, 1.0, p.tint(0.06));
                                style::label(
                                    ui,
                                    label,
                                    Rect::new(row.x + 10.0, row.y + 5.0, row.w - 20.0, 18.0),
                                    text(12.0, 600),
                                    p.ink1,
                                );
                                style::label(
                                    ui,
                                    note,
                                    Rect::new(row.x + 10.0, row.y + 24.0, row.w - 20.0, 16.0),
                                    text(11.0, 400),
                                    p.ink3,
                                );
                            }
                        } else if !value.big.is_empty() {
                            style::label(
                                ui,
                                &value.big,
                                Rect::new(inner.x, inner.bottom() - 63.0, inner.w, 40.0),
                                text(32.0, 700),
                                color,
                            );
                            style::label(
                                ui,
                                &value.note,
                                Rect::new(inner.x, inner.bottom() - 22.0, inner.w, 22.0),
                                text(11.0, 400),
                                p.ink3,
                            );
                        } else {
                            style::label(
                                ui,
                                if value.note.is_empty() { tr(empty) } else { &value.note },
                                inner,
                                text(13.0, 500),
                                p.ink3,
                            );
                        }
                    });
                    style::focus_ring(ui, &hit, 12.0);
                    if self.hub.editing {
                        let bar = Rect::new(r.x + 6.0, r.bottom() - 46.0, r.w - 12.0, 40.0);
                        ui.fill(bar, 10.0, p.surface1);
                        ui.stroke(bar, 10.0, 1.0, p.tint(0.18));
                        let bw = (bar.w - 12.0) / 7.0;
                        for j in 0..7 {
                            let (label, name, msg, selected) = match j {
                                0 => ("‹", tr("Move earlier"), Msg::HubEdit(Edit::Move(i, false)), false),
                                1 => ("›", tr("Move later"), Msg::HubEdit(Edit::Move(i, true)), false),
                                6 => ("×", tr("Remove card"), Msg::HubEdit(Edit::Remove(i)), false),
                                _ => {
                                    let size = Size::ALL[j - 2];
                                    (
                                        size.label(),
                                        tr(size.label()),
                                        Msg::HubEdit(Edit::Resize(i, size)),
                                        card.size == size,
                                    )
                                }
                            };
                            control(
                                ui,
                                &format!("edit-{j}"),
                                label,
                                &format!("{}: {}", tr(title), name),
                                Rect::new(bar.x + 3.0 + j as f32 * (bw + 1.0), bar.y + 6.0, bw, 28.0),
                                msg,
                                selected,
                            );
                        }
                    }
                });
            }
            let mut y = grid_y + rows as f32 * 172.0 + 10.0;
            if self.hub.editing {
                style::label(ui, tr("Add a card"), Rect::new(x, y, w, 20.0), text(12.0, 700), p.ink3);
                y += 24.0;
                for (i, id) in spare.iter().enumerate() {
                    let r = Rect::new(x + (i % add_cols) as f32 * 165.0, y + (i / add_cols) as f32 * 42.0, 157.0, 34.0);
                    let title = tr(appearance(id).0);
                    control(
                        ui,
                        &format!("add-{id}"),
                        &format!("+ {title}"),
                        &format!("{}: {title}", tr("Add a card")),
                        r,
                        Msg::HubEdit(Edit::Add((*id).into())),
                        false,
                    );
                }
                y += spare.len().div_ceil(add_cols) as f32 * 42.0;
            }
            ui.fill(Rect::new(x, y, w, 1.0), 0.0, p.tint(0.08));
            y += 14.0;
            style::label(ui, &tr("Tools").to_uppercase(), Rect::new(x, y, w, 18.0), text(11.0, 700), p.ink4);
            y += 26.0;
            let tw = (w - 8.0 * (tool_cols as f32 - 1.0)) / tool_cols as f32;
            for (i, id) in self.hub.tools.iter().enumerate() {
                let r = Rect::new(x + (i % tool_cols) as f32 * (tw + 8.0), y + (i / tool_cols) as f32 * 64.0, tw, 56.0);
                let c = HOME.iter().find(|c| c.0 == *id).unwrap_or(&HOME[0]);
                let hit = style::hit(ui, id, r, tr(c.1), Msg::OpenWidget(c.0));
                ui.fill(r, 12.0, p.surface1);
                style::gradient(ui, r, 12.0, hex(c.5), [0.2, 0.07, 0.02]);
                ui.stroke(r, 12.0, 1.0, hex(c.5).with_alpha(0.42));
                style::glyph(
                    ui,
                    c.3,
                    Point::new(r.x + 20.0, r.center().y),
                    18.0,
                    if ui.theme().kind == echo_ui::ThemeKind::Light { hex(c.5) } else { hex(c.4) },
                );
                style::label(ui, tr(c.1), Rect::new(r.x + 38.0, r.y, r.w - 44.0, r.h), text(12.0, 700), p.ink1);
                style::focus_ring(ui, &hit, 12.0);
            }
        });
    }
}

/// Windowless preview only: fixture data never reaches the live hub or its caches.
pub fn sample(view: &mut ChatView, live: &mut HashMap<String, Widget>, editing: bool) {
    view.hub.name = "Morgan".into();
    view.hub.editing = editing;
    let rows = |items: &[(&str, &str)]| Content {
        rows: items.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect(),
        ..Content::default()
    };
    view.hub.external.insert(
        "today",
        rows(&[("Library visit", "09:30"), ("Design review", "12:15"), ("Walk by the river", "17:00")]),
    );
    view.hub.external.insert("projects", rows(&[("field-notes", "Rust"), ("garden-journal", "VS Code")]));
    view.hub.external.insert("timer", Content { big: "07:25".into(), note: "Bread".into(), rows: Vec::new() });
    view.hub
        .external
        .insert("rates", Content { big: "42.15".into(), note: "USD → UAH · fixture".into(), rows: Vec::new() });
    view.hub.external.insert("system", Content { big: "34%".into(), note: "8.2 / 24 GB".into(), rows: Vec::new() });
    view.hub.external.insert(
        "news",
        rows(&[
            ("A new observatory opens its doors", "Science · fixture"),
            ("City gardens welcome winter visitors", "Local · fixture"),
        ]),
    );
    let hourly = (12..=23)
        .map(|hour| hub::Hour {
            time: format!("2026-12-26T{hour:02}:00"),
            temp: 7.0 + (hour % 4) as f64,
            code: if hour % 3 == 0 { 0 } else { 3 },
            is_day: hour < 17,
        })
        .collect();
    live.insert(
        "hub:weather".into(),
        Widget::Weather {
            city: Some("Bristol".into()),
            state: Load::Ready(echo_core::widgets::Weather {
                city: "Bristol".into(),
                temp: 7.0,
                min: 5.0,
                max: 11.0,
                hourly,
                ..Default::default()
            }),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Input, RecordingCanvas, Session, Theme};

    #[test]
    fn edit_controls_are_named_focusable_and_above_the_card_hit() {
        let live = HashMap::new();
        let data = ChatData {
            messages: Vec::new(),
            headers: &[],
            current: "fixture",
            revision: 0,
            streaming: false,
            can_continue: false,
            provider: "",
            model: String::new(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &live,
        };
        for theme in [Theme::dark(), Theme::light(), Theme::midnight()] {
            for width in [480.0, 1470.0] {
                let mut view = ChatView::default();
                view.hub.editing = true;
                let mut session = Session::<Msg>::new();
                session.run(
                    &mut RecordingCanvas::new(),
                    &theme,
                    1.0,
                    &Input::default(),
                    Rect::new(0.0, 0.0, width, 1048.0),
                    |ui| {
                        view.view(ui, &data);
                    },
                );
                let hits = &session.frame().hits;
                for action in [
                    Msg::HubCustomize,
                    Msg::HubEdit(Edit::Move(0, false)),
                    Msg::HubEdit(Edit::Resize(0, Size::Large)),
                    Msg::HubEdit(Edit::Remove(0)),
                    Msg::HubEdit(Edit::Add("music".into())),
                ] {
                    let hit = hits.iter().find(|h| h.action.as_ref() == Some(&action)).expect("control is recorded");
                    assert!(hit.focusable && !hit.name.is_empty());
                    let at = hit.rect.center();
                    let top = hits.iter().rev().find(|h| h.rect.contains(at));
                    assert_eq!(top.and_then(|h| h.action.as_ref()), Some(&action));
                }
                assert!(view.hub.max_scroll > 0.0 || width > 1000.0);
            }
        }
    }

    #[test]
    fn loading_and_failed_widgets_never_become_sample_numbers() {
        assert_eq!(content(None, 0), Content::default());
        for state in [Load::Loading, Load::Failed("fixture failure".into())] {
            assert_eq!(content(Some(&Widget::Hardware { state }), 0), Content::default());
        }
        let settings = Settings { enabled_home_widgets: Vec::new(), hub_cards: Vec::new(), ..Default::default() };
        let mut state = State::default();
        state.configure(&settings);
        assert!(state.cards.is_empty() && state.tools.is_empty());
    }
}
