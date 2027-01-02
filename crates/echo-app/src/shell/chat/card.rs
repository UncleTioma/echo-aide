//! A widget as the old Echo chat showed it: tinted card, coloured title, big accent value.

use super::style::{self, hex, mono, text, Palette};
use super::view::Msg;
use echo_core::{
    i18n::tr,
    widgets::{Card, Cmd, Widget},
};
use echo_ui::{Color, Point, Rect, Ui};

pub const MAX_W: f32 = 512.0;
const PAD: f32 = 16.0;
/// Icon tile row and the rule under it.
const HEAD: f32 = 37.0;
const GAP: f32 = 16.0;
const HERO_H: f32 = 84.0;
const NOTE_H: f32 = 18.0;
const METER_H: f32 = 30.0;
const ROW_H: f32 = 30.0;
const TILE_H: f32 = 34.0;
const CAPTION_H: f32 = 24.0;
const MONO_H: f32 = 18.0;
const BUTTON_H: f32 = 28.0;
const ROWS: usize = 8;
const MONO_LINES: usize = 14;
const PER_LINE: usize = 4;

/// Accent and icon of each kind of widget.
pub fn look(widget: &Widget) -> (Color, char) {
    let (color, glyph) = match widget {
        Widget::Calculator { .. } => (0x34d399, '\u{E8EF}'),
        Widget::Currency { .. } => (0xfbbf24, style::COINS),
        Widget::Files { .. } => (0x38bdf8, '\u{E721}'),
        Widget::Hardware { .. } => (0x22d3ee, '\u{E950}'),
        Widget::IpCalc { .. } => (0x818cf8, '\u{E968}'),
        Widget::Map { .. } => (0xf87171, super::icons::MAP_PIN),
        Widget::News { .. } => (0x2dd4bf, '\u{E8A1}'),
        Widget::Password { .. } => (0x34d399, '\u{E8D7}'),
        Widget::Projects { .. } => (0xa78bfa, style::CODE),
        Widget::Stopwatch { .. } | Widget::Timer { .. } => (0xc084fc, '\u{E823}'),
        Widget::Sudoku { .. } => (0xf472b6, super::icons::GAMEPAD),
        Widget::LaunchConfirmation { .. } | Widget::Terminal { .. } => (0xc084fc, '\u{E756}'),
        Widget::Text { .. } => (0x818cf8, '\u{E8A5}'),
        Widget::Weather { .. } => (0xfacc15, '\u{E706}'),
        Widget::Workflow { .. } => (0xfbbf24, '\u{E945}'),
    };
    (hex(color), glyph)
}

/// Rows without buttons of a currency card are shown as tiles.
fn tiles(widget: &Widget, card: &Card) -> bool {
    matches!(widget, Widget::Currency { .. }) && card.rows.iter().all(|r| r.actions.is_empty())
}

fn tile_height(card: &Card) -> f32 {
    if card.rows.iter().take(ROWS).any(|r| !r.detail.is_empty()) {
        48.0
    } else {
        TILE_H
    }
}

fn max_rows(widget: &Widget) -> usize {
    if matches!(widget, Widget::Weather { .. }) {
        10
    } else {
        ROWS
    }
}

fn body_blocks(widget: &Widget, card: &Card) -> Vec<f32> {
    let mut blocks = Vec::new();
    if !card.hero.is_empty() {
        blocks.push(HERO_H);
    } else if !card.note.is_empty() {
        blocks.push(NOTE_H);
    }
    if !card.date.is_empty() {
        blocks.push(NOTE_H);
    }
    if !card.meters.is_empty() {
        blocks.push(card.meters.len() as f32 * METER_H);
    }
    let rows = card.rows.len().min(max_rows(widget));
    if rows > 0 {
        let th = tile_height(card);
        blocks.push(if tiles(widget, card) {
            CAPTION_H + rows.div_ceil(3) as f32 * (th + 8.0) - 8.0
        } else {
            rows as f32 * ROW_H
        });
    }
    if !card.mono.is_empty() {
        let lines = if card.full_mono { card.mono.len() } else { card.mono.len().min(MONO_LINES) };
        blocks.push(lines as f32 * MONO_H);
    }
    if !card.buttons.is_empty() {
        let lines = card.buttons.len().div_ceil(PER_LINE) as f32;
        blocks.push(lines * (BUTTON_H + 6.0) - 6.0);
    }
    blocks
}

pub fn height(widget: &Widget, card: &Card) -> f32 {
    let blocks = body_blocks(widget, card);
    2.0 * PAD + HEAD + blocks.iter().map(|h| h + GAP).sum::<f32>()
}

fn button(ui: &mut Ui<'_, Msg>, key: &str, rect: Rect, label: &str, action: Msg) {
    let p = Palette::of(ui.theme());
    let r = style::hit(ui, key, rect, label, action);
    ui.fill(rect, 8.0, p.tint(if r.hovered { 0.1 } else { 0.05 }));
    ui.stroke(rect, 8.0, 1.0, p.tint(0.1));
    style::centered(ui, label, rect, text(12.0, 500), p.ink2);
    style::focus_ring(ui, &r, 8.0);
}

/// Paints the card at the top of `area`.
pub fn paint(ui: &mut Ui<'_, Msg>, widget: &Widget, card: &Card, area: Rect, msg: impl Fn(Cmd) -> Msg) {
    let p = Palette::of(ui.theme());
    let (accent, glyph) = look(widget);
    let outer = Rect::new(area.x, area.y, area.w.min(MAX_W), height(widget, card));
    ui.fill(outer, 16.0, p.surface1);
    style::gradient(ui, outer, 16.0, p.tint(1.0), [0.0, 0.015, 0.03]);
    ui.stroke(outer, 16.0, 1.0, accent.with_alpha(0.2));
    let (x, w) = (outer.x + PAD, outer.w - 2.0 * PAD);
    let mut y = outer.y + PAD;
    let tile = Rect::new(x, y, 27.0, 27.0);
    ui.fill(tile, 8.0, accent.with_alpha(0.1));
    ui.stroke(tile, 8.0, 1.0, accent.with_alpha(0.2));
    style::glyph(ui, glyph, tile.center(), 14.0, accent);
    style::label(ui, &card.title, Rect::new(x + 35.0, y, w - 35.0, 27.0), text(12.0, 600), accent);
    // The source of the rates sits in the header as a badge.
    let badge = matches!(widget, Widget::Currency { .. }) && !card.hero.is_empty() && !card.note.is_empty();
    if badge {
        let bw = style::width_of(ui, &card.note, text(10.0, 500)) + 20.0;
        let r = Rect::new(x + w - bw, y + 3.0, bw, 21.0);
        ui.fill(r, 10.5, hex(0x10b981).with_alpha(0.15));
        ui.stroke(r, 10.5, 1.0, hex(0x10b981).with_alpha(0.3));
        style::centered(ui, &card.note, r, text(10.0, 500), hex(0x6ee7b7));
    }
    ui.fill(Rect::new(x, y + HEAD - 1.0, w, 1.0), 0.0, p.tint(0.05));
    y += HEAD + GAP;

    if !card.hero.is_empty() {
        let b = Rect::new(x, y, w, HERO_H);
        ui.fill(b, 12.0, p.tint(0.05));
        ui.stroke(b, 12.0, 1.0, p.tint(0.05));
        // "100 USD = 4 150 UAH" reads as a small question and a big answer.
        let (top, hero) = match card.hero.split_once(" = ") {
            Some((from, to)) => (from, to),
            None => (if badge { "" } else { card.note.as_str() }, card.hero.as_str()),
        };
        style::label(ui, top, Rect::new(b.x + 12.0, b.y + 12.0, b.w - 24.0, 18.0), mono(12.0, 400), p.ink4);
        let row = Rect::new(b.x + 12.0, b.y + 36.0, b.w - 24.0, 36.0);
        // A trailing currency code is set smaller than its number.
        let (number, unit) = match hero.rsplit_once(' ') {
            Some((n, u)) if u.len() <= 4 && u.chars().all(|c| c.is_ascii_uppercase()) => (n, u),
            _ => (hero, ""),
        };
        style::label(ui, number, row, mono(30.0, 800), accent);
        let mut used = style::width_of(ui, number, mono(30.0, 800));
        if !unit.is_empty() {
            let at = Rect::new(row.x + used + 6.0, row.y + 5.0, 60.0, 28.0);
            style::label(ui, unit, at, mono(18.0, 700), hex(0xfde68a));
            used += 6.0 + style::width_of(ui, unit, mono(18.0, 700));
        }
        if !badge && top != card.note && !card.note.is_empty() {
            let note = Rect::new(row.x + used + 8.0, row.y + 6.0, (row.w - used - 8.0).max(0.0), 30.0);
            style::right(ui, &card.note, note, mono(11.0, 400), p.ink4);
        }
        y += HERO_H + GAP;
    } else if !card.note.is_empty() {
        style::label(ui, &card.note, Rect::new(x, y, w, NOTE_H), text(12.0, 400), p.ink4);
        y += NOTE_H + GAP;
    }
    if !card.date.is_empty() {
        style::glyph(ui, '\u{E823}', Point::new(x + 7.0, y + NOTE_H / 2.0), 11.0, p.ink4);
        style::label(ui, &card.date, Rect::new(x + 18.0, y, w - 18.0, NOTE_H), mono(11.0, 400), p.ink4);
        y += NOTE_H + GAP;
    }
    if !card.meters.is_empty() {
        for (name, share, value) in &card.meters {
            style::label(ui, name, Rect::new(x, y, 80.0, 18.0), text(12.0, 600), p.ink2);
            style::right(ui, value, Rect::new(x + 80.0, y, w - 80.0, 18.0), mono(11.0, 400), p.ink4);
            let track = Rect::new(x, y + 21.0, w, 5.0);
            ui.fill(track, 2.5, p.tint(0.08));
            ui.fill(Rect::new(x, track.y, w * share, track.h), 2.5, accent);
            y += METER_H;
        }
        y += GAP;
    }
    if !card.rows.is_empty() {
        if tiles(widget, card) {
            let caption = tr("Rates").to_uppercase();
            style::label(ui, &caption, Rect::new(x, y, w * 0.5, 18.0), text(11.0, 600), p.ink4);
            if card.rows.iter().any(|r| r.click.is_some()) {
                style::right(
                    ui,
                    tr("Click to select"),
                    Rect::new(x + w * 0.5, y, w * 0.5, 18.0),
                    mono(10.0, 400),
                    p.ink5,
                );
            }
            y += CAPTION_H;
            let th = tile_height(card);
            let tw = (w - 16.0) / 3.0;
            for (i, row) in card.rows.iter().take(max_rows(widget)).enumerate() {
                let r = Rect::new(x + (i % 3) as f32 * (tw + 8.0), y + (i / 3) as f32 * (th + 8.0), tw, th);
                let hovered = if let Some(cmd) = &row.click {
                    let hit = style::hit(ui, &format!("tile-{i}"), r, &row.label, msg(cmd.clone()));
                    style::focus_ring(ui, &hit, 12.0);
                    hit.hovered
                } else {
                    false
                };
                let (fill, border) = if row.selected {
                    (accent.with_alpha(0.12), accent.with_alpha(0.55))
                } else if hovered {
                    (p.tint(0.1), p.tint(0.15))
                } else {
                    (p.tint(0.05), p.tint(0.05))
                };
                ui.fill(r, 12.0, fill);
                ui.stroke(r, 12.0, 1.0, border);
                let top_h = if row.detail.is_empty() { r.h } else { 24.0 };
                style::label(ui, &row.label, Rect::new(r.x + 10.0, r.y, r.w * 0.4, top_h), text(12.0, 700), p.ink2);
                let value = Rect::new(r.x + r.w * 0.35, r.y, r.w * 0.65 - 10.0, top_h);
                style::right(ui, &row.value, value, mono(12.0, 600), hex(0xfcd34d));
                if !row.detail.is_empty() {
                    let color = if row.detail.starts_with('+') {
                        ui.theme().ok
                    } else if row.detail.starts_with('-') {
                        ui.theme().danger
                    } else {
                        p.ink4
                    };
                    style::label(
                        ui,
                        &row.detail,
                        Rect::new(r.x + 10.0, r.y + 24.0, r.w - 20.0, 18.0),
                        mono(10.0, 400),
                        color,
                    );
                }
            }
            y += card.rows.len().min(max_rows(widget)).div_ceil(3) as f32 * (th + 8.0) - 8.0 + GAP;
        } else {
            for (i, row) in card.rows.iter().take(max_rows(widget)).enumerate() {
                let buttons_w = row.actions.len() as f32 * 70.0;
                let text_w = w - buttons_w;
                let label_w = style::width_of(ui, &row.label, text(12.0, 600)).min(text_w * 0.6);
                style::label(ui, &row.label, Rect::new(x, y, label_w, ROW_H), text(12.0, 600), p.ink2);
                let value = Rect::new(x + label_w + 8.0, y, (text_w - label_w - 14.0).max(0.0), ROW_H);
                style::label(ui, &row.value, value, mono(11.0, 400), p.ink4);
                for (j, (name, cmd)) in row.actions.iter().enumerate() {
                    let r = Rect::new(x + text_w + j as f32 * 70.0, y + 3.0, 66.0, ROW_H - 6.0);
                    button(ui, &format!("row-{i}-{j}"), r, name, msg(cmd.clone()));
                }
                y += ROW_H;
            }
            y += GAP;
        }
    }
    // Terminal output keeps its tail; confirmation addresses remain complete.
    if !card.mono.is_empty() {
        for line in card.mono.iter().skip(if card.full_mono { 0 } else { card.mono.len().saturating_sub(MONO_LINES) }) {
            style::label(ui, line, Rect::new(x, y, w, MONO_H), mono(12.0, 400), p.ink3);
            y += MONO_H;
        }
        y += GAP;
    }
    let bw = ((w - 6.0 * (PER_LINE as f32 - 1.0)) / PER_LINE as f32).min(112.0);
    for (i, (name, cmd)) in card.buttons.iter().enumerate() {
        let name = if matches!(cmd, Cmd::Refresh) { tr("Refresh") } else { name.as_str() };
        let r = Rect::new(
            x + (i % PER_LINE) as f32 * (bw + 6.0),
            y + (i / PER_LINE) as f32 * (BUTTON_H + 6.0),
            bw,
            BUTTON_H,
        );
        button(ui, &format!("button-{i}"), r, name, msg(cmd.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::hub::{Day, SkyData};
    use echo_core::widgets::{Load, Weather};
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};

    #[test]
    fn confirmation_card_draws_the_complete_address() {
        let address = format!("https://example.com/{}", "a".repeat(1800));
        let widget = echo_core::widgets::Widget::LaunchConfirmation {
            address: address.clone(),
            launch: Some((address, String::new())),
        };
        let card = widget.card(0);
        assert!(card.mono.len() > MONO_LINES);
        let area = Rect::new(0.0, 0.0, 420.0, 3000.0);
        let mut canvas = echo_ui::RecordingCanvas::new();
        let mut session = echo_ui::Session::new();
        session.run(&mut canvas, &echo_ui::Theme::dark(), 1.0, &echo_ui::Input::default(), area, |ui| {
            paint(ui, &widget, &card, area, |cmd| Msg::Widget("confirm".into(), cmd));
        });
        let drawn: Vec<_> = canvas
            .ops
            .iter()
            .filter_map(|op| match op {
                echo_ui::DrawOp::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(&drawn[1..=card.mono.len()], card.mono.iter().map(String::as_str).collect::<Vec<_>>());
    }

    #[test]
    fn ready_terminal_card_exposes_a_run_action() {
        let plan = echo_core::commands::ExecPlan {
            program: "ping".into(),
            args: vec!["example.com".into()],
            line_filter: None,
        };
        let mut widget = echo_core::widgets::Widget::Terminal {
            command: plan.preview(),
            lines: Vec::new(),
            status: echo_core::widgets::TermStatus::Ready,
            plan: Some(plan),
        };
        let card = widget.card(0);
        let area = Rect::new(0.0, 0.0, 480.0, 400.0);
        let mut canvas = echo_ui::RecordingCanvas::new();
        let mut session = echo_ui::Session::new();
        session.run(&mut canvas, &echo_ui::Theme::dark(), 1.0, &echo_ui::Input::default(), area, |ui| {
            paint(ui, &widget, &card, area, |cmd| Msg::Widget("ready".into(), cmd));
        });
        let cmd = session
            .frame()
            .hits
            .iter()
            .find_map(|hit| match &hit.action {
                Some(Msg::Widget(_, Cmd::Run)) => Some(Cmd::Run),
                _ => None,
            })
            .expect("Run button action");
        assert!(matches!(widget.press(&cmd, 0), Some(echo_core::widgets::Effect::Run(_))));
    }

    #[test]
    fn weather_card_draws_all_forecast_rows_with_matching_height() {
        let base = Weather {
            city: "Kyiv".into(),
            temp: 2.0,
            min: 0.0,
            max: 5.0,
            condition: "Clear".into(),
            wind: 5.0,
            humidity: 60,
            ..Weather::default()
        };
        let without_daily = Widget::Weather { city: Some("Kyiv".into()), state: Load::Ready(base.clone()) };
        let plain_h = height(&without_daily, &without_daily.card(0));

        let daily = (0..8)
            .map(|i| Day { date: format!("2026-12-{:02}", 21 + i), min: i as f64, max: (i + 5) as f64, code: 0 })
            .collect();
        let widget = Widget::Weather {
            city: Some("Kyiv".into()),
            state: Load::Ready(Weather { sky: SkyData { daily, ..SkyData::default() }, ..base }),
        };
        let card = widget.card(0);
        assert_eq!(card.rows.len(), 10);
        let h = height(&widget, &card);
        assert_eq!(h - plain_h, 7.0 * ROW_H);

        let area = Rect::new(0.0, 0.0, MAX_W, h);
        let mut canvas = RecordingCanvas::new();
        Session::<Msg>::new().run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), area, |ui| {
            paint(ui, &widget, &card, area, |cmd| Msg::Widget("w".into(), cmd));
        });
        assert!(canvas.ops.iter().any(|op| matches!(op, DrawOp::Text { text, .. } if text == "Mon")));
        let last_y = canvas
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, rect, .. } if text == "7° / 12°" => Some(rect.bottom()),
                _ => None,
            })
            .max_by(f32::total_cmp)
            .expect("last forecast row painted");
        assert!(last_y < h);
    }
}
