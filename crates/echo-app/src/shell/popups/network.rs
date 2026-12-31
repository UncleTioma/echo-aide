//! The network popup: whether there is a connection, and the internet speed test with its last
//! results. The test itself is in `shell::speedtest`.

use std::path::Path;
use std::time::Duration;

use echo_core::{
    i18n::tr,
    speedtest::{
        colo_text, down_label, face, gauge_share, history::when, ms_text, speed_text, speed_with_unit, traffic_text,
        up_label, via_text, Entry, Failure, Live, Phase, Stage,
    },
};
use echo_ui::{Point, Rect, Role, Spec, TextAlign, TextStyle, Ui};

use super::super::speedtest::{self, metered_text};
use super::{ghost, lucide::Icon, text, tool_header, BarData, Msg};

const WIDTH: f32 = 340.0;
const PAD: f32 = 14.0;
const INNER: f32 = WIDTH - 2.0 * PAD;
const HEAD: f32 = 53.0;
const LINE: f32 = 18.0;
const GAP: f32 = 10.0;
const BUTTON: f32 = 34.0;
const GAUGE: f32 = 132.0;
const CELL: f32 = 40.0;
const BIG: f32 = 50.0;
const ROW: f32 = 36.0;
/// Room for the longest message in either language.
const MESSAGE: f32 = 3.0 * LINE;
/// Results shown before "Show all".
const FEW: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedMsg {
    /// `confirmed`: also on a metered connection.
    Start {
        confirmed: bool,
    },
    /// Ends the test, or answers its question with a no.
    Stop,
    All(bool),
    Clear,
    Close,
}

#[derive(Clone, Debug, Default)]
pub struct SpeedCard {
    pub stage: Stage,
    /// Newest first.
    pub entries: Vec<Entry>,
    pub all: bool,
    pub tz: i64,
    /// Unix seconds, for the age on the widget.
    pub now: i64,
    /// The bar's clock when the widget last got a new number.
    drawn: Duration,
}

/// What came from the test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeedNews {
    /// Another number.
    Progress,
    /// It began, ended or asks something.
    Stage,
}

/// The widget's numbers change this often; the test reports more.
const WIDGET_EVERY: Duration = Duration::from_millis(250);

impl SpeedCard {
    /// What the bar widget shows.
    pub fn face(&self) -> face::Face {
        face::face(&self.stage, &self.entries, self.now)
    }

    /// Whether the widget is on the bar.
    pub fn placed(layout: &echo_core::settings::BarLayout) -> bool {
        layout.entries.iter().any(|e| e.id == face::WIDGET)
    }

    pub fn needs_history(layout: &echo_core::settings::BarLayout, hub_card: bool) -> bool {
        hub_card || Self::placed(layout)
    }

    /// Every turn of the bar with the widget on it: its age, and once the saved results. True when
    /// those were read now.
    pub fn sync_widget(&mut self, dir: &Path, now: i64) -> bool {
        self.now = now;
        let read = speedtest::app().load_once(dir);
        if read {
            self.refresh();
        }
        read
    }

    /// Whether the widget is to be drawn again for a new number.
    pub fn widget_due(&mut self, now: Duration) -> bool {
        let due = now.saturating_sub(self.drawn) >= WIDGET_EVERY;
        if due {
            self.drawn = now;
        }
        due
    }

    pub fn open(&mut self, dir: &Path) {
        speedtest::app().opened(dir);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.tz = super::super::slash_exec::local_tz_offset_secs(now as i64);
        self.all = false;
        self.refresh();
    }

    pub fn apply(&mut self, msg: SpeedMsg, dir: &Path) {
        match msg {
            SpeedMsg::Start { confirmed } => drop(speedtest::app().start(dir, confirmed, true)),
            SpeedMsg::Stop => speedtest::app().stop(),
            SpeedMsg::All(all) => self.all = all,
            SpeedMsg::Clear => speedtest::app().clear(dir),
            SpeedMsg::Close => {}
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        (self.stage, self.entries) = speedtest::app().view();
    }

    /// News from the test, if any.
    pub fn receive(&mut self) -> Option<SpeedNews> {
        if !speedtest::app().take_changed() {
            return None;
        }
        let phase = |s: &Stage| if let Stage::Running(live) = s { Some(live.phase) } else { None };
        let before = phase(&self.stage);
        self.refresh();
        let same = before.is_some() && before == phase(&self.stage);
        Some(if same { SpeedNews::Progress } else { SpeedNews::Stage })
    }

    /// Results listed under the card; the one just shown in full is not repeated.
    fn listed(&self) -> &[Entry] {
        match self.stage {
            Stage::Running(_) | Stage::Metered => &[],
            Stage::Done(_) => self.entries.get(1..).unwrap_or_default(),
            _ => &self.entries,
        }
    }

    fn shown(&self) -> &[Entry] {
        let list = self.listed();
        if self.all {
            list
        } else {
            &list[..list.len().min(FEW)]
        }
    }
}

fn measured(live: &Live) -> bool {
    live.ping.is_some() || live.down.is_some()
}

fn details(e: &Entry, tz: i64) -> Vec<String> {
    let mut lines: Vec<String> =
        e.colo.as_deref().map(|c| format!("{} {}", tr("Server:"), colo_text(c))).into_iter().collect();
    lines.push(format!("{} · {}", when(e.at, tz), traffic_text(e.used)));
    lines.push(e.network.clone());
    lines
}

pub fn size(card: &SpeedCard) -> (i32, i32) {
    let body = match &card.stage {
        Stage::Idle => LINE + GAP + BUTTON + 6.0 + LINE,
        Stage::Metered => MESSAGE + GAP + BUTTON,
        Stage::Running(_) => GAUGE + LINE + GAP + CELL + GAP + BUTTON,
        Stage::Done(e) => {
            let via = f32::from(u8::from(via_text(e.proxy, e.vpn).is_some()));
            BIG + CELL + GAP + (details(e, card.tz).len() as f32 + via + 1.0) * LINE + GAP + BUTTON
        }
        Stage::Failed(_, live) => MESSAGE + if measured(live) { GAP + CELL } else { 0.0 } + GAP + BUTTON,
    };
    let list = card.shown().len() as f32;
    let list = if list > 0.0 { GAP + LINE + 6.0 + list * ROW } else { 0.0 };
    (WIDTH as i32, (HEAD + PAD + body + list + PAD).ceil() as i32)
}

/// A button as wide as the popup's text, filled when it is the thing to do.
pub(super) fn wide_button(ui: &mut Ui<Msg>, key: &str, r: Rect, label: &str, action: Msg, primary: bool) {
    let t = ui.theme();
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, label, action));
    let look = if primary { t.primary } else { t.secondary }.look(true, resp.pressed, resp.hovered, resp.focus_visible);
    ui.fill(r, 9.0, look.fill);
    ui.stroke(r, 9.0, 1.0, look.border);
    if resp.focus_visible {
        ui.stroke(r.inflate(2.0), 11.0, 2.0, t.focus_ring);
    }
    text(ui, label, r.inflate(-4.0), 12.5, 600, look.text, TextAlign::Center);
}

/// `s` in at most `lines` rows; one node for screen readers.
fn paragraph(ui: &mut Ui<Msg>, key: &str, s: &str, r: Rect, lines: usize) {
    let t = ui.theme();
    let style = TextStyle::new(12.5, 400);
    let id = ui.make_id(key);
    ui.a11y_text(id, Role::Text, s, r);
    let mut rows = vec![String::new()];
    for word in s.split_whitespace() {
        let count = rows.len();
        let Some(last) = rows.last_mut() else { return };
        let joined = if last.is_empty() { word.to_string() } else { format!("{last} {word}") };
        if last.is_empty() || count == lines || ui.measure(&joined, &style).x <= r.w {
            *last = joined;
        } else {
            rows.push(word.to_string());
        }
    }
    let top = r.y + (r.h - rows.len() as f32 * LINE) / 2.0;
    for (i, row) in rows.iter().enumerate() {
        text(ui, row, Rect::new(r.x, top + i as f32 * LINE, r.w, LINE), 12.5, 400, t.text, TextAlign::Center);
    }
}

/// A small caption over its value, one node for screen readers.
fn cell(ui: &mut Ui<Msg>, r: Rect, label: &str, value: &str, size: f32) {
    let t = ui.theme();
    let id = ui.make_id(label);
    ui.a11y_text(id, Role::Text, &format!("{label}: {value}"), r);
    text(ui, label, Rect::new(r.x, r.y, r.w, 16.0), 11.0, 400, t.text_dim, TextAlign::Center);
    text(ui, value, Rect::new(r.x, r.y + 16.0, r.w, r.h - 18.0), size, 600, t.text, TextAlign::Center);
}

fn cells(ui: &mut Ui<Msg>, r: Rect, size: f32, list: &[(&str, String)]) {
    let w = r.w / list.len() as f32;
    for (i, (label, value)) in list.iter().enumerate() {
        cell(ui, Rect::new(r.x + i as f32 * w, r.y, w, r.h), label, value, size);
    }
}

/// The open ring with the number of the moment inside.
fn gauge(ui: &mut Ui<Msg>, r: Rect, live: &Live) {
    const START: f32 = 150.0;
    const SWEEP: f32 = 240.0;
    let t = ui.theme();
    let center = Point::new(r.x + r.w / 2.0, r.y + 70.0);
    let transfer = live.phase >= Phase::Download;
    let (value, unit) = match live.phase {
        Phase::Connecting => ("…".into(), ""),
        Phase::Ping => match live.ping {
            Some(ms) => (format!("{ms:.0}"), tr("ms")),
            None => ("…".into(), ""),
        },
        _ => (speed_text(live.now), tr("Mbit/s")),
    };
    ui.arc(center, 58.0, START, SWEEP, 8.0, t.track);
    let share = if transfer { gauge_share(live.now) } else { 0.0 };
    if share > 0.0 {
        ui.arc(center, 58.0, START, SWEEP * share, 8.0, t.accent);
    }
    let id = ui.make_id("speed-now");
    ui.a11y_value(id, Role::ProgressBar, live.phase.text(), Some(format!("{value} {unit}").trim().into()), None, r);
    text(ui, &value, Rect::new(center.x - 50.0, center.y - 22.0, 100.0, 34.0), 26.0, 600, t.text, TextAlign::Center);
    text(ui, unit, Rect::new(center.x - 50.0, center.y + 12.0, 100.0, 16.0), 11.0, 400, t.text_dim, TextAlign::Center);
}

fn so_far(ui: &mut Ui<Msg>, r: Rect, live: &Live) {
    let list = [
        (tr("Ping"), ms_text(live.ping)),
        (down_label(), speed_with_unit(live.down)),
        (up_label(), speed_with_unit(live.up)),
    ];
    cells(ui, r, 12.5, &list);
}

fn row(ui: &mut Ui<Msg>, i: usize, r: Rect, e: &Entry, tz: i64) {
    let t = ui.theme();
    let speeds = format!("↓ {} · ↑ {} {}", speed_text(e.down), speed_text(e.up), tr("Mbit/s"));
    let mut place = e.network.clone();
    for (through, name) in [(e.vpn, "VPN"), (e.proxy, tr("proxy"))] {
        if through {
            place = format!("{place} · {name}");
        }
    }
    let (ping, at) = (ms_text(e.ping), when(e.at, tz));
    let id = ui.make_id(&("speed-row", i));
    let spoken = format!(
        "{at}, {place}, {}: {}, {}: {}, {}: {ping}",
        down_label(),
        speed_with_unit(Some(e.down)),
        up_label(),
        speed_with_unit(Some(e.up)),
        tr("Ping"),
    );
    ui.a11y_text(id, Role::Text, &spoken, r);
    let (top, low) = (Rect::new(r.x, r.y, r.w, 17.0), Rect::new(r.x, r.y + 16.0, r.w, 15.0));
    let left = |r: Rect, side: f32| Rect::new(r.x, r.y, r.w - side, r.h);
    text(ui, &speeds, left(top, 70.0), 12.0, 600, t.text, TextAlign::Start);
    text(ui, &ping, top, 12.0, 400, t.text, TextAlign::End);
    text(ui, &place, left(low, 90.0), 11.0, 400, t.text_dim, TextAlign::Start);
    text(ui, &at, low, 11.0, 400, t.text_dim, TextAlign::End);
}

/// A text button at the right end of `r`; returns where the next one ends.
fn link(ui: &mut Ui<Msg>, key: &str, r: Rect, label: &str, action: Msg) -> f32 {
    let t = ui.theme();
    let w = ui.measure(label, &TextStyle::new(11.5, 500)).x + 14.0;
    let at = Rect::new(r.right() - w, r.y - 2.0, w, r.h + 4.0);
    let hovered = ghost(ui, key, at, label, action);
    text(ui, label, at, 11.5, 500, if hovered { t.text_strong } else { t.icon }, TextAlign::Center);
    at.x
}

fn history(ui: &mut Ui<Msg>, card: &SpeedCard, mut r: Rect) {
    let t = ui.theme();
    ui.fill(Rect::new(r.x, r.y - GAP / 2.0, r.w, 1.0), 0.0, t.divider);
    let head = Rect::new(r.x, r.y + 2.0, r.w, LINE);
    let left = link(ui, "speed-clear", head, tr("Clear"), Msg::Speed(SpeedMsg::Clear));
    if card.listed().len() > FEW {
        let label = if card.all { tr("Show less") } else { tr("Show all") };
        link(ui, "speed-all", Rect::new(r.x, head.y, left - r.x, LINE), label, Msg::Speed(SpeedMsg::All(!card.all)));
    }
    text(ui, tr("Recent results"), head, 12.0, 600, t.text_dim, TextAlign::Start);
    r.y += LINE + 6.0;
    for (i, e) in card.shown().iter().enumerate() {
        row(ui, i, Rect::new(r.x, r.y, r.w, ROW), e, card.tz);
        r.y += ROW;
    }
}

pub fn network_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let body = tool_header(ui, r, Icon::Gauge, tr("Network"), Msg::Speed(SpeedMsg::Close));
    let t = ui.theme();
    let (x, mut y) = (body.x + PAD, body.y + PAD);
    let card = &data.speed;
    let at = |y: f32, h: f32| Rect::new(x, y, INNER, h);
    let start = |confirmed| Msg::Speed(SpeedMsg::Start { confirmed });
    match &card.stage {
        Stage::Idle => {
            let state = tr(if data.system.network { "Connected" } else { "Disconnected" });
            let id = ui.make_id("network-state");
            ui.a11y_text(id, Role::Text, state, at(y, LINE));
            text(ui, state, at(y, LINE), 13.0, 600, t.text, TextAlign::Center);
            y += LINE + GAP;
            wide_button(ui, "speed-start", at(y, BUTTON), tr("Test speed"), start(false), true);
            y += BUTTON + 6.0;
            let note = tr("One test uses up to 600 MB of traffic");
            let id = ui.make_id("speed-traffic");
            ui.a11y_text(id, Role::Text, note, at(y, LINE));
            text(ui, note, at(y, LINE), 11.0, 400, t.text_dim, TextAlign::Center);
            y += LINE;
        }
        Stage::Metered => {
            paragraph(ui, "speed-metered", metered_text(), at(y, MESSAGE), 3);
            y += MESSAGE + GAP;
            let half = (INNER - 8.0) / 2.0;
            let (no, yes) = (Rect::new(x, y, half, BUTTON), Rect::new(x + half + 8.0, y, half, BUTTON));
            wide_button(ui, "speed-cancel", no, tr("Cancel"), Msg::Speed(SpeedMsg::Stop), false);
            wide_button(ui, "speed-anyway", yes, tr("Test anyway"), start(true), true);
            y += BUTTON;
        }
        Stage::Running(live) => {
            gauge(ui, at(y, GAUGE), live);
            y += GAUGE;
            text(ui, live.phase.text(), at(y - 6.0, LINE), 12.5, 500, t.text, TextAlign::Center);
            let track = at(y + LINE - 2.0, 3.0);
            ui.fill(track, 1.5, t.track);
            ui.fill(Rect::new(track.x, track.y, track.w * live.part.clamp(0.0, 1.0), track.h), 1.5, t.accent);
            y += LINE + GAP;
            so_far(ui, at(y, CELL), live);
            y += CELL + GAP;
            wide_button(ui, "speed-stop", at(y, BUTTON), tr("Stop"), Msg::Speed(SpeedMsg::Stop), false);
            y += BUTTON;
        }
        Stage::Done(e) => {
            let speeds = [(down_label(), speed_with_unit(Some(e.down))), (up_label(), speed_with_unit(Some(e.up)))];
            cells(ui, at(y, BIG), 20.0, &speeds);
            y += BIG;
            cells(ui, at(y, CELL), 13.0, &[(tr("Ping"), ms_text(e.ping)), (tr("Jitter"), ms_text(e.jitter))]);
            y += CELL + GAP;
            let via = via_text(e.proxy, e.vpn);
            let lines = details(e, card.tz).into_iter().map(|s| (s, t.text_dim));
            let lines = lines.chain(via.map(|s| (s.to_string(), t.warn)));
            let lines = lines.chain([(tr("Ping is measured over HTTP").to_string(), t.text_dim)]);
            for (i, (line, color)) in lines.enumerate() {
                let id = ui.make_id(&("speed-detail", i));
                ui.a11y_text(id, Role::Text, &line, at(y, LINE));
                text(ui, &line, at(y, LINE), 11.5, 400, color, TextAlign::Center);
                y += LINE;
            }
            y += GAP;
            wide_button(ui, "speed-start", at(y, BUTTON), tr("Test again"), start(false), true);
            y += BUTTON;
        }
        Stage::Failed(why, live) => {
            paragraph(ui, "speed-error", &why.text(), at(y, MESSAGE), 3);
            y += MESSAGE;
            if measured(live) {
                y += GAP;
                so_far(ui, at(y, CELL), live);
                y += CELL;
            }
            y += GAP;
            wide_button(ui, "speed-start", at(y, BUTTON), tr("Try again"), start(false), true);
            y += BUTTON;
        }
    }
    if !card.shown().is_empty() {
        history(ui, card, at(y + GAP, 0.0));
    }
}

/// Every state for the offline pictures: `idle`, `metered`, `running`, `ping`, `result`, `vpn`,
/// `error`, `history`; for the widget also `face`, `fast`, `old`, `connecting` and `download`.
pub fn sample(state: &str) -> SpeedCard {
    let live = Live {
        phase: Phase::Upload,
        now: 87.4,
        part: 0.72,
        ping: Some(12.4),
        jitter: Some(1.8),
        down: Some(312.0),
        up: None,
        used: 312_000_000,
    };
    let entry = |i: i64| Entry {
        at: 1_798_466_700 - i * 91_000,
        down: 312.4 / (1.0 + i as f64),
        up: 94.2 / (1.0 + 0.5 * i as f64),
        ping: Some(12.4 + 3.0 * i as f64),
        jitter: Some(1.8),
        colo: Some("KBP".into()),
        used: 402_000_000,
        network: if i % 3 == 1 { "Ethernet" } else { "Home 5G" }.into(),
        proxy: i == 2,
        vpn: i == 1,
    };
    let entries: Vec<Entry> = (0..10).map(entry).collect();
    let stage = match state {
        "metered" => Stage::Metered,
        "running" => Stage::Running(live),
        "ping" => Stage::Running(Live { phase: Phase::Ping, part: 0.05, down: None, ..live }),
        "result" => Stage::Done(entries[0].clone()),
        "vpn" => Stage::Done(entries[1].clone()),
        "error" => Stage::Failed(Failure::Limited(Some(60)), live),
        "connecting" => Stage::Running(Live::default()),
        "download" => Stage::Running(Live { phase: Phase::Download, now: 1234.0, part: 0.4, down: None, ..live }),
        _ => Stage::Idle,
    };
    let mut entries = if state == "idle" { Vec::new() } else { entries };
    if state == "fast" {
        (entries[0].down, entries[0].up, entries[0].ping) = (2345.0, 1234.0, Some(187.0));
    }
    let now = 1_798_466_700 + if state == "old" { 3 * 86_400 } else { 59 * 60 };
    SpeedCard { stage, entries, all: state == "history", tz: 7200, now, drawn: Duration::ZERO }
}
