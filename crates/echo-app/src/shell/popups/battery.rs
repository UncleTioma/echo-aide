//! Battery status popup of the bar battery widget.

use echo_core::{battery::BatteryStatus, i18n::tr};
use echo_ui::{Rect, Role, Spec, TextAlign, TextStyle, Ui};

use super::super::bar_faces_view::battery_icon;
use super::{lucide, text, BarData, Msg};

const WIDTH: i32 = 220;
const PAD: f32 = 12.0;
/// Space between rows, as the old card.
const GAP: f32 = 10.0;
const BUTTON: f32 = 36.0;

fn content_height(status: &BatteryStatus) -> f32 {
    let mut h = 18.0 + GAP;
    h += if status.available && status.has_battery { 28.0 } else { 24.0 };
    h += GAP + 18.0;
    if !status.remaining_text().is_empty() {
        h += GAP + 18.0;
    }
    if status.saver_label().is_some() {
        h += GAP + 18.0;
    }
    if status.is_critical() {
        h += GAP + 28.0;
    }
    h + GAP + BUTTON
}

pub fn size(data: &BarData) -> (i32, i32) {
    let status = data.system.battery_status();
    (WIDTH, (2.0 * PAD + content_height(&status)).ceil() as i32)
}

pub fn battery_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let status = data.system.battery_status();
    let t = ui.theme();
    let inner = Rect::new(r.x + PAD, r.y + PAD, r.w - 2.0 * PAD, r.h - 2.0 * PAD);
    let mut y = inner.y;

    text(ui, tr("Battery"), Rect::new(inner.x, y, inner.w, 18.0), 13.0, 600, t.text_dim, TextAlign::Center);
    y += 18.0 + GAP;

    let icon = battery_icon(&status);
    let icon_color = if status.is_low() {
        t.danger
    } else if status.available && status.saver {
        t.warn
    } else {
        t.icon
    };

    if status.available && status.has_battery {
        let row = Rect::new(inner.x, y, inner.w, 28.0);
        let pct = format!("{}%", status.percent);
        let style = TextStyle::new(20.0, 700);
        let pw = ui.measure(&pct, &style).x;
        let total = 20.0 + 8.0 + pw;
        let sx = row.x + ((row.w - total) / 2.0).max(0.0);
        lucide::draw(ui, icon, Rect::new(sx, row.y, 20.0, row.h), 20.0, icon_color);
        text(ui, &pct, Rect::new(sx + 28.0, row.y, pw + 2.0, row.h), 20.0, 700, t.text, TextAlign::Start);
        y += 28.0;
    } else {
        let row = Rect::new(inner.x, y, inner.w, 24.0);
        if status.available {
            lucide::draw(ui, icon, row, 20.0, icon_color);
        } else {
            ui.opacity(0.45, |ui| lucide::draw(ui, icon, row, 20.0, icon_color));
        }
        y += 24.0;
    }
    y += GAP;

    text(ui, status.state_label(), Rect::new(inner.x, y, inner.w, 18.0), 13.0, 400, t.text, TextAlign::Center);
    y += 18.0;

    let remaining = status.remaining_text();
    if !remaining.is_empty() {
        y += GAP;
        let line = format!("{} {remaining}", tr("Remaining:"));
        text(ui, &line, Rect::new(inner.x, y, inner.w, 18.0), 13.0, 400, t.text, TextAlign::Center);
        y += 18.0;
    }

    if let Some(saver) = status.saver_label() {
        y += GAP;
        text(ui, saver, Rect::new(inner.x, y, inner.w, 18.0), 13.0, 400, t.text, TextAlign::Center);
        y += 18.0;
    }

    if status.is_critical() {
        y += GAP;
        let alert = Rect::new(inner.x, y, inner.w, 28.0);
        ui.fill(alert, 6.0, t.danger_bg);
        let msg = tr("Critically low battery");
        let id = ui.make_id("battery-critical");
        ui.a11y_text(id, Role::Text, msg, alert);
        text(
            ui,
            msg,
            Rect::new(alert.x + 6.0, alert.y, alert.w - 12.0, alert.h),
            11.5,
            500,
            t.danger,
            TextAlign::Center,
        );
        y += 28.0;
    }

    y += GAP;
    let btn = Rect::new(inner.x, y, inner.w, BUTTON);
    let label = tr("Power settings");
    let id = ui.make_id("power-settings");
    let resp = ui.widget(id, btn, Spec::clickable(Role::Button, label, Msg::OpenPowerSettings));
    // Flat at rest, like the bar's tool chips.
    if resp.pressed {
        ui.fill(btn, 10.0, t.surface_pressed);
    } else if resp.hovered {
        ui.fill(btn, 10.0, t.accent_bg);
    }
    if resp.focus_visible {
        ui.stroke(btn, 10.0, 2.0, t.icon);
    }
    text(ui, label, btn, 13.0, 500, if resp.hovered { t.text } else { t.icon }, TextAlign::Center);
}
