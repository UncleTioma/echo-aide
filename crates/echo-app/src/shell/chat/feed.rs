//! The message feed and the empty state: widget grid and example prompts.

use super::card;
use super::icons::{GAMEPAD, MAP_PIN};
use super::provider;
use super::style::{self, hex, text, Palette};
use super::view::{Body, ChatData, ChatView, Item, Msg, GAP};
use echo_brain::providers::chatgpt::USAGE_URL;
use echo_core::{
    chat::{
        attach::{PromptIcon, EXAMPLE_PROMPTS},
        suggest::clock_label,
        ChatMessage,
    },
    i18n::{language, tr, Language},
    widgets::Widget,
};
use echo_ui::{Cursor, Event, Markdown, MarkdownHit, Point, Rect, Role, Spec, TextPos, Ui};
use std::collections::HashMap;

const LINE_H: f32 = 20.0;
const BUBBLE_LINE: f32 = 19.5;
pub const CHIP_H: f32 = 26.0;
/// Card padding, header, rule and the space under it.
const CARD_TOP: f32 = 16.0 + 22.0 + 10.0 + 1.0 + 12.0;
const CAPTION_H: f32 = 23.0;
const CARD_BOTTOM: f32 = 16.0;
const CONTINUE_H: f32 = 36.0;
const TIME_H: f32 = 19.0;

/// Text picked with the mouse in one answer.
pub struct Selection {
    /// The message it is in.
    key: String,
    anchor: TextPos,
    head: TextPos,
    pub text: String,
}

/// Drag over a markdown answer selects; a plain click clears. Runs before the answer is
/// painted so that links and copy buttons stay on top.
fn select_drag(
    ui: &mut Ui<'_, Msg>,
    md: &Markdown,
    key: &str,
    area: Rect,
    selection: &mut Option<Selection>,
) {
    let id = ui.make_id("select");
    let mut spec: Spec<Msg> = Spec::new(Role::Pane, "");
    spec.draggable = true;
    spec.cursor = Cursor::IBeam;
    ui.widget(id, area, spec);
    let drags: Vec<(Option<Point>, Point)> = ui
        .events()
        .iter()
        .filter_map(|e| match e {
            Event::DragStart { id: i, pos, origin } if *i == id => Some((Some(*origin), *pos)),
            Event::DragMove { id: i, pos, .. } if *i == id => Some((None, *pos)),
            _ => None,
        })
        .collect();
    if ui.events().iter().any(|e| matches!(e, Event::Click { id: i, .. } if *i == id)) {
        *selection = None;
    }
    for (origin, pos) in drags {
        let mut at = |p: Point| {
            let local = Point::new(p.x - area.x, p.y - area.y);
            md.pos_at(local, |s, style| ui.measure(s, style).x)
        };
        let Some(head) = at(pos) else { continue };
        if let Some(anchor) = origin.and_then(&mut at) {
            *selection = Some(Selection { key: key.to_owned(), anchor, head, text: String::new() });
        }
        if let Some(s) = selection.as_mut().filter(|s| s.key == key) {
            s.head = head;
            s.text = md.selected_text(s.anchor, head);
        }
    }
}

fn paint_selection(ui: &mut Ui<'_, Msg>, md: &Markdown, key: &str, origin: Point, selection: &Option<Selection>) {
    let Some(s) = selection.as_ref().filter(|s| s.key == key) else { return };
    let rects = md.selection_rects(s.anchor, s.head, |t, style| ui.measure(t, style).x);
    for r in rects {
        ui.fill(Rect::new(origin.x + r.x, origin.y + r.y, r.w, r.h), 2.0, hex(0x3b82f6).with_alpha(0.35));
    }
}

pub const BUBBLE_STYLE: echo_ui::TextStyle = text(12.0, 400);

/// The width of the text inside an assistant card.
pub fn body_width(column: f32) -> f32 {
    (column - 34.0).max(40.0)
}

pub fn height(item: &Item, m: &ChatMessage, user: bool, resume: bool) -> f32 {
    let chips = m.attachments.len() as f32 * (CHIP_H + 4.0);
    if user {
        let bubble = item.lines() as f32 * BUBBLE_LINE + 20.0;
        return chips + bubble + TIME_H + GAP;
    }
    let caption = if matches!(item.body, Body::Widget(_)) { 0.0 } else { CAPTION_H };
    let resume = if resume || plan_limit(m) { CONTINUE_H } else { 0.0 };
    CARD_TOP + chips + item.body_h + caption + resume + CARD_BOTTOM + GAP
}

/// The ChatGPT plan's limit cut this answer off: what is left of the plan comes first.
fn plan_limit(m: &ChatMessage) -> bool {
    m.extra.get(super::conversation::PLAN_LIMIT_KEY).and_then(|v| v.as_bool()) == Some(true)
}

fn is_uk() -> bool {
    language() == Language::Uk
}

fn prompt_glyph(icon: PromptIcon) -> char {
    match icon {
        PromptIcon::Code => style::CODE,
        PromptIcon::Globe => '\u{E774}',
        PromptIcon::Coins => style::COINS,
        PromptIcon::Weather => '\u{E706}',
        PromptIcon::Calc => '\u{E8EF}',
        PromptIcon::Terminal => '\u{E756}',
        PromptIcon::Activity => '\u{E9D9}',
        PromptIcon::Network => '\u{E968}',
        PromptIcon::Zap => '\u{E945}',
        PromptIcon::CheckSquare => '\u{E9D5}',
    }
}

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

impl ChatView {
    pub(super) fn paint_feed(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>, rect: Rect) -> bool {
        let p = Palette::of(ui.theme());
        for state in self.news_states.values_mut() {
            state.list_rect = Rect::default();
        }
        if data.messages.is_empty() {
            self.paint_home(ui, rect);
            return false;
        }
        let track = Rect::new(rect.right() - 18.0, rect.y + 4.0, 6.0, (rect.h - 8.0).max(0.0));
        let thumb_id = ui.make_id("feed-thumb");
        for event in ui.events() {
            match event {
                Event::DragStart { id, .. } if *id == thumb_id => self.thumb_start = self.feed.offset(),
                Event::DragMove { id, delta, .. } if *id == thumb_id => {
                    self.feed.scroll_to(self.feed.drag_offset(self.thumb_start, delta.y, track.h));
                }
                _ => {}
            }
        }
        let (x, width) = super::view::column(rect);
        let selection = &mut self.selection;
        let news_states = &mut self.news_states;
        let mut again = false;
        ui.clip(rect, 0.0, |ui| {
            for i in self.feed.visible(0.0) {
                let m = data.messages[i];
                let key = super::view::key_of(i, m);
                let area = Rect::new(x, rect.y + self.feed.item_y(i), width, self.feed.height(i));
                let Some(item) = self.cache.get(&key) else { continue };
                ui.with_id(&key, |ui| {
                    let last = i + 1 == data.messages.len();
                    let time = clock_label(&m.created_at, data.zone_secs, is_uk());
                    if m.role == "user" {
                        paint_user(ui, m, item, area, &time);
                    } else {
                        let flags = (data.streaming && last, data.can_continue && last);
                        again |= paint_answer(
                            ui,
                            data,
                            m,
                            item,
                            area,
                            flags,
                            (&time, &key, selection, news_states, rect),
                        );
                    }
                });
            }
        });
        if let Some((y, h)) = self.feed.thumb(track.h) {
            let thumb = Rect::new(track.x, track.y + y, track.w, h);
            let mut spec: Spec<Msg> = Spec::new(Role::Pane, "");
            spec.draggable = true;
            let r = ui.widget(thumb_id, thumb, spec);
            ui.fill(thumb, 3.0, p.tint(if r.hovered || r.pressed { 0.35 } else { 0.18 }));
        }
        if !self.feed.following() {
            let button = Rect::new(rect.right() - 56.0, rect.bottom() - 40.0, 32.0, 32.0);
            ui.fill(button, 16.0, p.surface1);
            ui.stroke(button, 16.0, 1.0, p.tint(0.15));
            let name = tr("Scroll to the newest message");
            style::icon(ui, "to-end", button, '\u{E70D}', 14.0, name, Msg::ToEnd);
        }
        again
    }

    fn paint_home(&self, ui: &mut Ui<'_, Msg>, rect: Rect) {
        let p = Palette::of(ui.theme());
        let at = |id: &str| self.home.iter().position(|h| h == id);
        let mut cards: Vec<_> = HOME.iter().filter(|c| self.home.is_empty() || at(c.0).is_some()).collect();
        cards.sort_by_key(|c| at(c.0));
        let w = (rect.w - 40.0).clamp(200.0, 672.0);
        let cols = if w >= 560.0 { 4 } else { 2 };
        let cw = (w - 8.0 * (cols as f32 - 1.0)) / cols as f32;
        let (card_h, rows) = (88.0, cards.len().div_ceil(cols));
        let prompt_cols = cols;
        let prompt_rows = 4_usize.div_ceil(prompt_cols);
        let grid_h = rows as f32 * (card_h + 8.0) - 8.0;
        let total = 26.0 + grid_h + 12.0 + 11.0 + 20.0 + 8.0 + prompt_rows as f32 * 39.0;
        let x = rect.x + (rect.w - w) / 2.0;
        let mut y = rect.y + ((rect.h - total) / 2.0).max(4.0);
        ui.clip(rect, 0.0, |ui| {
            style::sparkles(ui, Point::new(x + 11.0, y + 8.0), 15.0, hex(0x60a5fa));
            let title = tr("Main widgets").to_uppercase();
            style::label(ui, &title, Rect::new(x + 24.0, y, w - 24.0, 17.0), text(11.0, 700), p.ink3);
            y += 26.0;
            for (i, (id, name, sub, glyph, color, tint)) in cards.iter().enumerate() {
                let r =
                    Rect::new(x + (i % cols) as f32 * (cw + 8.0), y + (i / cols) as f32 * (card_h + 8.0), cw, card_h);
                let hit = style::hit(ui, id, r, tr(name), Msg::OpenWidget(id));
                ui.fill(r, 12.0, p.surface1);
                let tint = hex(*tint);
                style::gradient(ui, r, 12.0, tint, [0.15, 0.05, 0.0]);
                ui.stroke(r, 12.0, 1.0, tint.with_alpha(if hit.hovered { 0.6 } else { 0.3 }));
                let tile = Rect::new(r.x + 10.0, r.y + 10.0, 28.0, 28.0);
                ui.fill(tile, 8.0, p.tint(if hit.hovered { 0.1 } else { 0.05 }));
                style::glyph(ui, *glyph, tile.center(), 16.0, hex(*color));
                let inner = r.w - 20.0;
                style::label(ui, tr(name), Rect::new(r.x + 10.0, r.y + 43.0, inner, 18.0), text(12.0, 700), p.ink1);
                style::label(ui, tr(sub), Rect::new(r.x + 10.0, r.y + 62.0, inner, 15.0), text(10.0, 400), p.ink4);
                style::focus_ring(ui, &hit, 12.0);
            }
            y += grid_h + 12.0;
            ui.fill(Rect::new(x, y, w, 1.0), 0.0, p.tint(0.05));
            y += 11.0;
            let title = tr("Example assistant prompts").to_uppercase();
            style::label(ui, &title, Rect::new(x + 4.0, y, w * 0.6, 20.0), text(10.0, 600), p.ink5);
            let more = tr("More ideas");
            let mw = style::width_of(ui, more, text(10.0, 400)) + 24.0;
            let b = Rect::new(x + w - mw - 4.0, y, mw, 20.0);
            let r = style::hit(ui, "more-ideas", b, more, Msg::MoreIdeas);
            if r.hovered {
                ui.fill(b, 6.0, p.tint(0.05));
            }
            style::glyph(ui, '\u{E72C}', Point::new(b.x + 9.0, b.center().y), 10.0, p.ink4);
            style::label(ui, more, Rect::new(b.x + 18.0, b.y, mw - 18.0, b.h), text(10.0, 400), p.ink4);
            y += 28.0;
            let pw = (w - 6.0 * (prompt_cols as f32 - 1.0)) / prompt_cols as f32;
            for i in 0..4 {
                let item = EXAMPLE_PROMPTS[(self.ideas + i) % EXAMPLE_PROMPTS.len()];
                let r =
                    Rect::new(x + (i % prompt_cols) as f32 * (pw + 6.0), y + (i / prompt_cols) as f32 * 39.0, pw, 33.0);
                let hit = style::hit(ui, item.label_key, r, tr(item.label_key), Msg::Prompt(tr(item.prompt_key).to_owned()));
                ui.fill(r, 12.0, p.tint(if hit.hovered { 0.08 } else { 0.03 }));
                ui.stroke(r, 12.0, 1.0, p.tint(if hit.hovered { 0.15 } else { 0.05 }));
                style::glyph(ui, prompt_glyph(item.icon), Point::new(r.x + 15.0, r.center().y), 14.0, hex(item.color));
                style::label(ui, tr(item.label_key), Rect::new(r.x + 30.0, r.y, r.w - 38.0, r.h), text(11.0, 500), p.ink3);
                style::focus_ring(ui, &hit, 12.0);
            }
        });
    }
}

fn chip(ui: &mut Ui<'_, Msg>, name: &str, rect: Rect) {
    let p = Palette::of(ui.theme());
    ui.fill(rect, 8.0, p.over(0x27272a, 1.0));
    ui.stroke(rect, 8.0, 1.0, p.tint(0.1));
    style::glyph(ui, '\u{E723}', Point::new(rect.x + 14.0, rect.center().y), 12.0, hex(0x38bdf8));
    let inner = Rect::new(rect.x + 28.0, rect.y, rect.w - 34.0, rect.h);
    style::label(ui, name, inner, text(12.0, 500), p.ink2);
}

fn paint_user(ui: &mut Ui<'_, Msg>, m: &ChatMessage, item: &Item, area: Rect, time: &str) {
    let p = Palette::of(ui.theme());
    let right = area.right();
    let mut y = area.y;
    for file in &m.attachments {
        let w = (style::width_of(ui, &file.name, text(12.0, 500)) + 38.0).min(220.0);
        chip(ui, &file.name, Rect::new(right - w, y, w, CHIP_H));
        y += CHIP_H + 4.0;
    }
    let Body::Lines(lines, _) = &item.body else { return };
    let text_w = lines.iter().map(|l| style::width_of(ui, l, BUBBLE_STYLE)).fold(0.0, f32::max);
    let w = (text_w + 33.0).min(area.w * 0.85);
    let bubble = Rect::new(right - w, y, w, item.lines() as f32 * BUBBLE_LINE + 20.0);
    style::tailed(ui, bubble, p.over(0x2563eb, 0.35), p.over(0x3b82f6, 0.3), true);
    for (i, line) in lines.iter().enumerate() {
        let row = Rect::new(bubble.x + 16.0, bubble.y + 10.0 + i as f32 * BUBBLE_LINE, w - 28.0, BUBBLE_LINE);
        style::label(ui, line, row, BUBBLE_STYLE, p.ink1);
    }
    let y = bubble.bottom() + 4.0;
    if !time.is_empty() {
        style::right(ui, time, Rect::new(right - 160.0, y, 156.0, 15.0), text(10.0, 400), p.ink4);
    }
    if m.is_voice {
        let used = style::width_of(ui, time, text(10.0, 400)) + 8.0;
        style::right(ui, tr("Voice"), Rect::new(right - used - 90.0, y, 86.0, 15.0), text(10.0, 500), hex(0xfb7185));
    }
}

fn paint_answer(
    ui: &mut Ui<'_, Msg>,
    data: &ChatData<'_>,
    m: &ChatMessage,
    item: &Item,
    area: Rect,
    (live, resume): (bool, bool),
    (time, key, selection, news_states, feed_rect): (
        &str,
        &str,
        &mut Option<Selection>,
        &mut HashMap<String, super::news::NewsViewState>,
        Rect,
    ),
) -> bool {
    let mut again = false;
    let p = Palette::of(ui.theme());
    let card_w = super::view::card_width(area.w);
    let outer = Rect::new(area.x, area.y, card_w, area.h - GAP);
    style::tailed(ui, outer, p.surface1, p.tint(0.1), false);
    let (x, w) = (outer.x + 17.0, body_width(card_w));
    let head = outer.y + 17.0;
    let mark = Rect::new(x, head + 1.0, 20.0, 20.0);
    // Halfway along the old blue-to-indigo gradient.
    ui.fill(mark, 8.0, hex(0x4364ee));
    style::sparkles(ui, mark.center(), 12.0, hex(0xffffff));
    style::label(ui, tr("Echo"), Rect::new(x + 28.0, head, 120.0, 22.0), text(12.0, 600), p.ink2);
    let mut end = x + w;
    if !live && (!m.content.is_empty() || matches!(item.body, Body::Widget(_))) && m.kind != "error" {
        let copy = Rect::new(end - 22.0, head, 22.0, 22.0);
        let content = match &item.body {
            Body::Widget(saved) => {
                let widget = data.widgets.get(&m.id).unwrap_or(saved);
                let card = widget.card((data.now / 1_000_000) as i64);
                format!("{} {}", card.title, card.hero)
            }
            _ => m.content.clone(),
        };
        style::icon(ui, "copy", copy, '\u{E8C8}', 14.0, tr("Copy"), Msg::Copy(content));
        end = copy.x - 8.0;
    }
    if !time.is_empty() {
        style::right(ui, time, Rect::new(end - 100.0, head, 100.0, 22.0), text(10.0, 400), p.ink5);
    }
    ui.fill(Rect::new(x, head + 32.0, w, 1.0), 0.0, p.tint(0.05));
    let mut y = outer.y + CARD_TOP;
    for file in &m.attachments {
        chip(ui, &file.name, Rect::new(x, y, w.min(260.0), CHIP_H));
        y += CHIP_H + 4.0;
    }
    match &item.body {
        Body::Markdown(md) => {
            if m.content.is_empty() {
                let waiting = if !live {
                    ""
                } else if m.answered_by == "local" && provider::local_starting() {
                    tr("Starting the built-in model…")
                } else {
                    tr("Thinking…")
                };
                style::label(ui, waiting, Rect::new(x, y, w, LINE_H), text(13.0, 400), p.ink4);
            } else {
                select_drag(ui, md, key, Rect::new(x, y, w, item.body_h), selection);
                md.paint_in_ui(ui, Point::new(x, y), |hit| match hit {
                    MarkdownHit::Link { url, .. } => Some(Msg::OpenLink(url.clone())),
                    MarkdownHit::CopyCode { code, .. } => Some(Msg::Copy(code.clone())),
                    MarkdownHit::Image { .. } => None,
                });
                paint_selection(ui, md, key, Point::new(x, y), selection);
            }
        }
        Body::Widget(saved) => {
            let widget = data.widgets.get(&m.id).unwrap_or(saved);
            match widget {
                Widget::News { topic, state } => {
                    let view = news_states.entry(key.to_owned()).or_default();
                    let news_area = Rect::new(x, y, w, item.body_h);
                    again |= super::news::paint_widget(ui, &m.id, topic, state, view, news_area, feed_rect);
                }
                _ => {
                    let now = (data.now / 1_000_000) as i64;
                    card::paint(ui, widget, &widget.card(now), Rect::new(x, y, w, 0.0), |cmd| {
                        Msg::Widget(m.id.clone(), cmd)
                    });
                }
            }
        }
        Body::Lines(lines, _) => {
            let color = if m.kind == "error" { ui.theme().danger } else { p.ink2 };
            for (i, line) in lines.iter().enumerate() {
                let row = Rect::new(x, y + i as f32 * LINE_H, w, LINE_H);
                style::label(ui, line, row, text(14.0, 400), color);
            }
        }
    }
    y += item.body_h;
    if !matches!(item.body, Body::Widget(_)) {
        let mut who = provider::label(&m.answered_by).to_owned();
        if !m.fallback_notice.is_empty() {
            who = format!("{who} · {}", m.fallback_notice);
        }
        style::label(ui, &who, Rect::new(x, y + 8.0, w, 15.0), text(10.0, 400), p.ink5);
        y += CAPTION_H;
    }
    let mut x = x;
    if plan_limit(m) {
        let name = tr("Manage usage");
        let button = Rect::new(x, y + 8.0, style::width_of(ui, name, text(12.0, 500)) + 28.0, 28.0);
        let r = style::hit(ui, "manage-usage", button, name, Msg::OpenLink(USAGE_URL.into()));
        ui.fill(button, 8.0, hex(if r.hovered { 0x3b82f6 } else { 0x2563eb }));
        style::centered(ui, name, button, text(12.0, 500), hex(0xffffff));
        style::focus_ring(ui, &r, 8.0);
        x = button.right() + 8.0;
    }
    if resume {
        let button = Rect::new(x, y + 8.0, 140.0, 28.0);
        let r = style::hit(ui, "continue", button, tr("Continue"), Msg::Continue);
        ui.fill(button, 8.0, p.tint(if r.hovered { 0.1 } else { 0.05 }));
        ui.stroke(button, 8.0, 1.0, p.tint(0.1));
        style::centered(ui, tr("Continue"), button, text(12.0, 500), p.ink2);
        style::focus_ring(ui, &r, 8.0);
    }
    again
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::chat::view::{sample, HEIGHT, WIDTH};
    use echo_ui::{Button, Input, RecordingCanvas, Session, Theme};

    #[test]
    fn dragging_over_an_answer_selects_its_text_and_a_click_clears_it() {
        let mut message = sample::messages().into_iter().find(|m| m.role == "assistant").unwrap();
        message.content = "alpha beta gamma".into();
        message.kind = String::new();
        let widgets = Default::default();
        let data = ChatData {
            messages: vec![&message],
            headers: &[],
            current: "s0",
            revision: 1,
            streaming: false,
            can_continue: false,
            provider: "gemini",
            model: String::new(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &widgets,
        };
        let theme = Theme::dark();
        let mut view = ChatView::default();
        view.prepare(&data, (WIDTH, HEIGHT), &theme, &mut RecordingCanvas::new());
        let mut session = Session::<Msg>::new();
        let mut frame = |view: &mut ChatView, input: Input| {
            let events = session.step(&input);
            let mut canvas = RecordingCanvas::new();
            let bounds = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
            session.paint(&mut canvas, &theme, 1.0, &input, &events, bounds, |ui| {
                view.view(ui, &data);
            });
            session.frame().hits.iter().find(|h| h.cursor == Cursor::IBeam && h.draggable).map(|h| h.rect)
        };
        frame(&mut view, Input::default());
        let body = frame(&mut view, Input::default()).expect("the answer can be selected");
        let from = Point::new(body.x, body.y + 4.0);
        let to = Point::new(body.right() - 1.0, body.y + 4.0);
        frame(&mut view, Input::at(from));
        frame(&mut view, Input::at(from).press(Button::Left));
        frame(&mut view, Input::at(to));
        frame(&mut view, Input::at(to).release(Button::Left));
        assert_eq!(view.selection.as_ref().map(|s| s.text.as_str()), Some("alpha beta gamma"));
        frame(&mut view, Input::at(from).press(Button::Left));
        frame(&mut view, Input::at(from).release(Button::Left));
        assert!(view.selection.is_none());
    }
}
