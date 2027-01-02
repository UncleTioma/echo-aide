//! Faces of the bar widgets that show live data.

use echo_core::{
    bar_faces::{self, Gauge, Style, QUOTA_IDS},
    battery::{BatteryStatus, BatteryTier},
    i18n::{self, tr},
    volume_look,
};
use echo_ui::{Color, Point, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, Ui};

use super::lucide::{self, Icon};
use super::view::{self, BarData, Msg, PanelKind};

fn caption(ui: &mut Ui<Msg>, text: &str, r: Rect, color: Color, align: TextAlign) {
    let t = ui.theme();
    ui.draw_text(text, r, &t.font_caption, color, TextOpts { align, ellipsis: true });
}

/// Two centred lines sharing the height of `r`.
fn lines(ui: &mut Ui<Msg>, r: Rect, top: &str, bottom: &str) {
    let t = ui.theme();
    let h = (r.h / 2.0).min(17.0);
    let y = r.y + r.h / 2.0;
    caption(ui, top, Rect::new(r.x, y - h, r.w, h), t.text, TextAlign::Center);
    caption(ui, bottom, Rect::new(r.x, y, r.w, h), t.text_dim, TextAlign::Center);
}

fn ring(ui: &mut Ui<Msg>, r: Rect, fraction: Option<f32>, inner: &str, color: Color) {
    let t = ui.theme();
    let d = r.w.min(r.h) - 8.0;
    let center = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
    ui.arc(center, d / 2.0, 0.0, 360.0, 3.0, t.border);
    if let Some(f) = fraction {
        ui.arc(center, d / 2.0, -90.0, 360.0 * f.max(0.01), 3.0, color);
    }
    let box_ = Rect::new(center.x - d / 2.0, center.y - d / 2.0, d, d);
    caption(ui, if fraction.is_some() { inner } else { "—" }, box_, t.text_dim, TextAlign::Center);
}

fn short(label: &str) -> &str {
    match label {
        "CPU" => "C",
        "RAM" => "R",
        "GPU" => "G",
        "ms" => "ms",
        other => other,
    }
}

fn gauges(ui: &mut Ui<Msg>, r: Rect, list: &[Gauge], style: Style, compact: bool) {
    let t = ui.theme();
    let list = if compact { &list[..list.len().min(1)] } else { list };
    let Some(count) = (!list.is_empty()).then_some(list.len() as f32) else { return };
    match style {
        Style::Ring => {
            let cell = r.w / count;
            for (i, g) in list.iter().enumerate() {
                let at = Rect::new(r.x + i as f32 * cell, r.y, cell, r.h);
                ring(ui, at, g.fraction, short(g.label), t.accent);
            }
        }
        _ if compact => {
            let g = &list[0];
            lines(ui, r, g.label, g.text.split(' ').next().unwrap_or_default());
        }
        Style::Bars => {
            let row = (r.h - 8.0) / count.max(2.0);
            let top = r.y + (r.h - row * count) / 2.0;
            for (i, g) in list.iter().enumerate() {
                let y = top + i as f32 * row;
                let label = if count == 1.0 { g.label } else { short(g.label) };
                let lw = if count == 1.0 { 28.0 } else { 12.0 };
                caption(ui, label, Rect::new(r.x + 5.0, y, lw, row), t.text_dim, TextAlign::Start);
                let track = Rect::new(r.x + 8.0 + lw, y + row / 2.0 - 3.0, r.w - lw - 14.0, 6.0);
                ui.fill(track, 3.0, t.border);
                if let Some(f) = g.fraction {
                    ui.fill(Rect::new(track.x, track.y, (track.w * f).max(3.0), track.h), 3.0, t.accent);
                }
            }
        }
        Style::Percent => {
            let text = |g: &Gauge| if g.label == "ms" { g.text.clone() } else { format!("{} {}", g.label, g.text) };
            match list {
                [one] => caption(ui, &text(one), r, t.text, TextAlign::Center),
                [a, b, ..] => lines(ui, r, &text(a), &text(b)),
                [] => {}
            }
        }
    }
}

fn analog(ui: &mut Ui<Msg>, r: Rect, clock: &str) {
    let t = ui.theme();
    let center = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
    let radius = r.w.min(r.h) / 2.0 - 5.0;
    ui.arc(center, radius, 0.0, 360.0, 1.5, t.text_dim);
    let Some((hour, minute)) = bar_faces::clock_hands(clock) else { return };
    for (angle, len, width) in [(hour, radius * 0.5, 2.0), (minute, radius * 0.78, 1.5)] {
        let (s, c) = angle.to_radians().sin_cos();
        ui.line(center, Point::new(center.x + s * len, center.y - c * len), width, t.text);
    }
}

/// Time over the short date, both against the right edge.
fn digital(ui: &mut Ui<Msg>, data: &BarData, r: Rect, compact: bool) {
    let t = ui.theme();
    let strong = TextStyle::new(14.0, 600);
    if compact {
        ui.draw_text(&data.clock, r, &strong, t.text, TextOpts { align: TextAlign::Center, ellipsis: false });
        return;
    }
    let (_, month, day, weekday) = data.system.date;
    let date = bar_faces::date_label(month, day, weekday, i18n::language() == i18n::Language::Uk);
    let end = TextOpts { align: TextAlign::End, ellipsis: false };
    let mid = r.y + r.h / 2.0;
    let w = r.w - 8.0;
    ui.draw_text(&data.clock, Rect::new(r.x, mid - 17.0, w, 18.0), &strong, t.text, end);
    ui.draw_text(&date, Rect::new(r.x, mid + 1.0, w, 16.0), &t.font_caption, t.text_dim, end);
}

/// `ETH $1,575 +0.2%`.
fn ticker(ui: &mut Ui<Msg>, data: &BarData, r: Rect, compact: bool) {
    let t = ui.theme();
    let Some(c) = &data.readings.crypto else {
        button(ui, "crypto", r, tr("Crypto"), Msg::AskChat("/crypto".into()));
        ui.draw_text("—", r, &t.font_caption, t.text_faint, TextOpts { align: TextAlign::Center, ellipsis: false });
        return;
    };
    let price = bar_faces::crypto_price(c.price, &c.quote);
    let change = bar_faces::crypto_change(c.change);
    let query = format!("/crypto 1 {} {}", c.coin, c.quote);
    button(ui, "crypto", r, &format!("{} {price} {change}", c.coin), Msg::AskChat(query));
    if compact {
        ui.glyph('\u{E825}', r, t.icon);
        return;
    }
    let parts = [
        (c.coin.as_str(), TextStyle::new(bar_faces::TICKER_SIZE, 400), t.text_dim),
        (price.as_str(), TextStyle::new(bar_faces::TICKER_SIZE, 600), t.text),
        (
            change.as_str(),
            TextStyle::new(bar_faces::TICKER_CHANGE_SIZE, 400),
            if c.change >= 0.0 { t.ok } else { t.danger },
        ),
    ];
    let widths = parts.map(|(s, style, _)| ui.measure(s, &style).x);
    let gap = bar_faces::TICKER_GAP;
    let mut x = r.x + ((r.w - widths.iter().sum::<f32>() - 2.0 * gap) / 2.0).max(0.0);
    for ((s, style, color), w) in parts.into_iter().zip(widths) {
        // Keep the smaller change text on the coin/price baseline instead of centring it higher.
        let dy = bar_faces::baseline_shift(bar_faces::TICKER_SIZE, style.size);
        let at = Rect::new(x, r.y + dy, w + 1.0, r.h);
        ui.draw_text(s, at, &style, color, TextOpts { align: TextAlign::Start, ellipsis: false });
        x += w + gap;
    }
}

/// The old chip: emoji and temperature, then `city, condition` in the detailed variant.
/// `line` is `☁️ -1° · Kyiv`, with ` · offline` after it when the data is old.
pub(super) fn weather(ui: &mut Ui<Msg>, line: &str, place: &str, r: Rect) {
    let t = ui.theme();
    let stale = line.ends_with(tr(" · offline"));
    // The picture sits close to the number.
    let chip = line.split(" · ").next().unwrap_or_default().replacen(' ', "", 1);
    let draw = |ui: &mut Ui<Msg>| {
        let opts = TextOpts { align: TextAlign::Center, ellipsis: false };
        if place.is_empty() {
            ui.draw_text(&chip, r, &TextStyle::new(12.0, 600), t.text, opts);
            return;
        }
        let strong = TextStyle::new(14.0, 600);
        let small = TextStyle::new(12.0, 400);
        let (cw, pw) = (ui.measure(&chip, &strong).x, ui.measure(place, &small).x);
        let room = (r.w - 2.0 * 8.0 - cw - 4.0).max(0.0);
        let pw = pw.min(room);
        let x = r.x + (r.w - cw - 4.0 - pw) / 2.0;
        ui.draw_text(&chip, Rect::new(x, r.y, cw + 1.0, r.h), &strong, t.text, opts);
        let cut = TextOpts { align: TextAlign::Start, ellipsis: true };
        ui.draw_text(place, Rect::new(x + cw + 4.0, r.y, pw + 1.0, r.h), &small, t.text_dim, cut);
    };
    if stale {
        ui.opacity(0.5, draw);
    } else {
        draw(ui);
    }
}

fn forecast_face(ui: &mut Ui<Msg>, data: &BarData, variant: &str, r: Rect, compact: bool) {
    use super::popups::weather::{emoji, forecast_cells, WeatherMsg};
    use echo_core::weather::{self, Forecast};
    let forecast = Forecast::variant(variant);
    let cells = data.weather_card.now.as_ref().map_or_else(Vec::new, |n| forecast_cells(n, forecast));
    let summary =
        cells.iter().map(|c| format!("{} {} {}", c.label, c.condition, c.degrees)).collect::<Vec<_>>().join(", ");
    let city = data.weather_card.now.as_ref().map_or("", |n| n.city.as_str());
    let stale = if data.weather_card.now.as_ref().is_some_and(|n| n.stale) { tr("Last saved data") } else { "" };
    let name = format!(
        "{}: {city}, {} {stale}",
        forecast.label(),
        if summary.is_empty() { tr("No weather data") } else { &summary }
    );
    button(ui, "weather", r, &name, Msg::Weather(WeatherMsg::Forecast(forecast)));
    let t = ui.theme();
    let columns = weather::columns(r.w, r.h, compact, forecast == Forecast::Week);
    if columns == 0 || cells.is_empty() {
        let small = data.weather_card.now.as_ref().map_or_else(
            || "—".into(),
            |n| {
                let label = format!("{}{}", emoji(n.code, n.is_day), weather::degrees(n.temp));
                if ui.measure(&label, &TextStyle::new(12.0, 600)).x + 2.0 <= r.w {
                    label
                } else {
                    emoji(n.code, n.is_day).into()
                }
            },
        );
        ui.draw_text(
            &small,
            r,
            &TextStyle::new(12.0, 600),
            t.text,
            TextOpts { align: TextAlign::Center, ellipsis: true },
        );
        return;
    }
    let columns = columns.min(cells.len());
    let w = (r.w - 8.0) / columns as f32;
    for (i, cell) in cells.iter().take(columns).enumerate() {
        let x = r.x + 4.0 + i as f32 * w;
        let y = r.y + (r.h - 28.0) / 2.0;
        let opts = TextOpts { align: TextAlign::Center, ellipsis: true };
        let ink = if stale.is_empty() { t.text } else { t.text_dim };
        ui.draw_text(
            &format!("{} {}", cell.label, cell.picture),
            Rect::new(x, y, w, 14.0),
            &TextStyle::new(11.0, 400),
            ink,
            opts,
        );
        ui.draw_text(&cell.degrees, Rect::new(x, y + 14.0, w, 14.0), &TextStyle::new(12.0, 600), ink, opts);
    }
}

fn button(ui: &mut Ui<Msg>, key: &str, r: Rect, name: &str, action: Msg) {
    let t = ui.theme();
    let id = ui.make_id(key);
    let spec = Spec::clickable(Role::Button, name, action);
    let response = ui.widget(id, r, spec);
    if response.hovered || response.pressed {
        ui.fill(r, t.radius_md, if response.pressed { t.surface_pressed } else { t.hover });
    }
}

pub(super) fn battery_icon(status: &BatteryStatus) -> Icon {
    match status.tier() {
        BatteryTier::Disabled => Icon::Battery(100),
        BatteryTier::NoBattery => Icon::Plug,
        BatteryTier::Charging | BatteryTier::Plugged => Icon::BatteryCharging,
        BatteryTier::Warning => Icon::BatteryWarning,
        BatteryTier::Full | BatteryTier::Medium | BatteryTier::Low => Icon::Battery(status.percent),
    }
}

fn battery_chip(ui: &mut Ui<Msg>, data: &BarData, variant: &str, r: Rect, compact: bool) {
    let status = data.system.battery_status();
    let t = ui.theme();
    let open = data.actions.open == Some(PanelKind::Battery);
    let id = ui.make_id("battery");
    let label = status.tooltip();
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, &label, Msg::Open(PanelKind::Battery)));
    let hot = resp.hovered || resp.pressed || open;
    let chip = if compact { r } else { Rect::new(r.x, r.y + (r.h - 36.0).max(0.0) / 2.0, r.w, r.h.min(36.0)) };
    if resp.pressed {
        ui.fill(chip, 10.0, t.surface_pressed);
    } else if hot {
        ui.fill(chip, 10.0, t.accent_bg);
    }
    if resp.focus_visible {
        ui.stroke(chip, 10.0, 2.0, t.icon);
    }
    let icon_color = if status.is_low() {
        t.danger
    } else if status.available && status.saver {
        t.warn
    } else if hot {
        t.text
    } else {
        t.icon
    };
    let text_color = t.text;
    let icon = battery_icon(&status);
    let text = status.chip_text(variant == "details" && !compact);
    let paint = |ui: &mut Ui<Msg>| {
        if text.is_empty() {
            lucide::draw(ui, icon, chip, 18.0, icon_color);
        } else {
            let style = TextStyle::new(13.0, 600);
            let tw = ui.measure(&text, &style).x;
            let gap = 6.0;
            let content_w = (18.0 + gap + tw).min((chip.w - 12.0).max(18.0));
            let start_x = chip.x + ((chip.w - content_w) / 2.0).max(6.0);
            lucide::draw(ui, icon, Rect::new(start_x, chip.y, 18.0, chip.h), 18.0, icon_color);
            let text_x = start_x + 18.0 + gap;
            let text_w = (chip.right() - 6.0 - text_x).max(0.0);
            ui.draw_text(
                &text,
                Rect::new(text_x, chip.y, text_w, chip.h),
                &style,
                text_color,
                TextOpts { align: TextAlign::Start, ellipsis: true },
            );
        }
    };
    if !status.available {
        ui.opacity(0.45, paint);
    } else {
        paint(ui);
    }
}

/// The clipboard button, or the shelf's with how much lies there.
fn clip_button(ui: &mut Ui<Msg>, data: &BarData, shelf: bool, r: Rect) {
    let t = ui.theme();
    let (name, icon) =
        if shelf { (tr("Shelf"), Icon::Shelf) } else { (i18n::tr_in("widget", "Clipboard"), Icon::Clipboard) };
    let count = if shelf { data.clip.shelf } else { 0 };
    let name = if count > 0 { format!("{name}, {count}") } else { name.to_string() };
    button(ui, "clip", r, &name, Msg::Clipboard { shelf });
    if data.clip.open == Some(shelf) {
        ui.fill(r, t.radius_md, t.accent_bg);
    }
    let drop = data.clip.over.filter(|_| shelf);
    if let Some(on_it) = drop {
        ui.fill(r, t.radius_md, if on_it { t.accent } else { t.accent_bg });
        ui.stroke(r.inflate(-0.5), t.radius_md, 1.5, t.accent);
    }
    let ink = if drop == Some(true) { t.on_accent } else { t.icon };
    lucide::draw(ui, icon, r, 20.0, ink);
    if count > 0 {
        let text = if count > 99 { "99+".into() } else { count.to_string() };
        let style = TextStyle::new(10.0, 700);
        let w = (ui.measure(&text, &style).x + 7.0).max(15.0);
        let dot = Rect::new(r.x + r.w / 2.0 + 3.0, r.y + r.h / 2.0 + 1.0, w, 15.0);
        ui.fill(dot, 7.5, t.accent);
        ui.draw_text(&text, dot, &style, t.on_accent, TextOpts { align: TextAlign::Center, ellipsis: false });
    }
}

/// Draws `id` if it is one of the live widgets.
pub fn draw(ui: &mut Ui<Msg>, data: &BarData, id: &str, variant: &str, r: Rect, compact: bool) -> bool {
    let t = ui.theme();
    let readings = &data.readings;
    match id {
        "cpu" | "ram" | "gpu" | "network" | "ping" | "hardware" => {
            let list = bar_faces::gauges(id, readings, tr("ms"));
            let name: Vec<String> = list.iter().map(|g| format!("{} {}", g.label, g.text)).collect();
            button(ui, "load", r, &name.join(", "), Msg::Open(PanelKind::SystemLoad));
            gauges(ui, r, &list, bar_faces::style(variant), compact);
        }
        "quota_claude" | "quota_chatgpt" | "quota_gemini" => {
            let i = QUOTA_IDS.iter().position(|q| *q == id).unwrap_or(0);
            super::quota_view::face(ui, data, i, variant, r, compact);
        }
        "currency" => {
            let ((code, price), query) = match &readings.rate {
                Some((from, value, to)) => {
                    ((from.as_str(), format!("{value:.2} {to}")), format!("/currency 1 {from} {to}"))
                }
                None => (("", "—".into()), "/currency".into()),
            };
            button(ui, "currency", r, &format!("{} {code} {price}", tr("Currency")), Msg::AskChat(query));
            if compact {
                ui.glyph('\u{E8C7}', r, t.icon);
            } else if code.is_empty() {
                ui.glyph('\u{E8C7}', Rect::new(r.x + 4.0, r.y, 26.0, r.h), t.icon);
                view::label(ui, &price, Rect::new(r.x + 29.0, r.y, r.w - 33.0, r.h), false);
            } else {
                lines(ui, r, &price, code);
            }
        }
        "crypto" => ticker(ui, data, r, compact),
        "speedtest" => super::speed_face::draw(ui, data, variant, r, compact),
        "password" => {
            button(ui, "password", r, tr("Password Generator"), Msg::Open(PanelKind::Password));
            lucide::draw(ui, Icon::Key, r, 20.0, data.actions.ink(PanelKind::Password, t));
        }
        "clipboard" | "shelf" => clip_button(ui, data, id == "shelf", r),
        "tray" => {
            button(ui, "tray", r, tr("Tray"), Msg::Open(PanelKind::Tray));
            lucide::draw(ui, Icon::ChevronUp, r, 20.0, data.actions.ink(PanelKind::Tray, t));
        }
        "clock" if variant == "analog" => {
            button(ui, "clock", r, tr("Calendar"), Msg::Open(PanelKind::Calendar));
            analog(ui, r, &data.clock);
        }
        "clock" if variant == "date" && !compact => {
            button(ui, "clock", r, tr("Calendar"), Msg::Open(PanelKind::Calendar));
            let (_, month, day, _) = data.system.date;
            let date = bar_faces::long_date(month, day, i18n::language() == i18n::Language::Uk);
            let opts = TextOpts { align: TextAlign::Center, ellipsis: true };
            ui.draw_text(&date, r, &TextStyle::new(14.0, 400), t.text, opts);
        }
        "clock" if matches!(variant, "" | "digital") => {
            button(ui, "clock", r, tr("Calendar"), Msg::Open(PanelKind::Calendar));
            digital(ui, data, r, compact);
        }
        "battery" => battery_chip(ui, data, variant, r, compact),
        "weather" if matches!(variant, "day" | "week") => forecast_face(ui, data, variant, r, compact),
        "weather" if variant == "details" && !compact && data.weather.is_some() => {
            let now = data.weather.as_deref().unwrap_or_default();
            let more = data.weather_detail.as_deref().unwrap_or_default();
            button(ui, "weather", r, &format!("{now} {more}"), Msg::Open(PanelKind::Weather));
            // `city, condition`; the city alone when there is only the offline note.
            let city = now.split(" · ").nth(1).unwrap_or_default();
            let place = data.weather_tooltip.as_deref().filter(|_| !now.ends_with(tr(" · offline")));
            weather(ui, now, place.unwrap_or(city), r);
        }
        "volume" if variant == "slider" && !compact => {
            let value = data.system.volume.unwrap_or(0.0);
            let name = format!("{} {:.0}%", tr("Volume"), value * 100.0);
            button(ui, "volume", r, &name, Msg::Open(PanelKind::Volume));
            let glyph = if volume_look::silent(value, data.system.muted) { '\u{E74F}' } else { '\u{E767}' };
            ui.glyph(glyph, Rect::new(r.x + 4.0, r.y, 26.0, r.h), t.icon);
            let track = Rect::new(r.x + 34.0, r.y + r.h / 2.0 - 2.0, r.w - 44.0, 4.0);
            ui.fill(track, 2.0, t.border);
            ui.fill(Rect::new(track.x, track.y, track.w * value, 4.0), 2.0, t.accent);
            ui.fill(Rect::new(track.x + track.w * value - 5.0, track.y - 3.0, 10.0, 10.0), 5.0, t.accent);
        }
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use echo_core::bar_faces::{self, Crypto, TICKER_CHANGE_SIZE, TICKER_GAP, TICKER_PAD, TICKER_SIZE};

    #[test]
    fn forecast_faces_keep_their_action_and_name_in_small_placements() {
        use crate::shell::{
            popups::weather::{sample_now, WeatherMsg},
            view::{BarData, Msg},
        };
        use echo_core::weather::Forecast;
        use echo_ui::{Input, RecordingCanvas, Rect, Session, Theme};
        let mut data = BarData::default();
        data.weather_card.now = Some(sample_now());
        for forecast in [Forecast::Day, Forecast::Week] {
            let variant = if forecast == Forecast::Day { "day" } else { "week" };
            for (w, h, compact) in
                [(300.0, 40.0, false), (36.0, 36.0, true), (40.0, 240.0, false), (100.0, 24.0, false)]
            {
                let mut canvas = RecordingCanvas::new();
                let mut session = Session::new();
                let r = Rect::new(0.0, 0.0, w, h);
                session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], r, |ui| {
                    assert!(super::draw(ui, &data, "weather", variant, r, compact));
                });
                let hit = session
                    .frame()
                    .hits
                    .iter()
                    .find(|h| h.action == Some(Msg::Weather(WeatherMsg::Forecast(forecast))))
                    .unwrap();
                assert!(hit.name.starts_with(forecast.label()));
                assert!(hit.name.contains(&data.weather_card.now.as_ref().unwrap().city));
                assert!(hit.name.contains('°'));
            }
        }
    }

    /// The slot is sized before anything is measured: it must hold what DirectWrite draws.
    #[test]
    fn ticker_slot_holds_the_real_text() {
        let coins =
            [("ETH", 1575.0, 0.2), ("BTC", 104_250.0, -12.35), ("WWM", 888_888_888.0, 888.8), ("DOGE", 0.000123, -0.0)];
        echo_gfx::render_png(8.0, 8.0, 1.0, None, |p| {
            for (coin, price, change) in coins {
                let c = Crypto { coin: coin.into(), price, quote: "USD".into(), change };
                let parts = [
                    (c.coin.clone(), TICKER_SIZE, 400),
                    (bar_faces::crypto_price(price, "USD"), TICKER_SIZE, 600),
                    (bar_faces::crypto_change(change), TICKER_CHANGE_SIZE, 400),
                ];
                let mut real = 2.0 * (TICKER_GAP + TICKER_PAD);
                for (text, size, weight) in parts {
                    let style = super::super::canvas::text_style(
                        &echo_ui::TextStyle::new(size, weight),
                        echo_ui::TextAlign::Start,
                    );
                    real += p.measure_text(&text, &style, None)?.width;
                }
                let slot = bar_faces::ticker_width(&c);
                assert!(real <= slot && slot - real < 40.0, "{coin}: text {real}, slot {slot}");
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn battery_icon_maps_plugged_charging_and_discharging() {
        use super::super::lucide::Icon;
        use super::battery_icon;
        use echo_core::battery::from_power_status;

        assert_eq!(battery_icon(&from_power_status(1, 8, 60, 0, u32::MAX)), Icon::BatteryCharging);
        assert_eq!(battery_icon(&from_power_status(1, 0, 80, 0, u32::MAX)), Icon::BatteryCharging);
        assert_eq!(battery_icon(&from_power_status(1, 8, 100, 0, u32::MAX)), Icon::BatteryCharging);
        assert_eq!(battery_icon(&from_power_status(1, 0, 4, 0, u32::MAX)), Icon::BatteryCharging);
        assert_eq!(battery_icon(&from_power_status(0, 0, 80, 0, 8100)), Icon::Battery(80));
        assert_eq!(battery_icon(&from_power_status(0, 4, 12, 0, 1200)), Icon::BatteryWarning);
    }
}
