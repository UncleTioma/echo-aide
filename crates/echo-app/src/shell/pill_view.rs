//! The pill input's views, shared by the live window and the offscreen renders.

use crate::shell::{
    lucide::{self, Icon},
    widgets::view as card,
};
use echo_core::{
    i18n::tr,
    pill_input::{
        answer::{Answer, Status, HEADER_H, PAD},
        layout::{FIELD_H, WIDTH},
        Item, ItemKind, PillInput,
    },
    voice::{self, Phase},
    widgets::{Card, Cmd},
};
use echo_ui::{FieldResponse, Markdown, Point, Rect, Role, Spec, TextOpts, Theme, Ui};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Aliases,
    Pick(usize),
    Copy,
    OpenInChat,
    /// The field's microphone.
    Voice,
    /// A button of the answer's widget.
    Widget(Cmd),
}

pub const ROW_H: f32 = 40.0;
/// Space between the header line and the text.
const TOP: f32 = 4.0;
const LIST_PAD: f32 = 6.0;

/// The text box draws no chrome of its own: the pill around it is the field, as on the bar.
pub fn field_theme(theme: &Theme) -> Theme {
    let mut t = theme.clone();
    let none = theme.text.with_alpha(0.0);
    for look in [&mut t.field.rest, &mut t.field.hover, &mut t.field.focused, &mut t.field.disabled] {
        look.fill = none;
        look.border = none;
    }
    t
}

/// The bar pill's fill, outline and sparkle mark.
fn pill_shell(ui: &mut Ui<'_, Msg>, r: Rect) {
    let t = ui.theme().clone();
    ui.fill(r, FIELD_H / 2.0, t.accent_bg);
    ui.stroke(r, FIELD_H / 2.0, 1.0, t.accent_line);
}

fn mark(ui: &mut Ui<'_, Msg>, r: Rect) {
    let color = ui.theme().icon;
    lucide::draw(ui, Icon::Sparkles, Rect::new(r.x + 9.0, r.y, 26.0, r.h), 26.0, color);
}

fn round_button(ui: &mut Ui<'_, Msg>, key: &str, rect: Rect, name: &str, action: Msg, on: bool) {
    let t = ui.theme().clone();
    let id = ui.make_id(key);
    let mut spec = Spec::clickable(Role::Button, name, action);
    spec.focusable = false;
    if key == "aliases" {
        spec.expanded = Some(on);
    }
    if ui.widget(id, rect, spec).hovered || on {
        ui.fill(rect, rect.h / 2.0, t.hover);
    }
}

/// The field inside the pill; `bounds` is `WIDTH` × `FIELD_H`.
pub fn field(ui: &mut Ui<'_, Msg>, input: &mut PillInput, busy: bool) -> FieldResponse {
    let t = ui.theme().clone();
    let r = ui.remaining();
    pill_shell(ui, r);
    mark(ui, r);
    ui.set_static_carets(true);
    let hint = tr(if busy { "Thinking… Type next prompt" } else { "Ask Echo…" });
    // The box pads its text, so it starts left of where the bar pill's text does.
    let out = ui.text_field_at(
        Rect::new(r.x + 35.0, r.y + 4.0, r.w - 35.0 - 76.0, r.h - 8.0),
        tr("Ask Echo"),
        &mut input.text,
        hint,
    );
    if let Some(id) = out.response.id {
        ui.request_focus(id);
    }
    let mic = Rect::new(r.right() - 40.0, r.y + 6.0, 32.0, 32.0);
    let chevron = Rect::new(mic.x - 34.0, mic.y, 32.0, 32.0);
    let open = input.alias_menu();
    round_button(ui, "aliases", chevron, tr("Aliases"), Msg::Aliases, open);
    ui.glyph(if open { '\u{E70E}' } else { '\u{E70D}' }, chevron, t.icon);
    round_button(ui, "mic", mic, tr("Voice mode"), Msg::Voice, false);
    lucide::draw(ui, Icon::Mic, mic, 20.0, t.icon);
    out
}

/// The icon and the words of a voice state.
pub fn voice_status(view: &voice::View) -> (char, &str) {
    match view.phase {
        Phase::Listening => ('\u{E720}', tr("Listening…")),
        Phase::Transcribing => ('\u{E720}', tr("Recognizing…")),
        Phase::Thinking => ('\u{E8F2}', tr("Thinking…")),
        Phase::Speaking => ('\u{E767}', tr("Speaking…")),
        Phase::Failed => ('\u{E783}', view.text.as_str()),
        Phase::Idle => ('\u{E720}', ""),
    }
}

/// Voice mode in the field's place: what Echo is doing, the level, the recognized words.
pub fn voice(ui: &mut Ui<'_, Msg>, view: &voice::View) {
    let t = ui.theme().clone();
    let r = ui.remaining();
    pill_shell(ui, r);
    mark(ui, r);
    let (glyph, status) = voice_status(view);
    // The state's own icon sits where the bar pill has its microphone.
    ui.glyph(glyph, Rect::new(r.right() - 40.0, r.y, 32.0, r.h), t.icon);
    let one_line = TextOpts { ellipsis: true, ..TextOpts::default() };
    let x = r.x + 43.0;
    let end = r.right() - 46.0;
    if view.phase == Phase::Failed {
        ui.draw_text(status, Rect::new(x, r.y, end - x, r.h), &t.font_body, t.text, one_line);
        return;
    }
    let status_w = ui.measure(status, &t.font_body).x.min(end - x);
    ui.draw_text(status, Rect::new(x, r.y, status_w + 2.0, r.h), &t.font_body, t.text, one_line);
    let rest = x + status_w + 12.0;
    if view.phase == Phase::Listening {
        let track = Rect::new(rest, r.y + r.h / 2.0 - 2.0, (end - rest).max(0.0), 4.0);
        ui.fill(track, 2.0, t.hover);
        ui.fill(Rect::new(track.x, track.y, track.w * view.level, track.h), 2.0, t.accent);
    } else {
        ui.draw_text(
            &view.text,
            Rect::new(rest, r.y, (end - rest).max(0.0), r.h),
            &t.font_caption,
            t.text_dim,
            one_line,
        );
    }
}

/// Height of the list panel for `rows` suggestions, before the screen limits it.
pub fn list_height(rows: usize) -> f32 {
    rows as f32 * ROW_H + 2.0 * LIST_PAD
}

/// The scroll offset that keeps row `selected` inside a panel of `height`.
pub fn reveal(offset: f32, selected: usize, height: f32) -> f32 {
    let top = selected as f32 * ROW_H;
    offset.min(top).max(top + ROW_H - (height - 2.0 * LIST_PAD)).max(0.0)
}

fn glyph(kind: ItemKind) -> char {
    match kind {
        ItemKind::App => '\u{E71D}',
        ItemKind::Alias => '\u{E8B7}',
        ItemKind::Calc => '\u{E8EF}',
        ItemKind::Web => '\u{E774}',
        ItemKind::Ask => '\u{E8F2}',
        ItemKind::Command => '\u{E756}',
    }
}

/// Suggestions, drawn from the top of `bounds`; rows outside `height` are clipped.
pub fn list(ui: &mut Ui<'_, Msg>, items: &[Item], selected: usize, offset: f32, height: f32) {
    let t = ui.theme().clone();
    let viewport = Rect::new(LIST_PAD, LIST_PAD, WIDTH - 2.0 * LIST_PAD, height - 2.0 * LIST_PAD);
    ui.clip(viewport, 0.0, |ui| {
        for (i, item) in items.iter().enumerate() {
            let row = Rect::new(viewport.x, viewport.y + i as f32 * ROW_H - offset, viewport.w, ROW_H);
            if row.bottom() <= viewport.y || row.y >= viewport.bottom() {
                continue;
            }
            let id = ui.make_id(&("suggestion", i));
            let mut spec = Spec::clickable(Role::ListItem, &item.title, Msg::Pick(i));
            spec.selected = i == selected;
            let response = ui.widget(id, row, spec);
            if i == selected || response.hovered {
                ui.fill(row, t.radius_md, if i == selected { t.selected } else { t.hover });
            }
            ui.glyph(glyph(item.kind), Rect::new(row.x + 8.0, row.y + 8.0, 24.0, 24.0), t.accent);
            let text = row.x + 40.0;
            let title_w = ui.measure(tr(&item.title), &t.font_body).x.min(row.w * 0.55);
            ui.draw_text(
                tr(&item.title),
                Rect::new(text, row.y, title_w + 2.0, row.h),
                &t.font_body,
                t.text,
                TextOpts { ellipsis: true, ..TextOpts::default() },
            );
            let detail = text + title_w + 12.0;
            ui.draw_text(
                &item.detail,
                Rect::new(detail, row.y, (row.right() - detail - 8.0).max(0.0), row.h),
                &t.font_caption,
                t.text_dim,
                TextOpts { ellipsis: true, ..TextOpts::default() },
            );
        }
    });
}

const NOTICE_GAP: f32 = 8.0;
const NOTICE_LINE: f32 = 16.0;

/// Greedy word wrap; a single word wider than `width` is left to the ellipsis.
fn wrap(text: &str, width: f32, mut measure: impl FnMut(&str) -> f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if measure(&format!("{line} {word}")) <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

fn header_button(ui: &mut Ui<'_, Msg>, r: Rect, text: &str, action: Msg, enabled: bool) {
    ui.disabled(!enabled, |ui| {
        ui.button_at(r, text, action);
    });
}

/// An answer that is a widget: the question, the two header buttons and the card.
pub fn widget_scrolled(
    ui: &mut Ui<'_, Msg>,
    prompt: &str,
    shown: &Card,
    scroll: f32,
    max_h: f32,
    theme: &Theme,
) -> f32 {
    let t = theme;
    let (copy_w, chat_w) = (92.0, 130.0);
    let chat = Rect::new(WIDTH - PAD - chat_w, 6.0, chat_w, 28.0);
    let copy = Rect::new(chat.x - 8.0 - copy_w, 6.0, copy_w, 28.0);
    ui.draw_text(
        prompt,
        Rect::new(PAD, 6.0, copy.x - PAD - 8.0, 28.0),
        &t.font_caption,
        t.text_dim,
        TextOpts { ellipsis: true, ..TextOpts::default() },
    );
    header_button(ui, copy, tr("Copy"), Msg::Copy, true);
    header_button(ui, chat, tr("Open in chat"), Msg::OpenInChat, true);
    let card_h = card::height(shown);
    let top = HEADER_H + 4.0;
    let view_h = card_h.min((max_h - top - PAD).max(60.0));
    let viewport = Rect::new(PAD, top, WIDTH - 2.0 * PAD, view_h);
    let paint_area = Rect::new(PAD, top - scroll.max(0.0), WIDTH - 2.0 * PAD, card_h);
    ui.clip(viewport, 0.0, |ui| card::paint(ui, shown, paint_area, Msg::Widget));
    viewport.bottom() + PAD
}

/// The answer panel. Lays the text out, lets `answer` pick its height, and returns it.
/// The buttons sit in the header so the growing bottom edge never hides them.
pub fn answer(ui: &mut Ui<'_, Msg>, answer: &mut Answer, md: &mut Markdown, theme: &Theme) -> f32 {
    let body_w = WIDTH - 2.0 * PAD;
    let style = theme.font_body;
    let text_h =
        if answer.text().is_empty() { ui.measure("Ag", &style).y } else { md.layout(body_w, theme, ui.canvas()) };
    let notice = wrap(&answer.notice, body_w, |s| ui.measure(s, &theme.font_caption).x);
    let notice_h = if notice.is_empty() { 0.0 } else { NOTICE_GAP + notice.len() as f32 * NOTICE_LINE };
    let content = text_h + TOP + notice_h;
    let height = answer.layout(content);
    let t = theme;
    let done = answer.status() == Status::Done;
    let (copy_w, chat_w) = (92.0, 130.0);
    let chat = Rect::new(WIDTH - PAD - chat_w, 6.0, chat_w, 28.0);
    let copy = Rect::new(chat.x - 8.0 - copy_w, 6.0, copy_w, 28.0);
    ui.draw_text(
        &answer.prompt,
        Rect::new(PAD, 6.0, copy.x - PAD - 8.0, 28.0),
        &t.font_caption,
        t.text_dim,
        TextOpts { ellipsis: true, ..TextOpts::default() },
    );
    header_button(ui, copy, tr("Copy"), Msg::Copy, done);
    header_button(ui, chat, tr("Open in chat"), Msg::OpenInChat, done);
    ui.line(Point::new(PAD, HEADER_H - 1.0), Point::new(WIDTH - PAD, HEADER_H - 1.0), 1.0, t.border);
    let viewport = Rect::new(PAD, HEADER_H, body_w, answer.viewport_h());
    let origin = Point::new(PAD, HEADER_H + TOP - answer.scroll());
    ui.clip(viewport, 0.0, |ui| {
        if answer.text().is_empty() {
            ui.draw_text(
                tr("Thinking"),
                Rect::new(PAD, HEADER_H + TOP, body_w, 24.0),
                &style,
                t.text_dim,
                TextOpts::default(),
            );
        } else {
            md.paint_in_ui(ui, origin, |_| None);
        }
        for (i, line) in notice.iter().enumerate() {
            let y = origin.y + text_h + NOTICE_GAP + i as f32 * NOTICE_LINE;
            let row = Rect::new(PAD, y, body_w, NOTICE_LINE);
            ui.draw_text(line, row, &t.font_caption, t.text_dim, TextOpts::default());
        }
    });
    height
}
