//! Confirmation dialog: scrim, card, title, explanation and two buttons.

use crate::canvas::TextOpts;
use crate::controls::ButtonKind;
use crate::geom::Rect;
use crate::ids::WidgetId;
use crate::interact::Event;
use crate::record::Role;
use crate::ui::Ui;

const WIDTH: f32 = 400.0;
const PAD: f32 = 20.0;
const LINE_H: f32 = 20.0;
const WARN: char = '\u{E7BA}';

/// The caller passes translated strings.
#[derive(Clone, Copy, Debug)]
pub struct Confirm<'a> {
    pub title: &'a str,
    /// Lines of explanation; no wrapping here.
    pub body: &'a [&'a str],
    pub confirm: &'a str,
    pub cancel: &'a str,
    pub danger: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DialogResponse {
    pub confirmed: bool,
    /// Cancel button or Esc.
    pub cancelled: bool,
    pub confirm_id: Option<WidgetId>,
    pub cancel_id: Option<WidgetId>,
}

impl<A: Clone> Ui<'_, A> {
    /// Modal over `bounds`; focus starts on Cancel so Enter cannot confirm by accident.
    pub fn confirm_dialog(&mut self, bounds: Rect, d: Confirm, on_confirm: A, on_cancel: A) -> DialogResponse {
        let t = self.theme();
        let w = WIDTH.min(bounds.w - 2.0 * t.space_lg);
        let h = 2.0 * PAD + 28.0 + t.space_md + d.body.len() as f32 * LINE_H + t.space_lg + t.control_h;
        let card = Rect::new(bounds.x + (bounds.w - w) / 2.0, bounds.y + (bounds.h - h) / 2.0, w, h);
        let mut out = DialogResponse::default();
        self.modal(bounds, d.title);
        self.fill(bounds, 0.0, t.scrim);
        self.shadow(card, t.radius_lg, &t.shadow_strong);
        self.fill(card, t.radius_lg, t.popup_solid);
        let tone = if d.danger { t.danger } else { t.warn };
        self.stroke(card, t.radius_lg, 2.0, tone.mul_alpha(0.5));
        self.a11y_group(Role::Dialog, d.title, card, |ui| {
            let inner = card.deflate(crate::geom::Insets::all(PAD));
            ui.glyph(WARN, Rect::new(inner.x, inner.y, 28.0, 28.0), tone);
            let title = Rect::new(inner.x + 36.0, inner.y, inner.w - 36.0, 28.0);
            ui.draw_text(d.title, title, &t.font_title, t.text_strong, TextOpts::default());
            let mut y = title.bottom() + t.space_md;
            for line in d.body {
                let r = Rect::new(inner.x, y, inner.w, LINE_H);
                ui.draw_text(line, r, &t.font_body, t.text_dim, TextOpts::default());
                let id = ui.make_id(line);
                ui.a11y_text(id, Role::Text, line, r);
                y += LINE_H;
            }
            let width = |ui: &mut Self, text: &str| ui.measure(text, &t.font_label).x + 2.0 * t.space_lg;
            let (cw, aw) = (width(ui, d.cancel), width(ui, d.confirm));
            let by = inner.bottom() - t.control_h;
            let ok = Rect::new(inner.right() - aw, by, aw, t.control_h);
            let no = Rect::new(ok.x - t.space_sm - cw, by, cw, t.control_h);
            let kind = if d.danger { ButtonKind::Danger } else { ButtonKind::Primary };
            let cancel = ui.button_kind_at(no, d.cancel, ButtonKind::Secondary, on_cancel);
            let confirm = ui.button_kind_at(ok, d.confirm, kind, on_confirm);
            out.cancel_id = cancel.id;
            out.confirm_id = confirm.id;
            out.cancelled = cancel.clicked;
            out.confirmed = confirm.clicked;
            if let Some(id) = cancel.id {
                ui.request_focus(id);
            }
        });
        out.cancelled |= self.events().iter().any(|e| matches!(e, Event::Escape));
        out
    }
}
