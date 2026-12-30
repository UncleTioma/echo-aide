//! System Load: what the hardware chips show, in full. Read only while this popup is open or a
//! widget needs it.

use echo_core::{bar_faces, i18n::tr};
use echo_ui::{Rect, Role, TextAlign, Ui};

use super::super::bar_tools::ToolMsg;
use super::{lucide::Icon, text, tool_header, BarData, Msg, PanelKind};

const WIDTH: i32 = 340;
const PAD: f32 = 14.0;
const HEAD: f32 = 53.0;
const GAUGE: f32 = 50.0;
const LINE: f32 = 20.0;
const DRIVE: f32 = 30.0;
const BUTTON: f32 = 32.0;

pub fn size(data: &BarData) -> (i32, i32) {
    let r = &data.readings;
    let mut h = HEAD + PAD + 3.0 * GAUGE + BUTTON + 14.0;
    h += LINE * f32::from(u8::from(r.down.is_some()) + u8::from(r.ping_ms.is_some()));
    if !r.disks.is_empty() {
        h += LINE + DRIVE * r.disks.len() as f32;
    }
    (WIDTH, (h + PAD).ceil() as i32)
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

/// A labelled bar with its percentage, one node for screen readers.
fn gauge(ui: &mut Ui<Msg>, r: Rect, label: &str, pct: Option<f64>, detail: &str) {
    let t = ui.theme();
    let value = pct.map_or_else(|| "—".into(), |p| format!("{:.0}%", p.clamp(0.0, 100.0)));
    let id = ui.make_id(label);
    let spoken = format!("{value} {detail}").trim().to_string();
    ui.a11y_value(id, Role::ProgressBar, label, Some(spoken), None, r);
    let top = Rect::new(r.x, r.y, r.w, 18.0);
    text(ui, label, top, 12.0, 600, t.text, TextAlign::Start);
    text(ui, &value, top, 12.0, 600, t.text, TextAlign::End);
    let track = Rect::new(r.x, r.y + 22.0, r.w, 6.0);
    ui.fill(track, 3.0, t.border);
    if let Some(p) = pct {
        let color = if p < 65.0 {
            t.ok
        } else if p < 85.0 {
            t.warn
        } else {
            t.danger
        };
        ui.fill(Rect::new(track.x, track.y, track.w * (p.clamp(0.0, 100.0) / 100.0) as f32, track.h), 3.0, color);
    }
    text(ui, detail, Rect::new(r.x, r.y + 31.0, r.w, 14.0), 11.0, 400, t.text_dim, TextAlign::Start);
}

fn line(ui: &mut Ui<Msg>, r: Rect, s: &str) {
    let t = ui.theme();
    let id = ui.make_id(s.split(':').next().unwrap_or(s));
    ui.a11y_text(id, Role::Text, s, r);
    text(ui, s, r, 12.0, 400, t.text, TextAlign::Start);
}

pub fn system_load_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let body = tool_header(ui, r, Icon::Server, tr("System Load"), Msg::Tool(ToolMsg::Close));
    let x = body.x + PAD;
    let w = body.w - 2.0 * PAD;
    let mut y = body.y + PAD;
    let readings = &data.readings;
    let cores = readings.cores.map_or_else(String::new, |n| format!("{}: {n}", tr("Threads")));
    let memory = readings
        .ram_bytes
        .map_or_else(String::new, |(used, total)| format!("{:.1} / {:.1} {}", gb(used), gb(total), tr("GB")));
    for (label, value, detail) in [
        (tr("Processor (CPU)"), readings.cpu, cores.as_str()),
        (tr("Memory (RAM)"), readings.ram, memory.as_str()),
        (tr("Graphics processor (GPU)"), readings.gpu, ""),
    ] {
        gauge(ui, Rect::new(x, y, w, GAUGE - 4.0), label, value, detail);
        y += GAUGE;
    }
    if let Some(down) = readings.down {
        let up = bar_faces::format_throughput(readings.up.unwrap_or(0.0));
        let s = format!("{}: ↓ {} · ↑ {up}", tr("Network"), bar_faces::format_throughput(down));
        line(ui, Rect::new(x, y, w, LINE), &s);
        y += LINE;
    }
    if let Some(ms) = readings.ping_ms {
        line(ui, Rect::new(x, y, w, LINE), &format!("{}: {ms} {}", tr("Ping"), tr("ms")));
        y += LINE;
    }
    let test = Rect::new(x, y + 6.0, w, BUTTON);
    super::network::wide_button(ui, "speed-test", test, tr("Test speed"), Msg::Open(PanelKind::Network), false);
    y += BUTTON + 14.0;
    if readings.disks.is_empty() {
        return;
    }
    let t = ui.theme();
    text(ui, tr("Drives"), Rect::new(x, y, w, LINE), 12.0, 600, t.text_dim, TextAlign::Start);
    y += LINE;
    for (name, used, total) in &readings.disks {
        let free = format!(
            "{} {:.1} {} {:.1} {}",
            tr("Free:"),
            gb(total.saturating_sub(*used)),
            tr("of"),
            gb(*total),
            tr("GB")
        );
        let id = ui.make_id(name);
        ui.a11y_text(id, Role::Text, &format!("{name} {free}"), Rect::new(x, y, w, DRIVE - 4.0));
        let top = Rect::new(x, y, w, 16.0);
        text(ui, name, top, 12.0, 600, t.text, TextAlign::Start);
        text(ui, &free, top, 11.0, 400, t.text_dim, TextAlign::End);
        let track = Rect::new(x, y + 19.0, w, 4.0);
        ui.fill(track, 2.0, t.border);
        let share = *used as f32 / (*total).max(1) as f32;
        ui.fill(Rect::new(track.x, track.y, track.w * share.min(1.0), track.h), 2.0, t.accent);
        y += DRIVE;
    }
}
