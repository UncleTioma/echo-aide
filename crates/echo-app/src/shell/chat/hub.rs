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

#[path = "hub_art.rs"]
pub(super) mod art;
#[path = "hub_drag.rs"]
mod drag;
#[path = "hub_layout.rs"]
mod layout;
#[path = "hub_player_choice.rs"]
mod player_choice;
#[path = "hub_rates_choice.rs"]
mod rates_choice;
pub(super) use drag::Layer;
use layout::palette;
pub(super) use layout::palette as window_palette;
pub use player_choice::sample_chooser;

pub type AgendaKey = (u64, Option<std::time::Duration>, echo_core::ics::Date, echo_core::i18n::Language);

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
    pub music: Option<crate::shell::actions_view::MusicView>,
    pub media: Option<echo_core::bar_actions::MediaCommand>,
    pub cards: Vec<Card>,
    pub rates_choice: hub::RatesChoice,
    pub rates_rx: Option<Receiver<(Settings, echo_core::widgets::Rates)>>,
    pub rates_choosing: bool,
    pub pending_rates: Option<hub::RatesChoice>,
    pub rate_select: [echo_ui::SelectState; 6],
    pub player: hub::PlayerChoice,
    pub player_picker: crate::shell::player_picker::PlayerPicker,
    pub player_icon: Option<echo_ui::ImageId>,
    pub(super) drag: Option<drag::Held>,
    pub(super) hits: HashMap<echo_ui::WidgetId, (String, Rect)>,
    pub(super) layers: Vec<Layer>,
    pub(super) pending_order: Option<Vec<Card>>,
    pub(super) edge_tick: bool,
    pub(super) spring: Option<echo_motion::Spring>,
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
    pub system_due: Option<Instant>,
    pub open: Option<&'static str>,
    pub external: HashMap<&'static str, Content>,
    pub downloads: echo_core::downloads::DownloadsData,
    pub tools: Vec<&'static str>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            music: None,
            media: None,
            cards: hub::defaults(),
            rates_choice: hub::RatesChoice::default(),
            rates_rx: None,
            rates_choosing: false,
            pending_rates: None,
            rate_select: Default::default(),
            player: hub::PlayerChoice::default(),
            player_picker: crate::shell::player_picker::PlayerPicker::default(),
            player_icon: None,
            drag: None,
            hits: HashMap::new(),
            layers: Vec::new(),
            pending_order: None,
            edge_tick: false,
            spring: echo_motion::bar::BarMotionPrefs::default().resolve(false).app_slot,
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
            system_due: None,
            open: None,
            external: HashMap::new(),
            downloads: echo_core::downloads::DownloadsData::default(),
            tools: hub::TOOLS.to_vec(),
        }
    }
}
impl State {
    pub fn configure(&mut self, settings: &Settings) {
        if self.cards != settings.hub_cards_8a {
            self.due = None;
        }
        if self.rates_choice != settings.hub_rates {
            self.due = None;
        }
        self.rates_choice = settings.hub_rates.clone();
        if self.player != settings.hub_player {
            self.player = settings.hub_player.clone();
            self.player_icon = None;
        }
        if self.cards != settings.hub_cards_8a {
            self.cancel_drag();
            self.cards = settings.hub_cards_8a.clone();
            self.due = None;
        }
        self.name = settings.hub_name.clone();
        self.tools = hub::tools(&settings.enabled_home_widgets, &settings.home_widgets_order);
    }
}

fn appearance(id: &str) -> (&'static str, char, u32, u32, &'static str) {
    match id {
        "today" => ("Today", '\u{E787}', 0x38bdf8, 0x0ea5e9, "Connect a calendar"),
        "limits" => ("AI limits", '\u{E950}', 0xf87171, 0xef4444, "Connect AI limits"),
        "forecast" => ("Next 5 days", '\u{E706}', 0x9eafd0, 0x9eafd0, "Open weather forecast"),
        "clipboard" => ("Clipboard board", '\u{E77F}', 0x9eafd0, 0x9eafd0, "Open clipboard history"),
        "recorder" => ("Recorder", '\u{E720}', 0x9eafd0, 0x9eafd0, "Open recordings"),
        "map" => ("Map", MAP_PIN, 0x9eafd0, 0x9eafd0, "Open map"),
        "speedtest" => ("Speed test", '\u{E968}', 0x9eafd0, 0x9eafd0, "Test speed"),
        "downloads" => ("Downloads", '\u{E896}', 0x9eafd0, 0x9eafd0, "No files in Downloads"),
        "music" => ("Now playing", '\u{E8D6}', 0xf472b6, 0xec4899, "Open player"),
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
                "system" => "This PC",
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
                "sudoku" => "Play →",
                _ => "Open",
            };
            (title, c.3, c.4, c.5, empty)
        }
    }
}
fn action(id: &str) -> Msg {
    match id {
        "today" => Msg::HubOpen("calendar"),
        "limits" => Msg::HubOpen("limits"),
        "music" => Msg::HubOpen("music"),
        "recorder" => Msg::HubOpen("recorder"),
        "clipboard" => Msg::HubOpen("clipboard"),
        "speedtest" => Msg::HubOpen("speedtest"),
        "downloads" => Msg::HubOpen("downloads"),
        "forecast" => Msg::OpenWidget("weather"),
        "rates" => Msg::OpenWidget("currency"),
        "system" => Msg::OpenWidget("hardware"),
        other => Msg::OpenWidget(HOME.iter().find(|c| c.0 == other).map_or("timer", |c| c.0)),
    }
}
fn control(ui: &mut Ui<'_, Msg>, id: &str, label: &str, accessible: &str, r: Rect, msg: Msg, selected: bool) {
    let p = palette(ui);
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
        if rates.amount == 1.0 && rates.headline.is_empty() {
            return Content {
                big: rates
                    .items
                    .iter()
                    .find(|r| r.code == rates.from && (r.quote.is_empty() || r.quote == rates.to))
                    .map_or_else(|| "—".into(), |r| echo_core::hub::format_rate(r.rate)),
                note: format!("{} → {} · {}", rates.from, rates.to, rates.note),
                rows: rates.rows.iter().skip(1).cloned().collect(),
            };
        }
        if let Some(rate) = rates.items.iter().find(|r| r.code.eq_ignore_ascii_case(&rates.from)) {
            return Content {
                big: echo_core::hub::format_rate(rate.rate),
                note: format!("{} → {} · {}", rates.from, rates.to, rates.note),
                rows: rates
                    .items
                    .iter()
                    .filter(|r| !r.code.eq_ignore_ascii_case(&rates.from))
                    .map(|r| {
                        let to = if r.quote.is_empty() { &rates.to } else { &r.quote };
                        (format!("{} → {to}", r.code), echo_core::hub::format_rate(r.rate))
                    })
                    .collect(),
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
pub(super) fn calendar_content(connected: bool, agenda: Option<Content>) -> Content {
    if connected {
        agenda.unwrap_or_else(|| Content { note: tr("No events today").into(), ..Content::default() })
    } else {
        Content::default()
    }
}

/// Windowless preview only: fixture data never reaches the live hub or its caches.
pub fn sample(view: &mut ChatView, live: &mut HashMap<String, Widget>, editing: bool) {
    view.hub.name = "Morgan".into();
    view.hub.cards = [
        "today",
        "projects",
        "news",
        "rates",
        "system",
        "limits",
        "timer",
        "music",
        "forecast",
        "clipboard",
        "recorder",
        "sudoku",
        "map",
        "speedtest",
        "downloads",
    ]
    .into_iter()
    .map(|id| Card { id: id.into(), size: Size::Small })
    .collect();
    view.hub.music = Some(crate::shell::actions_view::MusicView {
        title: "Night Walk".into(),
        artist: "Echo Ensemble".into(),
        playing: true,
        can_play_pause: true,
        can_prev: true,
        can_next: true,
        cover: None,
        progress: None,
        duration_ms: 0,
        can_seek: false,
    });
    view.hub.editing = editing;
    let rows = |items: &[(&str, &str)]| Content {
        rows: items.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect(),
        ..Content::default()
    };
    view.hub.external.insert("music", rows(&[("Night Walk", "Echo Ensemble")]));
    view.hub.external.insert("today", Content { note: tr("No events today").into(), ..Content::default() });
    view.hub.external.insert("projects", rows(&[("field-notes", "Rust"), ("garden-journal", "VS Code")]));
    view.hub.external.insert("timer", Content { big: "07:25".into(), note: "Bread".into(), rows: Vec::new() });
    view.hub.external.insert(
        "rates",
        Content {
            big: "42.15".into(),
            note: "USD → UAH · NBU · 2026-12-26".into(),
            rows: vec![
                ("EUR → UAH".into(), "44.20".into()),
                ("BTC → USD".into(), echo_core::hub::format_rate(90_000.0)),
            ],
        },
    );
    view.hub.external.insert("system", Content { big: "34%".into(), note: "8.2 / 24 GB".into(), rows: Vec::new() });
    view.hub.external.insert(
        "news",
        rows(&[
            ("Observatory opens", "Science · fixture"),
            ("City gardens welcome winter visitors", "Local · fixture"),
            ("A spacecraft begins its next journey", "Science · fixture"),
            ("New trails open this weekend", "Local · fixture"),
        ]),
    );
    live.insert(
        "hub:system".into(),
        Widget::Hardware {
            state: Load::Ready(echo_core::widgets::Hardware {
                cpu: 12.0,
                ram_used_gb: 10.08,
                ram_total_gb: 24.0,
                disks: vec![("C:".into(), 74.0, 100.0)],
            }),
        },
    );
    view.hub
        .external
        .insert("limits", rows(&[("Claude · 5 hours", "38%"), ("Claude · week", "54%"), ("ChatGPT · week", "81%")]));
    view.hub
        .external
        .insert("recorder", Content { big: "42:18".into(), note: "Meeting · Dec 25".into(), rows: vec![] });
    view.hub.external.insert("speedtest", Content { big: "312".into(), note: "Mbit/s · fixture".into(), rows: vec![] });
    view.hub.external.insert(
        "clipboard",
        rows(&[("Meeting link for Saturday", ""), ("Shopping: tangerines, candles", ""), ("Franka Street 12", "")]),
    );
    {
        use echo_core::downloads::{DownloadFile, DownloadsData, DownloadsStatus, FileKind};
        let now_ms = 1_766_750_400_000_i64;
        let dl = |name: &str, mins_ago: i64, size: u64, kind: FileKind| DownloadFile {
            name: name.into(),
            path: format!(r"C:\Users\you\Downloads\{name}"),
            size,
            modified_ms: now_ms - mins_ago * 60_000,
            kind,
        };
        view.hub.downloads = DownloadsData {
            status: DownloadsStatus::Ready,
            folder: Some(r"C:\Users\you\Downloads".into()),
            now_ms,
            files: vec![
                dl("quarterly-report-2026-final.pdf", 4, 2_450_000, FileKind::Document),
                dl("budget-overview.xlsx", 28, 384_000, FileKind::Spreadsheet),
                dl("mountain-sunrise.png", 95, 4_120_000, FileKind::Image),
                dl("release-notes-draft.docx", 180, 92_400, FileKind::Document),
            ],
        };
    }
    let hourly = (12..=23)
        .map(|hour| hub::Hour {
            time: format!("2026-12-26T{hour:02}:00"),
            temp: 7.0 + (hour % 4) as f64,
            code: [0, 2, 61, 3][hour as usize % 4],
            is_day: hour < 17,
        })
        .collect();
    live.insert(
        "hub:weather".into(),
        Widget::Weather {
            city: Some("Bristol".into()),
            state: Load::Ready(echo_core::widgets::Weather {
                sky: hub::SkyData {
                    utc_offset_seconds: Some(0),
                    latitude: Some(51.45),
                    longitude: Some(-0.12),
                    sunrise: "2026-12-26T08:15".into(),
                    sunset: "2026-12-26T16:05".into(),
                    code: Some(2),
                    daily: (26..=31)
                        .map(|day| hub::Day {
                            date: format!("2026-12-{day}"),
                            min: (day - 30) as f64,
                            max: (day - 27) as f64,
                            code: if day % 2 == 0 { 3 } else { 0 },
                        })
                        .collect(),
                },
                city: "Bristol".into(),
                condition: tr("Partly cloudy").into(),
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
    fn window_background_matches_the_hub_and_edge_tabs_show_only_with_drawer() {
        use echo_ui::DrawOp;
        let live = HashMap::new();
        let data = ChatData {
            messages: vec![],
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
        for (theme, background) in
            [(Theme::dark(), 0x1b1d25), (Theme::light(), 0xf2f3f7), (Theme::midnight(), 0x101a2e)]
        {
            for drawer in [false, true] {
                let mut view = ChatView::default();
                if drawer {
                    view.side = Some(super::super::drawer::PanelTab::Sudoku);
                }
                let mut canvas = RecordingCanvas::new();
                let mut session = Session::new();
                let bounds = Rect::new(0.0, 0.0, 980.0, 698.0);
                session.run(&mut canvas, &theme, 1.0, &Input::default(), bounds, |ui| {
                    view.view(ui, &data);
                });
                let fill = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::FillRRect { rect, color, .. } if *rect == bounds => Some(*color),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(fill, hex(background));
                assert!(view.hub.visible);
                let hits = &session.frame().hits;
                let has_tab = |left: bool, label: &str| {
                    hits.iter().any(|h| h.action == Some(Msg::ToggleSide(left)) && h.name == tr(label) && h.focusable)
                };
                assert_eq!((has_tab(true, "Widgets (left)"), has_tab(false, "Widgets (right)")), (drawer, drawer));
                if !drawer {
                    assert!(!hits.iter().any(|h| matches!(h.action, Some(Msg::ToggleSide(_)))));
                    assert!(!session
                        .frame()
                        .a11y_nodes
                        .iter()
                        .any(|n| { n.name == tr("Widgets (left)") || n.name == tr("Widgets (right)") }));
                    view.history_open = true;
                    let mut history = Session::new();
                    history.run(&mut RecordingCanvas::new(), &theme, 1.0, &Input::default(), bounds, |ui| {
                        view.view(ui, &data);
                    });
                    assert!(!history.frame().hits.iter().any(|h| matches!(h.action, Some(Msg::ToggleSide(_)))));
                }
            }
        }
    }

    #[test]
    fn hourly_strip_and_default_page_gaps_are_balanced() {
        use echo_ui::DrawOp;
        let mut view = ChatView::default();
        let mut live = HashMap::new();
        sample(&mut view, &mut live, false);
        view.hub.cards = hub::defaults();
        let data = ChatData {
            messages: vec![],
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
        for height in [698.0, 898.0, 498.0] {
            for offset in [0.0, f32::MAX] {
                view.hub.offset = offset;
                let mut canvas = RecordingCanvas::new();
                let mut session = Session::new();
                session.run(
                    &mut canvas,
                    &Theme::dark(),
                    1.5,
                    &Input::default(),
                    Rect::new(0.0, 0.0, 980.0, height),
                    |ui| {
                        view.view(ui, &data);
                    },
                );
                let strip = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::FillRRect { rect, radius, .. } if *radius == 14.0 && rect.h == 82.0 => Some(*rect),
                        _ => None,
                    })
                    .expect("hourly strip");
                let hour = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::Text { text, rect, .. } if text == "12:00" => Some(*rect),
                        _ => None,
                    })
                    .unwrap();
                let temp = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::Text { text, rect, .. }
                            if text == "7\u{b0}" && rect.y > hour.y && rect.bottom() < strip.bottom() =>
                        {
                            Some(*rect)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert!(((hour.y - strip.y) - (strip.bottom() - temp.bottom())).abs() < 0.1);
                let sky = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::PushClip { rect, radius } if *radius == 20.0 => Some(*rect),
                        _ => None,
                    })
                    .unwrap();
                let command = session.frame().hits.iter().find(|h| h.role == echo_ui::Role::Edit).unwrap().rect;
                let bar = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::FillRRect { rect, radius, .. }
                            if *radius > 0.0 && rect.contains(command.center()) && rect.w > 900.0 =>
                        {
                            Some(*rect)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert!(((sky.y + view.hub.offset - bar.bottom()) - sky.x).abs() < 0.1);
                assert!((sky.bottom() - strip.bottom() - 12.0).abs() < 0.1);
                let greeting = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::Text { text, rect, .. } if text.starts_with(tr(hub::greeting(0))) => Some(*rect),
                        _ => None,
                    })
                    .expect("greeting");
                assert!((greeting.y - sky.y - 34.0).abs() < 0.1);
                let grid_h = 324.0;
                let expanded_sky = height - bar.bottom() - 16.0 - 12.0 - 52.0 - grid_h;
                assert_eq!(view.hub.max_scroll > 0.0, expanded_sky < 200.0);
                if expanded_sky >= 200.0 {
                    assert!((sky.h - expanded_sky).abs() < 0.1);
                } else {
                    assert_eq!(sky.h, 200.0);
                }
                let bottom = view.hub.hits.values().map(|(_, r)| r.bottom()).fold(0.0, f32::max);
                let footer = session.frame().hits.iter().find(|h| h.action == Some(Msg::HubCustomize)).unwrap().rect;
                assert!((height - footer.bottom() - sky.x).abs() < 0.1);
                let mut ys: Vec<_> = view.hub.hits.values().map(|(_, r)| r.y).collect();
                ys.sort_by(f32::total_cmp);
                ys.dedup_by(|a, b| (*a - *b).abs() < 0.1);
                let row_gap = ys[1] - (ys[0] + view.hub.hits.values().next().unwrap().1.h);
                assert!((row_gap - 10.0).abs() < 0.1);
                for pair in ys.windows(2) {
                    assert!(((pair[1] - (pair[0] + view.hub.hits.values().next().unwrap().1.h)) - 10.0).abs() < 0.1);
                }
                if offset > 0.0 || view.hub.max_scroll == 0.0 {
                    assert!((footer.y - bottom - row_gap).abs() < 0.1);
                } else {
                    assert!(bottom > view.hub.viewport.bottom());
                }
                let rates = view.hub.hits.values().find(|(name, _)| name == "rates").unwrap().1;
                let stub: Vec<_> = canvas
                    .ops
                    .iter()
                    .filter_map(|op| match op {
                        DrawOp::Text { text, rect, .. } if text == "EUR → UAH" || text == "BTC → USD" => {
                            Some(*rect)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(((stub[0].y - rates.y) - (rates.bottom() - stub[1].bottom())).abs() < 0.1);
            }
        }
    }

    #[test]
    fn recorded_card_bodies_have_equal_vertical_insets() {
        use echo_ui::DrawOp;
        for variant in 0..3 {
            let short = variant > 0;
            for width in [480.0, 980.0] {
                let mut view = ChatView::default();
                let mut live = HashMap::new();
                sample(&mut view, &mut live, false);
                view.hub.external.insert(
                    "today",
                    Content {
                        rows: vec![
                            ("Planning".into(), "09:00".into()),
                            ("Review".into(), "12:00".into()),
                            ("Walk".into(), "17:00".into()),
                        ],
                        ..Content::default()
                    },
                );
                view.hub.external.insert(
                    "music",
                    Content { rows: vec![("Fixture track".into(), "Fixture artist".into())], ..Content::default() },
                );
                if short {
                    for value in view.hub.external.values_mut() {
                        value.rows.truncate(1);
                        if let Some((line, _)) = value.rows.first_mut() {
                            *line = "Short".into();
                        }
                        if variant == 2 {
                            *value = Content::default();
                        }
                    }
                    live.clear();
                }
                let data = ChatData {
                    messages: vec![],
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
                let mut canvas = RecordingCanvas::new();
                Session::new().run(
                    &mut canvas,
                    &Theme::dark(),
                    1.5,
                    &Input::default(),
                    Rect::new(0.0, 0.0, width, 698.0),
                    |ui| {
                        view.view(ui, &data);
                    },
                );
                for (name, card) in view.hub.hits.values() {
                    if name == "sudoku" {
                        continue;
                    }
                    let (start, inner) = canvas
                        .ops
                        .iter()
                        .enumerate()
                        .find_map(|(i, op)| {
                            if let DrawOp::PushClip { rect, radius } = op {
                                if *radius == 0.0
                                    && !(name == "music" && *rect == art::record_rect(*card))
                                    && rect.x > card.x
                                    && rect.right() < card.right()
                                    && rect.y >= card.y
                                    && rect.bottom() <= card.bottom()
                                {
                                    return Some((i + 1, *rect));
                                }
                            }
                            None
                        })
                        .unwrap_or_else(|| panic!("body clip: {name}"));
                    let mut top = f32::MAX;
                    let mut bottom = f32::MIN;
                    for op in &canvas.ops[start..] {
                        let bounds = match op {
                            DrawOp::PopClip => break,
                            DrawOp::Text { text, rect, .. } | DrawOp::Serif { text, rect, .. } if !text.is_empty() => {
                                Some((rect.y, rect.bottom()))
                            }
                            DrawOp::FillRRect { rect, .. } => Some((rect.y, rect.bottom())),
                            DrawOp::Arc { center, radius, width, .. } => {
                                Some((center.y - radius - width / 2.0, center.y + radius + width / 2.0))
                            }
                            _ => None,
                        };
                        if let Some((a, b)) = bounds {
                            top = top.min(a);
                            bottom = bottom.max(b);
                        }
                    }
                    assert!(top.is_finite() && top < bottom, "content: {name}");
                    assert!(
                        (top - inner.y).abs() < 0.1 && (bottom - inner.bottom()).abs() < 0.1,
                        "natural bounds: {name}, short={short}, {top}..{bottom}, {inner:?}"
                    );
                    let body_top = card.y
                        + if name == "today" && card.w >= 270.0 {
                            8.0
                        } else if name == "news" {
                            30.5
                        } else if name == "clipboard" {
                            48.0
                        } else if name == "map" {
                            14.0
                        } else {
                            34.0
                        };
                    assert!(
                        ((top - body_top) - (card.bottom() - 14.0 - bottom)).abs() < 0.1,
                        "balanced insets: {name}, short={short}"
                    );
                }
            }
        }
    }

    #[test]
    fn newspaper_spacing_follows_measured_headline_height() {
        use echo_ui::DrawOp;
        for (headline, available, expected) in [
            ("Short news", 5, 4),
            ("A new observatory opens its doors to visitors", 5, 3),
            ("Short news", 2, 2),
            ("Short news", 1, 1),
            ("A new observatory opens its doors to visitors", 2, 2),
        ] {
            let mut view = ChatView::default();
            let mut live = HashMap::new();
            sample(&mut view, &mut live, false);
            view.hub.cards = hub::defaults();
            view.hub.external.insert(
                "news",
                Content {
                    rows: (0..available)
                        .map(|i| (if i == 0 { headline.into() } else { format!("Further {i}") }, String::new()))
                        .collect(),
                    ..Content::default()
                },
            );
            let data = ChatData {
                messages: vec![],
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
            let mut canvas = RecordingCanvas::new();
            Session::new().run(
                &mut canvas,
                &Theme::dark(),
                1.5,
                &Input::default(),
                Rect::new(0.0, 0.0, 980.0, 698.0),
                |ui| {
                    view.view(ui, &data);
                },
            );
            let card = view.hub.hits.values().find(|(name, _)| name == "news").unwrap().1;
            let stories: Vec<_> = canvas
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Serif { text, rect, .. } if text == headline || text.starts_with("Further ") => Some(*rect),
                    _ => None,
                })
                .collect();
            assert_eq!(stories.len(), expected);
            let close = |a: f32, b: f32| assert!((a - b).abs() < 0.01, "{headline}: {a} != {b}");
            assert_eq!(stories[0].h > 30.0, headline.starts_with("A new"));
            let top = canvas
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Line { a, width, .. } if a.x == card.x + 13.0 && a.y >= card.y && a.y < stories[0].y => {
                        Some(a.y + width / 2.0)
                    }
                    _ => None,
                })
                .max_by(f32::total_cmp)
                .expect("masthead double rule");
            let bottom = card.bottom() - 14.0;
            close(stories[0].y - top, bottom - stories.last().unwrap().bottom());
            assert!(stories[0].y > top);
            if stories.len() > 1 {
                let divider = canvas
                    .ops
                    .iter()
                    .find_map(|op| match op {
                        DrawOp::Line { a, b, width, .. }
                            if a.y > stories[0].bottom() && b.y < stories[1].y && a.x == stories[0].x =>
                        {
                            Some((a.y, *width))
                        }
                        _ => None,
                    })
                    .expect("divider between stories");
                let gap = divider.0 - divider.1 / 2.0 - stories[0].bottom();
                assert!(gap > 0.0);
                close(gap, stories[1].y - divider.0 - divider.1 / 2.0);
                for pair in stories[1..].windows(2) {
                    close(gap, pair[1].y - pair[0].bottom());
                }
                if available == 5 {
                    close(gap, stories[0].y - top);
                }
            }
        }
    }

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
                for action in [
                    Msg::HubCustomize,
                    Msg::HubEdit(Edit::Move(0, false)),
                    Msg::HubEdit(Edit::Resize(0, Size::Large)),
                    Msg::HubEdit(Edit::Remove(0)),
                    Msg::HubEdit(Edit::Add("clipboard".into())),
                ] {
                    let hit = session
                        .frame()
                        .hits
                        .iter()
                        .find(|h| h.action.as_ref() == Some(&action))
                        .expect("control is recorded");
                    if hit.clip.is_some() {
                        let viewport = view.hub.viewport;
                        let delta = if hit.rect.y < viewport.y {
                            hit.rect.y - viewport.y
                        } else if hit.rect.bottom() > viewport.bottom() {
                            hit.rect.bottom() - viewport.bottom()
                        } else {
                            0.0
                        };
                        view.hub.offset = (view.hub.offset + delta).clamp(0.0, view.hub.max_scroll);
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
                    }
                    let hits = &session.frame().hits;
                    let hit =
                        hits.iter().find(|h| h.action.as_ref() == Some(&action)).expect("control remains recorded");
                    assert!(hit.focusable && !hit.name.is_empty());
                    let at = hit.rect.center();
                    let top =
                        hits.iter().rev().find(|h| h.rect.contains(at) && h.clip.is_none_or(|clip| clip.contains(at)));
                    assert_eq!(top.and_then(|h| h.action.as_ref()), Some(&action));
                }
                assert!(view.hub.max_scroll > 0.0 || width > 1000.0);
            }
        }
    }

    #[test]
    fn footer_stays_pinned_and_cards_scroll_without_overlapping_it() {
        let live = HashMap::new();
        let data = ChatData {
            messages: vec![],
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
        for (width, height) in [(980.0, 698.0), (700.0, 460.0), (480.0, 600.0), (320.0, 400.0)] {
            let bounds = Rect::new(0.0, 0.0, width, height);
            let mut view = ChatView::default();
            view.hub.editing = true;
            let mut session = Session::<Msg>::new();
            let mut footer = Vec::new();
            for bottom in [false, true] {
                view.hub.offset = if bottom { f32::MAX } else { 0.0 };
                session.run(&mut RecordingCanvas::new(), &Theme::dark(), 1.0, &Input::default(), bounds, |ui| {
                    view.view(ui, &data);
                });
                let hits = &session.frame().hits;
                let pinned: Vec<_> = hits
                    .iter()
                    .filter(|h| matches!(h.action, Some(Msg::HubCustomize) | Some(Msg::OpenWidget("filesearch"))))
                    .map(|h| h.rect)
                    .collect();
                assert_eq!(pinned.len(), 2);
                for r in &pinned {
                    assert!(r.y >= view.hub.viewport.bottom() && r.bottom() <= height);
                }
                if bottom {
                    assert_eq!(pinned, footer);
                    assert_eq!(view.hub.offset, view.hub.max_scroll);
                } else {
                    footer = pinned;
                }
                for hit in hits.iter().filter(|h| h.clip == Some(view.hub.viewport)) {
                    assert!(hit.rect.x >= 0.0 && hit.rect.right() <= width);
                }
            }
            assert!(!view.wheel(echo_ui::Point::new(width - 40.0, height - 25.0), 1.0, (width, height)));
        }
    }

    #[test]
    fn wheel_down_moves_to_later_cards_and_up_returns() {
        let mut view = ChatView::default();
        view.hub.visible = true;
        view.hub.viewport = Rect::new(0.0, 100.0, 972.0, 440.0);
        view.hub.max_scroll = 800.0;
        let down = crate::shell::host::wheel_notches(usize::from(-120_i16 as u16) << 16);
        let at = Point::new(400.0, 300.0);
        assert!(view.wheel(at, down, (972.0, 600.0)));
        assert_eq!(view.hub.offset, 68.0);
        assert!(view.wheel(at, -down, (972.0, 600.0)));
        assert_eq!(view.hub.offset, 0.0);
    }

    #[test]
    fn connected_empty_calendar_shows_no_connect_action_or_filler() {
        let live = HashMap::new();
        let data = ChatData {
            messages: vec![],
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
        let mut view = ChatView::default();
        view.hub.cards.retain(|c| c.id == "today");
        view.hub.external.insert(
            "today",
            calendar_content(true, Some(Content { note: tr("No events today").into(), ..Content::default() })),
        );
        let mut recorded = RecordingCanvas::new();
        Session::new().run(
            &mut recorded,
            &Theme::dark(),
            1.5,
            &Input::default(),
            Rect::new(0.0, 0.0, 972.0, 600.0),
            |ui| {
                view.view(ui, &data);
            },
        );
        let texts: Vec<_> = recorded
            .ops
            .iter()
            .filter_map(|op| if let echo_ui::DrawOp::Text { text, .. } = op { Some(text.as_str()) } else { None })
            .collect();
        assert!(texts.contains(&tr("No events today")));
        assert!(!texts.contains(&tr("Connect a calendar")));
        assert!(!texts.contains(&tr("No data yet")));
        assert_eq!(calendar_content(false, None), Content::default());
        assert_eq!(calendar_content(true, None).note, tr("No events today"));
    }

    #[test]
    fn rates_pair_appears_once_and_clipboard_heading_aligns_with_strips() {
        for width in [320.0, 972.0] {
            let mut live = HashMap::new();
            let mut view = ChatView::default();
            sample(&mut view, &mut live, false);
            view.hub.cards.retain(|c| matches!(c.id.as_str(), "rates" | "clipboard"));
            let data = ChatData {
                messages: vec![],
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
            let mut canvas = RecordingCanvas::new();
            Session::new().run(
                &mut canvas,
                &Theme::dark(),
                1.0,
                &Input::default(),
                Rect::new(0.0, 0.0, width, 1048.0),
                |ui| {
                    view.view(ui, &data);
                },
            );
            let texts: Vec<_> = canvas
                .ops
                .iter()
                .filter_map(|op| {
                    if let echo_ui::DrawOp::Text { text, rect, .. } = op {
                        Some((text.as_str(), *rect))
                    } else {
                        None
                    }
                })
                .collect();
            let pair = "USD \u{2192} UAH";
            assert_eq!(texts.iter().filter(|(text, _)| text.contains(pair)).count(), 1);
            assert!(texts.iter().any(|(text, _)| *text == "NBU \u{b7} 2026-12-26"));
            let heading = texts.iter().find(|(text, _)| *text == tr("Clipboard board").to_uppercase()).unwrap().1;
            let note = texts.iter().find(|(text, _)| *text == "Meeting link for Saturday").unwrap().1;
            let strip = canvas
                .ops
                .iter()
                .find_map(|op| match op {
                    echo_ui::DrawOp::FillRRect { rect, radius, .. } if *radius == 5.0 && rect.y == note.y => {
                        Some(*rect)
                    }
                    _ => None,
                })
                .unwrap();
            assert_eq!(heading.x, strip.x);
        }
    }

    #[test]
    fn loading_and_failed_widgets_never_become_sample_numbers() {
        assert_eq!(content(None, 0), Content::default());
        for state in [Load::Loading, Load::Failed("fixture failure".into())] {
            assert_eq!(content(Some(&Widget::Hardware { state }), 0), Content::default());
        }
        let settings = Settings { enabled_home_widgets: Vec::new(), hub_cards_8a: Vec::new(), ..Default::default() };
        let mut state = State::default();
        state.configure(&settings);
        assert!(state.cards.is_empty() && state.tools.is_empty());
    }

    #[test]
    fn downloads_card_shows_files_or_states_and_routes_file_vs_folder_clicks() {
        let live = HashMap::new();
        let data = ChatData {
            messages: vec![],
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
        let mut view = ChatView::default();
        let mut unused_live = HashMap::new();
        sample(&mut view, &mut unused_live, false);
        view.hub.cards.retain(|c| c.id == "downloads");

        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.run(&mut canvas, &Theme::dark(), 1.5, &Input::default(), Rect::new(0.0, 0.0, 980.0, 698.0), |ui| {
            view.view(ui, &data);
        });
        let hits = &session.frame().hits;
        assert!(hits.iter().any(|h| h.action == Some(Msg::HubOpen("downloads"))));
        for i in 0..4 {
            assert!(hits.iter().any(|h| h.action == Some(Msg::HubOpenDownload(i))));
        }

        view.hub.downloads = echo_core::downloads::DownloadsData::default();
        let mut loading = RecordingCanvas::new();
        session.run(&mut loading, &Theme::dark(), 1.5, &Input::default(), Rect::new(0.0, 0.0, 980.0, 698.0), |ui| {
            view.view(ui, &data);
        });
        assert!(loading
            .ops
            .iter()
            .any(|op| matches!(op, echo_ui::DrawOp::Text { text, .. } if text == tr("Loading…"))));

        view.hub.downloads.status = echo_core::downloads::DownloadsStatus::Ready;
        let mut empty = RecordingCanvas::new();
        session.run(&mut empty, &Theme::dark(), 1.5, &Input::default(), Rect::new(0.0, 0.0, 980.0, 698.0), |ui| {
            view.view(ui, &data);
        });
        assert!(empty
            .ops
            .iter()
            .any(|op| matches!(op, echo_ui::DrawOp::Text { text, .. } if text == tr("No files in Downloads"))));
    }
}

#[cfg(test)]
#[path = "hub_drag_tests.rs"]
mod drag_tests;
