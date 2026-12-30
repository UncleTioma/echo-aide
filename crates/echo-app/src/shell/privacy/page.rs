//! The "Redaction preview" window: the text as it will leave, one more word to hide, send or not.

use std::{path::Path, sync::Arc};

use echo_core::{
    i18n::{set_language, tr, Language},
    settings::Settings,
    textbox::TextBox,
};
use echo_ui::{ButtonKind, Input, Rect, ScrollModel, Session, TextOpts, Theme, Ui};

use super::review::{Answer, Desk, View};
use crate::shell::{canvas::PainterCanvas, host::Page, services};

const WIDTH: f32 = 760.0;
const HEIGHT: f32 = 600.0;
const PAD: f32 = 16.0;

pub struct PreviewPage {
    desk: Arc<Desk>,
    settings: Settings,
    shown: View,
    /// Wrapped text and warning; made on the first frame after they change.
    body: Option<Vec<Vec<Run>>>,
    note: Vec<Vec<Run>>,
    scroll: ScrollModel,
    word: TextBox,
    /// A word is being redacted.
    busy: bool,
    focused: bool,
    done: bool,
}

const LINE: f32 = 18.0;

/// A run of one visual line: offset, text, whether it is a placeholder.
pub(super) type Run = (f32, String, bool);

/// The text is shown literally (brackets and stars are data), wrapped to `width`, with the
/// placeholders marked.
pub(super) fn wrap(text: &str, width: f32, measure: &mut dyn FnMut(&str) -> f32) -> Vec<Vec<Run>> {
    // A trailing space is not measured on its own.
    let space = measure("a a") - measure("aa");
    let marked = |word: &str| {
        word.split('[').skip(1).any(|part| {
            let Some((name, _)) = part.split_once(']') else { return false };
            name.rsplit_once('_').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
    };
    let mut lines = Vec::new();
    for source in text.lines() {
        let (mut line, mut x) = (Vec::new(), 0.0);
        for word in source.split(' ') {
            let mut rest = word;
            loop {
                let mut part = rest;
                let mut w = measure(part);
                if x > 0.0 && x + w > width {
                    lines.push(std::mem::take(&mut line));
                    x = 0.0;
                }
                // A word longer than the whole line is cut.
                while w > width && part.chars().count() > 1 {
                    let half = part.chars().count() / 2;
                    part = &part[..part.char_indices().nth(half).map_or(part.len(), |(i, _)| i)];
                    w = measure(part);
                }
                if !part.is_empty() {
                    line.push((x, part.to_string(), marked(part)));
                }
                x += w;
                rest = &rest[part.len()..];
                if rest.is_empty() {
                    break;
                }
            }
            x += space;
        }
        lines.push(line);
    }
    lines
}

impl PreviewPage {
    pub fn new(desk: Arc<Desk>, view: View, settings: Settings) -> Self {
        let mut page = Self {
            desk,
            settings,
            shown: View::default(),
            body: None,
            note: Vec::new(),
            scroll: ScrollModel::default(),
            word: TextBox::from_text(""),
            busy: false,
            focused: false,
            done: false,
        };
        page.show(view);
        page
    }

    fn show(&mut self, view: View) {
        self.body = None;
        self.busy = false;
        self.shown = view;
    }

    fn decide(&mut self, send: bool) {
        self.done = true;
        self.desk.answer(self.shown.id, if send { Answer::Send } else { Answer::Cancel });
    }

    fn add(&mut self) {
        let word = self.word.text().trim().to_string();
        if word.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        self.word = TextBox::from_text("");
        self.desk.answer(self.shown.id, Answer::AddWord(word));
    }
}

impl Page for PreviewPage {
    fn title(&self) -> String {
        tr("Redaction preview").into()
    }

    fn size(&self) -> (f32, f32) {
        (WIDTH, HEIGHT)
    }

    fn theme(&self) -> Theme {
        services::theme_of(&self.settings)
    }

    fn view(&mut self, ui: &mut Ui<'_, ()>) {
        ui.set_static_carets(true);
        let t = ui.theme().clone();
        let w = WIDTH - 2.0 * PAD;
        let dim = ui.tint(t.text_dim);
        let hint = tr("Review transcript, question, and history before sending to cloud.");
        ui.draw_text(hint, Rect::new(PAD, PAD, w, 20.0), &t.font_body, dim, TextOpts::default());
        let mut y = PAD + 28.0;
        let style = t.font_body;
        let inner_w = w - 28.0;
        if self.body.is_none() {
            self.note = wrap(&self.shown.warning, w, &mut |s| ui.measure(s, &style).x);
            self.body = Some(wrap(&self.shown.text, inner_w, &mut |s| ui.measure(s, &style).x));
        }
        let warn = ui.tint(t.accent);
        for line in self.note.iter().take(4) {
            for (x, run, _) in line {
                ui.draw_text(run, Rect::new(PAD + x, y, w - x, LINE), &style, warn, TextOpts::default());
            }
            y += LINE;
        }
        if !self.note.is_empty() {
            y += 8.0;
        }

        let bottom = HEIGHT - PAD - 32.0;
        let field_y = bottom - 44.0;
        let view = Rect::new(PAD, y, w, field_y - 28.0 - y);
        ui.fill(view, t.radius_sm, t.hover);
        let inner = Rect::new(view.x + 10.0, view.y + 8.0, view.w - 20.0, view.h - 16.0);
        let lines = self.body.as_deref().unwrap_or_default();
        let height = lines.len() as f32 * LINE;
        let (plain, mark) = (ui.tint(t.text), ui.tint(t.accent));
        ui.scroll_view(tr("Redaction preview"), inner, &mut self.scroll, height, |ui| {
            let r = ui.alloc(echo_ui::Size::FILL, echo_ui::Size::Fixed(height));
            // A long transcript draws only what is in sight.
            let first = ((inner.y - r.y) / LINE).max(0.0) as usize;
            let count = (inner.h / LINE) as usize + 2;
            for (i, line) in lines.iter().enumerate().skip(first).take(count) {
                for (x, run, marked) in line {
                    let at = Rect::new(r.x + x, r.y + i as f32 * LINE, inner_w - x + 4.0, LINE);
                    ui.draw_text(run, at, &style, if *marked { mark } else { plain }, TextOpts::default());
                }
            }
        });
        if !self.shown.error.is_empty() {
            let r = Rect::new(PAD, field_y - 24.0, w, 18.0);
            ui.draw_text(&self.shown.error, r, &t.font_tiny, dim, TextOpts::default());
        }

        let field = Rect::new(PAD, field_y, w - 180.0, 32.0);
        let typed = ui.text_field_at(field, tr("Word to redact"), &mut self.word, tr("Word to redact"));
        let can_add = !self.busy && !self.word.text().trim().is_empty();
        let mut add = typed.submitted;
        ui.disabled(!can_add, |ui| {
            let r = Rect::new(PAD + w - 172.0, field_y, 172.0, 32.0);
            add |= ui.button_kind_at(r, tr("Add redaction"), ButtonKind::Secondary, ()).clicked;
        });
        let cancel = Rect::new(PAD + w - 248.0, bottom, 120.0, 32.0);
        let cancelled = ui.button_kind_at(cancel, tr("Cancel"), ButtonKind::Secondary, ());
        // Enter must not send by accident.
        if !self.focused {
            if let Some(id) = cancelled.id {
                ui.request_focus(id);
                self.focused = true;
            }
        }
        let mut send = false;
        ui.disabled(self.busy, |ui| {
            let r = Rect::new(PAD + w - 120.0, bottom, 120.0, 32.0);
            send = ui.button_kind_at(r, tr("Send"), ButtonKind::Primary, ()).clicked;
        });
        let escaped = ui.events().iter().any(|e| matches!(e, echo_ui::Event::Escape));
        if add {
            self.add();
        } else if cancelled.clicked || escaped {
            self.decide(false);
        } else if send {
            self.decide(true);
        }
    }

    fn poll(&mut self) -> bool {
        match self.desk.view(self.shown.id) {
            Some(view) if view.version != self.shown.version => {
                self.show(view);
                true
            }
            Some(_) => false,
            // Answered, or the request was cancelled elsewhere.
            None => {
                self.done = true;
                false
            }
        }
    }

    fn wants_close(&self) -> bool {
        self.done
    }

    fn close(&mut self) {
        if !self.done {
            self.decide(false);
        }
    }
}

/// `--render privacy out.png [light] [uk] [scale=1.5]`, with made-up text.
pub fn render(path: &Path, options: &[String]) -> Result<(), String> {
    let mut scale = 1.0f32;
    let mut settings = Settings { follow_windows_theme: false, ..Settings::default() };
    for option in options {
        match option.as_str() {
            "light" => settings.theme = "light".into(),
            "uk" => settings.language = "uk".into(),
            value if value.starts_with("scale=") => {
                scale = value[6..].parse().map_err(|_| "invalid render scale")?;
                if !scale.is_finite() || !(0.5..=4.0).contains(&scale) {
                    return Err("render scale must be between 0.5 and 4".into());
                }
            }
            _ => return Err(format!("unknown render option '{option}'")),
        }
    }
    set_language(if settings.language == "uk" { Language::Uk } else { Language::En });
    let view = View {
        text: "[00:00:04] Me: Please send the plan to [EMAIL_1] and call [ТЕЛЕФОН_1].\n\
               [00:00:09] Speaker: We agreed with [ОСОБА_1] on *Friday*, project [ІНШЕ_1].\n\nQuestion:\nSummary"
            .into(),
        warning: format!("{}{}", tr(echo_core::privacy::MODEL_UNAVAILABLE_WARNING), tr("Ollama is not running")),
        ..View::default()
    };
    let mut page = PreviewPage::new(Arc::default(), view, settings);
    let theme = page.theme();
    let bytes = echo_gfx::render_png(WIDTH, HEIGHT, scale, None, |p| {
        let bg = theme.popup_solid;
        let all = echo_gfx::Rect::new(0.0, 0.0, WIDTH, HEIGHT);
        p.fill_rounded_rect(all, 0.0, echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0))?;
        let mut canvas = PainterCanvas::new(p);
        let bounds = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
        Session::<()>::new().paint(&mut canvas, &theme, scale, &Input::default(), &[], bounds, |ui| page.view(ui));
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
