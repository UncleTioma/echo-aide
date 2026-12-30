//! Single-line text field over `echo_core::textbox::TextBox`: keys, text, IME preedit, caret and selection.

use crate::canvas::{TextOpts, TextStyle};
use crate::geom::{Point, Rect};
use crate::ids::WidgetId;
use crate::input::{Button, Ime, Key, KeyPress};
use crate::interact::Event;
use crate::layout::Size;
use crate::record::{Cursor, MotionKind, Role};
use crate::ui::{Response, Spec, Ui};
use echo_core::textbox::{char_to_byte, TextBox};

const PAD: f32 = 10.0;
const CARET_W: f32 = 1.5;

#[derive(Clone, Debug, Default)]
pub struct FieldResponse {
    pub response: Response,
    /// Committed or preedit text changed.
    pub changed: bool,
    /// Enter outside IME composition.
    pub submitted: bool,
    /// Ctrl+C / Ctrl+X: the host puts this on the clipboard.
    pub copied: Option<String>,
    /// Caret position, for the IME candidate window.
    pub caret_rect: Rect,
}

fn edit_key(tb: &mut TextBox, press: KeyPress, out: &mut FieldResponse) {
    // The IME owns the keys while composing.
    if tb.composition_cursor().is_some() {
        return;
    }
    let (shift, ctrl) = (press.mods.shift, press.mods.ctrl);
    match press.key {
        Key::Left if ctrl => drop(tb.word_left(shift)),
        Key::Right if ctrl => drop(tb.word_right(shift)),
        Key::Left => drop(tb.left(shift)),
        Key::Right => drop(tb.right(shift)),
        Key::Home => drop(tb.home(shift)),
        Key::End => drop(tb.end(shift)),
        Key::Backspace if ctrl => drop(tb.delete_word_left()),
        Key::Delete if ctrl => drop(tb.delete_word_right()),
        Key::Backspace => drop(tb.backspace()),
        Key::Delete => drop(tb.delete()),
        Key::Enter => out.submitted = true,
        // AltGr arrives as Ctrl+Alt and types characters, so it is not a shortcut.
        Key::Char(c) if ctrl && !press.mods.alt => match c.to_ascii_lowercase() {
            'a' => drop(tb.select_all()),
            'c' if !tb.selection().is_empty() => out.copied = Some(tb.copy()),
            'x' if !tb.selection().is_empty() => out.copied = Some(tb.cut().0),
            'z' if shift => drop(tb.redo()),
            'z' => drop(tb.undo()),
            'y' => drop(tb.redo()),
            _ => {}
        },
        _ => {}
    }
}

impl<A: Clone> Ui<'_, A> {
    fn prefix_width(&mut self, text: &str, chars: usize, style: &TextStyle) -> f32 {
        self.measure(&text[..char_to_byte(text, chars)], style).x
    }

    /// Character boundary nearest to `x` (measured from the start of the text).
    fn char_at(&mut self, text: &str, x: f32, style: &TextStyle) -> usize {
        let count = text.chars().count();
        let mut before = 0.0;
        for i in 1..=count {
            let w = self.prefix_width(text, i, style);
            if x < (before + w) / 2.0 {
                return i - 1;
            }
            before = w;
        }
        count
    }

    fn char_at_offset(&mut self, tb: &TextBox, secret: bool, x: f32, style: &TextStyle) -> usize {
        if secret {
            let bullets = "\u{2022}".repeat(tb.text().chars().count());
            self.char_at(&bullets, x, style)
        } else {
            self.char_at(tb.text(), x, style)
        }
    }

    /// Moves the caret or selection of `tb` from a left press, drag or click inside `inner`.
    pub fn place_caret(&mut self, id: WidgetId, inner: Rect, shift_x: f32, tb: &mut TextBox, style: &TextStyle) {
        self.place_caret_inner(id, inner, shift_x, tb, style, false);
    }

    fn place_caret_inner(
        &mut self,
        id: WidgetId,
        inner: Rect,
        shift_x: f32,
        tb: &mut TextBox,
        style: &TextStyle,
        secret: bool,
    ) {
        let origin = self.interaction().press_origin(id).map(|(o, _)| o);
        if let (Some(o), Some(p)) = (origin, self.input().pointer) {
            let from = self.char_at_offset(tb, secret, o.x - inner.x + shift_x, style);
            if self.input().pressed(Button::Left) {
                let shift = self.input().mods.shift;
                tb.set_selection(if shift { tb.anchor() } else { from }, from);
            } else if self.interaction().is_dragging(id) {
                let to = self.char_at_offset(tb, secret, p.x - inner.x + shift_x, style);
                tb.set_selection(from, to);
            }
        } else if self.input().pressed(Button::Left) {
            // Press and release inside one frame.
            let click = self.events().iter().find_map(|e| match e {
                Event::Click { id: c, pos, keyboard: false, .. } if *c == id => Some(*pos),
                _ => None,
            });
            if let Some(p) = click {
                let at = self.char_at_offset(tb, secret, p.x - inner.x + shift_x, style);
                tb.set_selection(at, at);
            }
        }
    }

    pub fn text_field(&mut self, name: &str, tb: &mut TextBox, placeholder: &str) -> FieldResponse {
        let h = self.theme().control_h;
        let rect = self.alloc(Size::FILL, Size::Fixed(h));
        self.text_field_at(rect, name, tb, placeholder)
    }

    pub fn text_field_at(&mut self, rect: Rect, name: &str, tb: &mut TextBox, placeholder: &str) -> FieldResponse {
        self.field_at(rect, name, tb, placeholder, false, 0.0)
    }

    /// With `lead` more room before the text, for an icon the caller draws there.
    pub fn text_field_after(
        &mut self,
        rect: Rect,
        lead: f32,
        name: &str,
        tb: &mut TextBox,
        placeholder: &str,
    ) -> FieldResponse {
        self.field_at(rect, name, tb, placeholder, false, lead)
    }

    /// A password-style field: only dots are drawn and reported, and nothing can be copied out.
    pub fn secret_field_at(&mut self, rect: Rect, name: &str, tb: &mut TextBox, placeholder: &str) -> FieldResponse {
        self.field_at(rect, name, tb, placeholder, true, 0.0)
    }

    fn field_at(
        &mut self,
        rect: Rect,
        name: &str,
        tb: &mut TextBox,
        placeholder: &str,
        secret: bool,
        lead: f32,
    ) -> FieldResponse {
        let shown = |text: &str| if secret { "\u{2022}".repeat(text.chars().count()) } else { text.to_string() };
        let t = self.theme();
        let style = self.field_font();
        let id: WidgetId = self.make_id(name);
        let inner = Rect::new(rect.x + PAD + lead, rect.y, (rect.w - 2.0 * PAD - lead).max(0.0), rect.h);
        let mut out = FieldResponse::default();
        let before = tb.display_text();
        let enabled = !self.is_disabled();

        // Scroll as last drawn, so a click lands on the character the user sees.
        let caret = tb.composition_cursor().unwrap_or_else(|| tb.caret());
        let mut shift_x = (self.prefix_width(&shown(&before.0), caret, &style) - inner.w).max(0.0);

        if enabled {
            for e in self.events() {
                match e {
                    Event::Text { id: i, text, paste } if *i == id => {
                        if *paste {
                            tb.paste(text);
                        } else {
                            tb.insert(text);
                        }
                    }
                    Event::Ime { id: i, ime } if *i == id => match ime {
                        Ime::Update { text, cursor } => drop(tb.set_composition(text, *cursor)),
                        Ime::Commit(text) => drop(tb.commit_composition(text)),
                        Ime::Cancel => drop(tb.cancel_composition()),
                    },
                    Event::Key { id: k, key } if *k == Some(id) => edit_key(tb, *key, &mut out),
                    _ => {}
                }
            }
            self.place_caret_inner(id, inner, shift_x, tb, &style, secret);
        }

        let (text, preedit) = tb.display_text();
        out.changed = (&text, &preedit) != (&before.0, &before.1);
        let text = shown(&text);
        if secret {
            out.copied = None;
        }
        let caret = tb.composition_cursor().unwrap_or_else(|| tb.caret());
        let caret_x = self.prefix_width(&text, caret, &style);
        shift_x = (caret_x - inner.w).max(0.0);

        let mut spec: Spec<A> = Spec::focusable(Role::Edit, name);
        spec.cursor = Cursor::IBeam;
        spec.draggable = true;
        spec.value = Some(text.clone());
        spec.password = secret;
        let r = self.widget(id, rect, spec);
        out.response = r;

        let look = t.field.look(r.enabled, false, r.hovered, false);
        let look = if r.focused { t.field.focused } else { look };
        self.fill(rect, t.radius_md, look.fill);
        self.stroke(rect, t.radius_md, 1.0, look.border);

        let line_h = self.measure("Ag", &style).y;
        let top = rect.y + (rect.h - line_h) / 2.0;
        let caret_rect = Rect::new(inner.x + caret_x - shift_x, top, CARET_W, line_h);
        out.caret_rect = caret_rect;
        let selection = tb.selection();
        // One px past the field edge so a caret after the last character is not cut.
        let clip = Rect::new(inner.x, rect.y, inner.w + CARET_W, rect.h);
        self.clip(clip, 0.0, |ui| {
            let origin = inner.x - shift_x;
            if r.focused && preedit.is_none() && !selection.is_empty() {
                let a = ui.prefix_width(&text, selection.start, &style);
                let b = ui.prefix_width(&text, selection.end, &style);
                ui.fill(Rect::new(origin + a, top, b - a, line_h), 2.0, t.selection);
            }
            let width = ui.measure(&text, &style).x.max(inner.w);
            let opts = TextOpts { ellipsis: false, ..TextOpts::default() };
            if text.is_empty() {
                let c = ui.tint(t.text_dim);
                ui.draw_text(placeholder, inner, &style, c, TextOpts::default());
            } else {
                ui.draw_text(&text, Rect::new(origin, rect.y, width, rect.h), &style, look.text, opts);
            }
            if let Some(range) = &preedit {
                let a = ui.prefix_width(&text, range.start, &style);
                let b = ui.prefix_width(&text, range.end, &style);
                let y = top + line_h;
                ui.line(Point::new(origin + a, y), Point::new(origin + b, y), 1.0, look.text);
            }
            if r.focused && ui.static_carets() {
                ui.fill(caret_rect, 0.0, t.text);
            }
        });
        if r.focused {
            self.motion(id, caret_rect, MotionKind::CaretBlink);
        }
        out
    }
}
