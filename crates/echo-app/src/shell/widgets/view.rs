//! One card layout for every widget, used by the chat feed, the companion panel and the pill.

use echo_core::widgets::{Card, Cmd};
use echo_ui::{Rect, Role, Spec, TextOpts, Ui};

const PAD: f32 = 12.0;
const TITLE_H: f32 = 22.0;
const HERO_H: f32 = 40.0;
const NOTE_H: f32 = 20.0;
const METER_H: f32 = 30.0;
const ROW_H: f32 = 30.0;
const MONO_H: f32 = 18.0;
const BUTTON_H: f32 = 28.0;
const ROWS: usize = 8;
const MONO_LINES: usize = 14;
/// Buttons in one line of the bottom strip.
const PER_LINE: usize = 4;

fn row_height(row: &echo_core::widgets::Row) -> f32 {
    if row.detail.is_empty() {
        ROW_H
    } else {
        ROW_H + 14.0
    }
}

pub fn height(card: &Card) -> f32 {
    let mut h = 2.0 * PAD + TITLE_H;
    if !card.hero.is_empty() {
        h += HERO_H;
    }
    if !card.note.is_empty() {
        h += NOTE_H;
    }
    if !card.date.is_empty() {
        h += NOTE_H;
    }
    h += card.meters.len() as f32 * METER_H;
    h += card.rows.iter().take(ROWS).map(row_height).sum::<f32>();
    let lines = if card.full_mono { card.mono.len() } else { card.mono.len().min(MONO_LINES) };
    h += lines as f32 * MONO_H;
    h += card.buttons.len().div_ceil(PER_LINE) as f32 * (BUTTON_H + 6.0);
    h
}

fn button<M: Clone>(ui: &mut Ui<'_, M>, key: &str, rect: Rect, text: &str, action: M) {
    let t = ui.theme();
    let id = ui.make_id(key);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, text, action));
    ui.fill(rect, t.radius_md, if r.hovered { t.fill_hover } else { t.fill });
    ui.stroke(rect, t.radius_md, 1.0, t.border);
    let width = ui.measure(text, &t.font_caption).x.min(rect.w - 8.0);
    let inner = Rect::new(rect.x + (rect.w - width) / 2.0, rect.y, width + 1.0, rect.h);
    ui.draw_text(text, inner, &t.font_caption, t.text, TextOpts { ellipsis: true, ..TextOpts::default() });
    if r.focused {
        ui.stroke(rect, t.radius_md, 2.0, t.accent);
    }
}

/// Draws the card at the top of `area`; `msg` turns a button press into the host's message.
pub fn paint<M: Clone>(ui: &mut Ui<'_, M>, card: &Card, area: Rect, msg: impl Fn(Cmd) -> M) {
    let t = ui.theme();
    let outer = Rect::new(area.x, area.y, area.w, height(card));
    ui.fill(outer, t.radius_lg, t.card);
    ui.stroke(outer, t.radius_lg, 1.0, t.border);
    let (x, w) = (area.x + PAD, area.w - 2.0 * PAD);
    let mut y = area.y + PAD;
    let one_line = TextOpts { ellipsis: true, ..TextOpts::default() };
    ui.draw_text(&card.title, Rect::new(x, y, w, TITLE_H), &t.font_strong, t.text_strong, one_line);
    y += TITLE_H;
    if !card.hero.is_empty() {
        ui.draw_text(&card.hero, Rect::new(x, y, w, HERO_H), &t.font_headline, t.accent, one_line);
        y += HERO_H;
    }
    if !card.note.is_empty() {
        ui.draw_text(&card.note, Rect::new(x, y, w, NOTE_H), &t.font_caption, t.text_dim, one_line);
        y += NOTE_H;
    }
    if !card.date.is_empty() {
        ui.draw_text(&card.date, Rect::new(x, y, w, NOTE_H), &t.font_caption, t.text_dim, one_line);
        y += NOTE_H;
    }
    for (label, share, value) in &card.meters {
        ui.draw_text(label, Rect::new(x, y, 60.0, NOTE_H), &t.font_caption, t.text, one_line);
        let value_w = (ui.measure(value, &t.font_caption).x + 1.0).min(w * 0.5);
        ui.draw_text(value, Rect::new(x + w - value_w, y, value_w, NOTE_H), &t.font_caption, t.text_dim, one_line);
        let track = Rect::new(x, y + NOTE_H + 1.0, w, 5.0);
        ui.fill(track, 2.5, t.fill);
        ui.fill(Rect::new(x, track.y, w * share, track.h), 2.5, t.accent);
        y += METER_H;
    }
    for (i, row) in card.rows.iter().take(ROWS).enumerate() {
        let rh = row_height(row);
        let row_rect = Rect::new(x, y, w, rh);
        let pad = if row.click.is_some() { 8.0 } else { 0.0 };
        if let Some(cmd) = &row.click {
            let id = ui.make_id(&format!("row-click-{i}"));
            let mut spec = Spec::clickable(Role::Button, &row.label, msg(cmd.clone()));
            spec.selected = row.selected;
            let r = ui.widget(id, row_rect, spec);
            if row.selected {
                ui.fill(row_rect, t.radius_md, t.accent_bg);
                ui.stroke(row_rect, t.radius_md, 1.0, t.accent);
            } else if r.hovered {
                ui.fill(row_rect, t.radius_md, t.fill_hover);
            }
        }
        let buttons_w = row.actions.len() as f32 * 76.0;
        let text_w = w - 2.0 * pad - buttons_w;
        let label_w = (ui.measure(&row.label, &t.font_body).x + 1.0).min(text_w * 0.6);
        ui.draw_text(&row.label, Rect::new(x + pad, y, label_w, ROW_H), &t.font_body, t.text, one_line);
        let value = Rect::new(x + pad + label_w + 8.0, y, (text_w - label_w - 14.0).max(0.0), ROW_H);
        ui.draw_text(&row.value, value, &t.font_caption, t.text_dim, one_line);
        if !row.detail.is_empty() {
            let detail_rect = Rect::new(x + pad, y + ROW_H - 6.0, text_w, 16.0);
            ui.draw_text(&row.detail, detail_rect, &t.font_caption, t.text_dim, one_line);
        }
        for (j, (text, cmd)) in row.actions.iter().enumerate() {
            let rect = Rect::new(x + w - buttons_w + j as f32 * 76.0, y + 3.0, 72.0, ROW_H - 6.0);
            button(ui, &format!("row-{i}-{j}"), rect, text, msg(cmd.clone()));
        }
        y += rh;
    }
    // Terminal output keeps its tail; confirmation addresses remain complete.
    for line in card.mono.iter().skip(if card.full_mono { 0 } else { card.mono.len().saturating_sub(MONO_LINES) }) {
        ui.draw_text(line, Rect::new(x, y, w, MONO_H), &t.font_caption, t.text, one_line);
        y += MONO_H;
    }
    let button_w = ((w - 6.0 * (PER_LINE as f32 - 1.0)) / PER_LINE as f32).min(120.0);
    for (i, (text, cmd)) in card.buttons.iter().enumerate() {
        let (column, line) = (i % PER_LINE, i / PER_LINE);
        let rect = Rect::new(
            x + column as f32 * (button_w + 6.0),
            y + 6.0 + line as f32 * (BUTTON_H + 6.0),
            button_w,
            BUTTON_H,
        );
        button(ui, &format!("button-{i}"), rect, text, msg(cmd.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            paint(ui, &card, area, std::convert::identity);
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
            paint(ui, &card, area, std::convert::identity);
        });
        let cmd = session
            .frame()
            .hits
            .iter()
            .find_map(|hit| match &hit.action {
                Some(Cmd::Run) => Some(Cmd::Run),
                _ => None,
            })
            .expect("Run button action");
        assert!(matches!(widget.press(&cmd, 0), Some(echo_core::widgets::Effect::Run(_))));
    }
}
