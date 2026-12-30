//! The "Screen" tab of the side panel, laid out as in the old Echo: capture buttons, the picture
//! with zoom, the six requests, the question field and the answer.

use super::capture::Source;
use super::drawer::Outcome;
use super::style::{self, hex, mono, text, Palette};
use super::tabs::{chip, heading, PanelMsg};
use super::view::{ChatData, ChatView, Msg};
use echo_core::{
    chat::{
        feed::wrap_plain,
        screen_tab::{self as logic, Action, ACTIONS},
        window::MAX_ATTACHMENT_BYTES,
    },
    i18n::tr,
    textbox::TextBox,
};
use echo_platform::screen::CapturedImage;
use echo_ui::{Event, ImageId, Point, Rect, Role, Spec, Ui};
use std::{path::PathBuf, time::Instant};

/// The preview keeps no more pixels than it can show at the closest zoom.
const PREVIEW_SIDE: u32 = 1600;
const CYAN: u32 = 0x22d3ee;

/// Where a picture for the tab comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Screen,
    Window,
    Clipboard,
    File,
}

impl Origin {
    fn label(self) -> &'static str {
        match self {
            Origin::Screen => tr("Full screen"),
            Origin::Window => tr("Window"),
            Origin::Clipboard => tr("Clipboard"),
            Origin::File => tr("File"),
        }
    }
}

/// A picture as the tab keeps it: the PNG to read and send, and a small copy to show.
pub struct Shot {
    pub origin: Origin,
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
    pub preview: (u32, u32, Vec<u8>),
}

impl Shot {
    pub fn new(origin: Origin, image: &CapturedImage) -> Result<Shot, String> {
        Ok(Shot {
            origin,
            width: image.width,
            height: image.height,
            png: image.encode_png().map_err(|e| e.to_string())?,
            preview: logic::downscale(&image.bgra, image.width, image.height, PREVIEW_SIDE),
        })
    }
}

/// Takes the picture `origin` names; `file` is the chosen one for `Origin::File`.
pub fn grab(source: &dyn Source, origin: Origin, file: Option<PathBuf>) -> Result<Shot, String> {
    let image = match origin {
        Origin::Screen => source.desktop().map_err(|e| format!("{} {e}", tr("Screen capture failed:")))?,
        Origin::Window => source.window().map_err(|e| format!("{} {e}", tr("Window capture failed:")))?,
        Origin::Clipboard => source.clipboard().ok_or_else(|| tr("No image in the clipboard.").to_owned())?,
        Origin::File => decode_file(&file.ok_or_else(|| tr("No file was chosen.").to_owned())?)?,
    };
    Shot::new(origin, &image)
}

fn decode_file(path: &std::path::Path) -> Result<CapturedImage, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let size = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?.len();
    if size > MAX_ATTACHMENT_BYTES {
        return Err(format!("{name}: {}", tr("The file is too large.")));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    decode(&bytes).map_err(|_| format!("{name}: {}", tr("This is not a picture.")))
}

fn decode(bytes: &[u8]) -> Result<CapturedImage, String> {
    let image = echo_gfx::Image::decode(bytes, None).map_err(|e| e.to_string())?;
    let (w, h) = image.size();
    CapturedImage::new(w, h, image.pbgra().to_vec(), "file").map_err(|e| e.to_string())
}

/// The text on the tab's picture, read by Windows on this computer.
pub fn read(source: &dyn Source, png: &[u8]) -> Result<String, String> {
    let text = source.read_text(&decode(png)?)?;
    if text.trim().is_empty() {
        return Err(tr("No text was recognized.").into());
    }
    Ok(text)
}

/// What the tab keeps between frames. A capture or recognition in flight is the window's.
#[derive(Default)]
pub struct State {
    pub shot: Option<Shot>,
    /// The preview's registered picture.
    pub image: Option<ImageId>,
    pub prompt: TextBox,
    pub active: Option<Action>,
    /// The chat message that answers the last request.
    pub answer: Option<String>,
    pub result: String,
    /// The answer arrived in part: why it stopped, or which provider stood in.
    pub note: String,
    pub error: String,
    pub busy: bool,
    pub has_clipboard: bool,
    /// The copy button says "Copied" until then.
    pub copied_until: Option<Instant>,
    zoom: f32,
    pan: (f32, f32),
    pan_start: (f32, f32),
}

impl State {
    pub fn zoom(&self) -> f32 {
        if self.zoom == 0.0 {
            1.0
        } else {
            self.zoom
        }
    }

    /// `None` puts the picture back to its first size.
    pub fn zoom_by(&mut self, closer: Option<bool>) {
        self.zoom = closer.map_or(1.0, |c| logic::zoom_step(self.zoom(), c));
        if closer.is_none() {
            self.pan = (0.0, 0.0);
        }
    }

    pub fn show(&mut self, shot: Shot) {
        self.shot = Some(shot);
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
    }

    pub fn clear(&mut self) {
        *self = State { has_clipboard: self.has_clipboard, ..State::default() };
    }

    /// Before a new request: the last answer goes away.
    pub fn begin(&mut self, action: Action) {
        self.active = Some(action);
        self.answer = None;
        self.result.clear();
        self.note.clear();
        self.error.clear();
        self.copied_until = None;
    }

    /// Follows the chat message that answers; true while it is still being written.
    fn follow(&mut self, data: &ChatData<'_>) -> bool {
        let Some(id) = &self.answer else { return false };
        let Some(message) = data.messages.iter().find(|m| &m.id == id) else { return false };
        match message.kind.as_str() {
            "error" => self.error.clone_from(&message.content),
            "widget" => self.result = tr("Done").into(),
            _ => self.result.clone_from(&message.content),
        }
        self.note.clone_from(&message.fallback_notice);
        data.streaming && data.messages.last().is_some_and(|m| &m.id == id)
    }
}

fn send(msg: ScreenMsg) -> PanelMsg {
    PanelMsg::Screen(msg)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenMsg {
    Grab(Origin),
    Clear,
    Dismiss,
    Zoom(Option<bool>),
    Run(Action),
    Copy,
}

/// A button with an icon and a label, tinted with `color` when it has one.
fn button(ui: &mut Ui<'_, Msg>, rect: Rect, glyph: char, label: &str, color: Option<u32>, msg: ScreenMsg) {
    let p = Palette::of(ui.theme());
    let r = chip(ui, label, rect, label, send(msg));
    let (fill, border) =
        color.map_or((p.tint(0.05), p.tint(0.12)), |c| (hex(c).with_alpha(0.2), hex(c).with_alpha(0.45)));
    ui.fill(rect, 10.0, fill);
    if r.hovered {
        ui.fill(rect, 10.0, p.tint(0.07));
    }
    ui.stroke(rect, 10.0, 1.0, border);
    let style = text(12.0, 600);
    let w = style::width_of(ui, label, style).min(rect.w - 26.0);
    let x = rect.center().x - (w + 20.0) / 2.0;
    style::glyph(ui, glyph, Point::new(x + 7.0, rect.center().y), 13.0, color.map_or(p.ink4, hex));
    style::label(ui, label, Rect::new(x + 20.0, rect.y, w, rect.h), style, p.ink2);
}

impl ChatView {
    pub(super) fn screen_body(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>, body: Rect, out: &mut Outcome) {
        let streaming = self.panel.screen.follow(data);
        let content_h = self.panel.content_h.max(body.h);
        let mut scroll = self.panel.scroll;
        let mut used = 0.0;
        ui.scroll_view("panel-scroll", body, &mut scroll, content_h, |ui| {
            let top = ui.remaining().y;
            let area = Rect::new(body.x + 16.0, top + 16.0, body.w - 32.0, body.h);
            used = self.screen_content(ui, area, streaming, out) - top + 16.0;
        });
        self.panel.scroll = scroll;
        if (used - self.panel.content_h).abs() > 0.5 {
            self.panel.content_h = used;
            out.again = true;
        }
    }

    /// Paints from `area`'s top; the bottom of what was painted.
    fn screen_content(&mut self, ui: &mut Ui<'_, Msg>, area: Rect, streaming: bool, out: &mut Outcome) -> f32 {
        let p = Palette::of(ui.theme());
        heading(ui, area, ('\u{E722}', CYAN), tr("Screen"), tr("Screenshot, picture or text from it"));
        let mut y = area.y + 51.0;
        let state = &self.panel.screen;
        let has = state.shot.is_some();

        // Capture buttons, two rows when the panel is narrow.
        let columns = if area.w >= 520.0 { 4 } else { 2 };
        let gap = 6.0;
        let room = area.w - if has { 36.0 } else { 0.0 };
        let w = (room - gap * (columns - 1) as f32) / columns as f32;
        let buttons = [
            (Origin::Screen, '\u{E722}', Some(0x0891b2)),
            (Origin::Window, '\u{E737}', Some(0x6366f1)),
            (Origin::Clipboard, '\u{E77F}', state.has_clipboard.then_some(0xd97706)),
            (Origin::File, '\u{E898}', None),
        ];
        for (i, (origin, glyph, color)) in buttons.into_iter().enumerate() {
            let at = Rect::new(area.x + (i % columns) as f32 * (w + gap), y + (i / columns) as f32 * 40.0, w, 34.0);
            button(ui, at, glyph, origin.label(), color, ScreenMsg::Grab(origin));
        }
        if has {
            let at = Rect::new(area.right() - 28.0, y + 3.0, 28.0, 28.0);
            let msg = Msg::Panel(send(ScreenMsg::Clear));
            style::icon(ui, "screen-clear", at, '\u{E72C}', 14.0, tr("Clear capture"), msg);
        }
        y += (4 / columns) as f32 * 40.0 + 6.0;

        if !self.panel.screen.error.is_empty() {
            let lines = wrapped(ui, &self.panel.screen.error, area.w - 56.0);
            let card = Rect::new(area.x, y, area.w, lines.len() as f32 * 18.0 + 16.0);
            let danger = ui.theme().danger;
            ui.fill(card, 12.0, danger.with_alpha(0.12));
            ui.stroke(card, 12.0, 1.0, danger.with_alpha(0.35));
            paint_lines(ui, &lines, Rect::new(card.x + 12.0, card.y + 8.0, card.w - 56.0, 18.0), danger);
            let close = Rect::new(card.right() - 32.0, card.y + 4.0, 24.0, 24.0);
            let msg = Msg::Panel(send(ScreenMsg::Dismiss));
            style::icon(ui, "screen-dismiss", close, '\u{E8BB}', 11.0, tr("Close"), msg);
            y = card.bottom() + 10.0;
        }

        y = if has { self.screen_picture(ui, area, y, out) } else { self.screen_empty(ui, area, y) };

        if self.panel.screen.busy || streaming {
            let card = Rect::new(area.x, y, area.w, 40.0);
            ui.fill(card, 12.0, p.tint(0.04));
            ui.stroke(card, 12.0, 1.0, p.tint(0.1));
            let label = if self.panel.screen.busy { tr("Working…") } else { tr("Analyzing the image with AI…") };
            style::centered(ui, label, card, text(12.0, 400), p.ink3);
            y = card.bottom() + 10.0;
        }
        if !self.panel.screen.result.is_empty() {
            y = self.screen_result(ui, area, y);
        }
        y
    }

    fn screen_empty(&mut self, ui: &mut Ui<'_, Msg>, area: Rect, y: f32) -> f32 {
        let p = Palette::of(ui.theme());
        let inner = area.w - 48.0;
        let hint = tr("Capture a window or the screen, or press Win+Shift+S and paste it here");
        let lines = wrapped(ui, hint, inner.min(340.0));
        let card = Rect::new(area.x, y, area.w, 162.0 + lines.len() as f32 * 18.0);
        ui.fill(card, 16.0, p.tint(0.03));
        ui.stroke(card, 16.0, 1.0, p.tint(0.12));
        let icon = Rect::new(card.center().x - 26.0, card.y + 20.0, 52.0, 52.0);
        ui.fill(icon, 14.0, hex(CYAN).with_alpha(0.12));
        style::glyph(ui, '\u{E722}', icon.center(), 26.0, hex(CYAN));
        let mut at = card.y + 82.0;
        let title = Rect::new(card.x + 24.0, at, inner, 18.0);
        style::centered(ui, tr("Screenshot or picture"), title, text(13.0, 600), p.ink2);
        at += 22.0;
        for line in &lines {
            style::centered(ui, line, Rect::new(card.x + 24.0, at, inner, 18.0), text(11.5, 400), p.ink4);
            at += 18.0;
        }
        at += 10.0;
        let paste = self.panel.screen.has_clipboard;
        let take = tr("Take screenshot");
        let take_w = style::width_of(ui, take, text(12.0, 600)) + 44.0;
        let paste_label = tr("Paste from clipboard");
        let paste_w = style::width_of(ui, paste_label, text(12.0, 600)) + 44.0;
        let total = take_w + if paste { paste_w + 8.0 } else { 0.0 };
        let x = card.center().x - total / 2.0;
        button(ui, Rect::new(x, at, take_w, 32.0), '\u{E722}', take, Some(0x0891b2), ScreenMsg::Grab(Origin::Screen));
        if paste {
            let rect = Rect::new(x + take_w + 8.0, at, paste_w, 32.0);
            let msg = ScreenMsg::Grab(Origin::Clipboard);
            button(ui, rect, '\u{E77F}', paste_label, Some(0xd97706), msg);
        }
        card.bottom() + 10.0
    }

    fn screen_picture(&mut self, ui: &mut Ui<'_, Msg>, area: Rect, y: f32, out: &mut Outcome) -> f32 {
        let p = Palette::of(ui.theme());
        let state = &mut self.panel.screen;
        let Some(shot) = &state.shot else { return y };
        let (size, origin) = ((shot.width, shot.height), shot.origin);
        let view = logic::preview(size, area.w - 16.0, state.zoom(), state.pan);
        state.pan = view.pan;
        let card = Rect::new(area.x, y, area.w, view.box_h + 46.0);
        ui.fill(card, 12.0, p.surface0.with_alpha(0.6));
        ui.stroke(card, 12.0, 1.0, p.tint(0.12));

        let head = Rect::new(card.x + 12.0, card.y + 2.0, card.w - 140.0, 26.0);
        let ok = ui.theme().ok;
        ui.fill(Rect::new(head.x, head.center().y - 4.0, 8.0, 8.0), 4.0, ok);
        let info = format!("{} × {} px ({})", size.0, size.1, origin.label());
        style::label(ui, &info, Rect::new(head.x + 14.0, head.y, head.w - 14.0, head.h), text(11.0, 400), p.ink4);
        let percent = format!("{}%", (state.zoom() * 100.0).round() as i32);
        let zoom = |v| Msg::Panel(send(ScreenMsg::Zoom(v)));
        let button_at = |x: f32| Rect::new(card.right() - x, card.y + 3.0, 24.0, 24.0);
        style::icon(ui, "zoom-out", button_at(118.0), '\u{E71F}', 12.0, tr("Zoom out"), zoom(Some(false)));
        style::centered(
            ui,
            &percent,
            Rect::new(card.right() - 94.0, card.y + 3.0, 40.0, 24.0),
            mono(10.0, 400),
            p.ink3,
        );
        style::icon(ui, "zoom-in", button_at(54.0), '\u{E8A3}', 12.0, tr("Zoom in"), zoom(Some(true)));
        style::icon(ui, "zoom-reset", button_at(28.0), '\u{E740}', 12.0, tr("Reset zoom"), zoom(None));

        let frame = Rect::new(card.x + 8.0, card.y + 30.0, card.w - 16.0, view.box_h);
        // A zoomed picture is moved by dragging it.
        let id = ui.make_id("screen-preview");
        for e in ui.events() {
            match e {
                Event::DragStart { id: d, .. } if *d == id => state.pan_start = state.pan,
                Event::DragMove { id: d, delta, .. } if *d == id => {
                    state.pan = (state.pan_start.0 + delta.x, state.pan_start.1 - delta.y);
                }
                _ => {}
            }
        }
        let mut spec: Spec<Msg> = Spec::new(Role::Pane, tr("Captured picture"));
        spec.draggable = view.w > frame.w || view.h > frame.h;
        ui.widget(id, frame, spec);
        if let Some(image) = state.image {
            let at = Rect::new(frame.x + view.x, frame.y + view.y, view.w, view.h);
            ui.clip(frame, 6.0, |ui| ui.image(image, at));
        }
        let mut y = card.bottom() + 10.0;

        let columns = if area.w >= 560.0 { 3 } else { 2 };
        let w = (area.w - 8.0 * (columns - 1) as f32) / columns as f32;
        for (i, action) in ACTIONS.into_iter().enumerate() {
            let at = Rect::new(area.x + (i % columns) as f32 * (w + 8.0), y + (i / columns) as f32 * 54.0, w, 46.0);
            let (glyph, color) = match action {
                Action::Ocr => ('\u{E8D2}', 0x22d3ee),
                Action::Explain => ('\u{E945}', 0xc084fc),
                Action::Translate => ('\u{E8C1}', 0x60a5fa),
                Action::Table => ('\u{E80A}', 0x34d399),
                Action::CodeFix => ('\u{EBE8}', 0xfb7185),
                Action::Custom => ('\u{E7A8}', 0xfbbf24),
            };
            let r = chip(ui, action.label(), at, action.label(), send(ScreenMsg::Run(action)));
            let active = self.panel.screen.active == Some(action);
            let fill = if active { hex(color).with_alpha(0.2) } else { p.tint(if r.hovered { 0.09 } else { 0.04 }) };
            ui.fill(at, 12.0, fill);
            ui.stroke(at, 12.0, 1.0, if active { hex(color).with_alpha(0.6) } else { p.tint(0.1) });
            style::glyph(ui, glyph, Point::new(at.x + 20.0, at.center().y), 15.0, hex(color));
            let label = Rect::new(at.x + 38.0, at.y + 7.0, at.w - 44.0, 17.0);
            ui.clip(at, 12.0, |ui| {
                style::label(ui, action.label(), label, text(12.0, 600), p.ink2);
                let hint = Rect::new(label.x, label.bottom(), label.w, 15.0);
                style::label(ui, action.hint(), hint, text(10.0, 400), p.ink4);
            });
        }
        y += 6usize.div_ceil(columns) as f32 * 54.0 + 2.0;

        let analyze = tr("Analyze");
        let bw = style::width_of(ui, analyze, text(12.0, 600)) + 44.0;
        let field = Rect::new(area.x, y, area.w - bw - 8.0, 36.0);
        ui.fill(field, 12.0, p.tint(0.04));
        ui.stroke(field, 12.0, 1.0, p.tint(0.12));
        let name = tr("Question about the picture");
        let r = ui.text_field_at(field, name, &mut self.panel.screen.prompt, "");
        if self.panel.screen.prompt.text().is_empty() {
            let at = Rect::new(field.x + 10.0, field.y, field.w - 20.0, field.h);
            let hint = tr("A question or instruction about the picture…");
            ui.clip(at, 0.0, |ui| style::label(ui, hint, at, text(11.5, 400), p.ink5));
        }
        let run = ScreenMsg::Run(Action::Custom);
        if r.submitted {
            out.todo.push(send(run));
        }
        button(ui, Rect::new(field.right() + 8.0, y, bw, 36.0), '\u{E724}', analyze, Some(0x0891b2), run);
        y + 46.0
    }

    fn screen_result(&mut self, ui: &mut Ui<'_, Msg>, area: Rect, y: f32) -> f32 {
        let p = Palette::of(ui.theme());
        let state = &self.panel.screen;
        let inner = area.w - 28.0;
        let lines = wrapped(ui, &state.result, inner);
        let note = if state.note.is_empty() { Vec::new() } else { wrapped(ui, &state.note, inner) };
        let card = Rect::new(area.x, y, area.w, 52.0 + (lines.len() + note.len()) as f32 * 18.0);
        ui.fill(card, 12.0, p.tint(0.04));
        ui.stroke(card, 12.0, 1.0, p.tint(0.12));
        let title = Rect::new(card.x + 14.0, card.y + 8.0, inner - 110.0, 22.0);
        style::label(ui, tr("Analysis result"), title, text(12.0, 600), hex(CYAN));
        let copied = state.copied_until.is_some();
        let label = if copied { tr("Copied!") } else { tr("Copy") };
        let w = style::width_of(ui, label, text(12.0, 600)) + 40.0;
        let at = Rect::new(card.right() - w - 10.0, card.y + 6.0, w, 26.0);
        button(ui, at, if copied { '\u{E73E}' } else { '\u{E8C8}' }, label, None, ScreenMsg::Copy);
        ui.fill(Rect::new(card.x + 14.0, card.y + 38.0, inner, 1.0), 0.0, p.tint(0.08));
        let first = Rect::new(card.x + 14.0, card.y + 45.0, inner, 18.0);
        paint_lines(ui, &lines, first, p.ink2);
        let after = Rect::new(first.x, first.y + lines.len() as f32 * 18.0, first.w, first.h);
        paint_lines(ui, &note, after, p.ink4);
        card.bottom() + 10.0
    }
}

fn wrapped(ui: &mut Ui<'_, Msg>, s: &str, width: f32) -> Vec<String> {
    wrap_plain(s, width.max(40.0), |part| style::width_of(ui, part, text(12.0, 400)))
}

fn paint_lines(ui: &mut Ui<'_, Msg>, lines: &[String], first: Rect, color: echo_ui::Color) {
    for (i, line) in lines.iter().enumerate() {
        let at = Rect::new(first.x, first.y + i as f32 * 18.0, first.w, first.h);
        style::label(ui, line, at, text(12.0, 400), color);
    }
}

/// The request as the chat keeps it and as the model gets it.
pub fn request(action: Action, custom: &str) -> (String, String) {
    use echo_core::i18n::{language, Language};
    use echo_platform::screen::{build_screen_prompt, ActionPreset};
    let preset = match action {
        Action::Ocr => ActionPreset::Ocr,
        Action::Explain => ActionPreset::Explain,
        Action::Translate => ActionPreset::Translate,
        Action::Table => ActionPreset::Table,
        Action::CodeFix => ActionPreset::CodeFix,
        Action::Custom => ActionPreset::Custom,
    };
    let prompt = match language() {
        Language::Uk => build_screen_prompt(preset, custom),
        Language::En => logic::english_prompt(action, custom),
    };
    (action.title(custom), prompt)
}

/// A drawn picture of a window, for renders and tests: never the real screen.
pub fn sample_image() -> CapturedImage {
    let (w, h) = (640u32, 360u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for (i, px) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        let line = (60..300).contains(&y) && y % 28 < 9 && x > 40 && x < 200 + (y * 7) % 380;
        let color = if y < 34 {
            [66, 46, 36]
        } else if line {
            [190, 180, 160]
        } else {
            [38, 28, 22]
        };
        px.copy_from_slice(&[color[0], color[1], color[2], 255]);
    }
    CapturedImage::new(w, h, bgra, "sample").expect("sizes match")
}

/// The tab as after a capture and an answer.
pub fn sample_state(image: ImageId) -> State {
    let mut state = State { image: Some(image), has_clipboard: true, ..State::default() };
    state.show(Shot::new(Origin::Screen, &sample_image()).expect("a sample picture"));
    state.active = Some(Action::Explain);
    state.result = tr("A code editor is open. The build output reports one error in the last file.").into();
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::chat::drawer::PanelTab;
    use echo_core::chat::ChatMessage;
    use echo_ui::{Input, RecordingCanvas, Session, Theme};

    /// Generated pictures only: the real screen and clipboard are never read.
    struct Fake {
        text: &'static str,
    }

    impl Source for Fake {
        fn screen(&self) -> Result<CapturedImage, String> {
            Ok(sample_image())
        }
        fn desktop(&self) -> Result<CapturedImage, String> {
            Ok(sample_image())
        }
        fn window(&self) -> Result<CapturedImage, String> {
            Err("no window".into())
        }
        fn clipboard(&self) -> Option<CapturedImage> {
            None
        }
        fn read_text(&self, image: &CapturedImage) -> Result<String, String> {
            Ok(format!("{}{}", self.text, if self.text.is_empty() { String::new() } else { image.width.to_string() }))
        }
    }

    #[test]
    fn pictures_come_from_the_source_and_text_from_the_picture() {
        let source = Fake { text: "w" };
        let shot = grab(&source, Origin::Screen, None).unwrap();
        assert_eq!((shot.width, shot.height, shot.preview.0), (640, 360, 640));
        assert!(shot.png.starts_with(b"\x89PNG"));
        assert!(grab(&source, Origin::Window, None).is_err());
        assert!(grab(&source, Origin::Clipboard, None).is_err());
        assert_eq!(read(&source, &shot.png).unwrap(), "w640");
        assert!(read(&Fake { text: "" }, &shot.png).is_err());

        let path = std::env::temp_dir().join(format!("echo-screen-tab-{}.png", std::process::id()));
        std::fs::write(&path, &shot.png).unwrap();
        let loaded = grab(&source, Origin::File, Some(path.clone())).unwrap();
        assert_eq!((loaded.width, loaded.height), (640, 360));
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(grab(&source, Origin::File, Some(path.clone())).is_err());
        let _ = std::fs::remove_file(path);
    }

    fn data<'a>(messages: &'a [ChatMessage], streaming: bool) -> ChatData<'a> {
        ChatData {
            messages: messages.iter().collect(),
            headers: &[],
            current: "s",
            revision: 1,
            streaming,
            can_continue: false,
            provider: "gemini",
            model: "m".into(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: Box::leak(Box::default()),
        }
    }

    fn view() -> ChatView {
        let mut view = ChatView::default();
        view.panel.configure(&echo_core::settings::Settings::default());
        view.side = PanelTab::from_id("screen");
        view
    }

    fn actions(view: &mut ChatView, data: &ChatData<'_>) -> Vec<Msg> {
        let mut session = Session::<Msg>::new();
        let mut canvas = RecordingCanvas::new();
        let theme = Theme::dark();
        let bounds = Rect::new(0.0, 0.0, 976.0, 1400.0);
        view.prepare(data, (bounds.w, bounds.h), &theme, &mut canvas);
        session.run(&mut canvas, &theme, 1.0, &Input::default(), bounds, |ui| {
            view.view(ui, data);
        });
        session.frame().hits.iter().filter_map(|h| h.action.clone()).collect()
    }

    fn on_tab(msg: ScreenMsg) -> Msg {
        Msg::Panel(PanelMsg::Screen(msg))
    }

    #[test]
    fn the_tab_offers_capture_first_and_the_requests_after() {
        let mut view = view();
        assert!(view.panel.tabs(false).contains(&PanelTab::Screen));
        let empty = actions(&mut view, &data(&[], false));
        for origin in [Origin::Screen, Origin::Window, Origin::Clipboard, Origin::File] {
            assert!(empty.contains(&on_tab(ScreenMsg::Grab(origin))), "{origin:?}");
        }
        assert!(!empty.contains(&on_tab(ScreenMsg::Run(Action::Ocr))));
        view.panel.screen = sample_state(ImageId(7));
        let shown = actions(&mut view, &data(&[], false));
        for action in ACTIONS {
            assert!(shown.contains(&on_tab(ScreenMsg::Run(action))), "{action:?}");
        }
        for msg in [ScreenMsg::Clear, ScreenMsg::Copy, ScreenMsg::Zoom(Some(true)), ScreenMsg::Zoom(None)] {
            assert!(shown.contains(&on_tab(msg)), "{msg:?}");
        }
    }

    #[test]
    fn the_answer_follows_its_chat_message() {
        let mut view = view();
        view.panel.screen.begin(Action::Explain);
        view.panel.screen.answer = Some("u1-a".into());
        let message = |kind: &str, content: &str| ChatMessage {
            id: "u1-a".into(),
            role: "assistant".into(),
            kind: kind.into(),
            content: content.into(),
            ..Default::default()
        };
        let part = [message("text", "Half")];
        assert!(view.panel.screen.follow(&data(&part, true)));
        assert_eq!(view.panel.screen.result, "Half");
        let done = [message("text", "Whole")];
        assert!(!view.panel.screen.follow(&data(&done, false)));
        // Another chat is opened: the answer stays on the tab.
        assert!(!view.panel.screen.follow(&data(&[], false)));
        assert_eq!(view.panel.screen.result, "Whole");
        let failed = [message("error", "No provider")];
        view.panel.screen.follow(&data(&failed, false));
        assert_eq!(view.panel.screen.error, "No provider");
    }

    #[test]
    fn the_screen_tab_follows_the_old_bottom_drawer_setting() {
        let settings =
            echo_core::settings::Settings { widgets_bottom: vec!["timer".into()], ..Default::default() };
        let mut view = ChatView::default();
        view.panel.configure(&settings);
        assert!(!view.panel.tabs(false).contains(&PanelTab::Screen));
    }
}
