//! The model chip's dropdown (old `ModelPill`): the provider's models, or the providers on right click.

use super::provider;
use super::style::{self, hex, mono, text, Palette};
use super::view::{ChatData, Msg};
use echo_core::i18n::tr;
use echo_ui::{Point, Rect, Role, ScrollModel, Spec, Ui};

pub const WIDTH: f32 = 256.0;
const HEAD: f32 = 30.0;
const ROW: f32 = 28.0;
const LOADING: f32 = 40.0;
const MAX_LIST: f32 = 224.0;
const FOOT: f32 = 37.0;

#[derive(Default)]
pub struct ModelMenu {
    /// The providers instead of the models (right click).
    pub providers: bool,
    /// The provider `list` belongs to.
    pub of: String,
    /// `None` until the first model answers.
    pub list: Option<Result<Vec<String>, String>>,
    pub scroll: ScrollModel,
    /// The provider is being asked; `list` may have the models that answered so far.
    pub checking: bool,
    /// Where the spinner has turned to, degrees.
    pub spin: f32,
}

/// Degrees per millisecond: a turn a second.
const SPIN: f32 = 0.36;

/// The spinner's angle at `ms`.
pub fn spin_at(ms: u64) -> f32 {
    (ms % 1000) as f32 * SPIN
}

impl ModelMenu {
    fn rows(&self) -> usize {
        if self.providers {
            provider::PROVIDERS.len()
        } else {
            match &self.list {
                Some(Ok(list)) => list.len(),
                _ => 0,
            }
        }
    }

    /// Whether the spinner is on the menu, once the menu is open.
    pub fn is_spinning(&self) -> bool {
        self.checking && !self.providers
    }

    fn spinner(&self, ui: &mut Ui<'_, Msg>, at: Point, color: echo_ui::Color) {
        ui.arc(at, 6.0, self.spin - 60.0, 300.0, 1.5, color);
    }

    pub fn paint(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>, chip: Rect, bounds: Rect) {
        let p = Palette::of(ui.theme());
        let rows = self.rows();
        let content = rows as f32 * ROW;
        let body = if !self.providers && self.list.is_none() {
            LOADING
        } else if rows == 0 {
            34.0
        } else {
            content.min(MAX_LIST)
        };
        let x = (chip.right() - WIDTH).clamp(8.0, (bounds.w - WIDTH - 8.0).max(8.0));
        let menu = Rect::new(x, chip.bottom() + 8.0, WIDTH, 9.0 + HEAD + body + FOOT + 8.0);
        let outside = ui.make_id("models-outside");
        let spec = Spec { focusable: false, ..Spec::clickable(Role::Pane, "", Msg::ToggleModels) };
        ui.widget(outside, bounds, spec);
        let shadow = ui.theme().shadow_popup;
        ui.shadow(menu, 16.0, &shadow);
        ui.block(menu, "models");
        ui.fill(menu, 16.0, p.surface1);
        ui.stroke(menu, 16.0, 1.0, p.tint(0.1));

        let head = Rect::new(menu.x + 20.0, menu.y + 9.0, menu.w - 60.0, HEAD);
        let title = if self.providers {
            tr("Provider")
        } else if self.checking && rows > 0 {
            tr("Checking availability…")
        } else {
            tr("Available models")
        };
        let title = title.to_uppercase();
        style::label(ui, &title, head, text(11.0, 600), p.ink5);
        if !self.providers {
            let refresh = Rect::new(menu.right() - 38.0, menu.y + 11.0, 26.0, 26.0);
            if self.checking && rows > 0 {
                self.spinner(ui, refresh.center(), p.ink4);
            } else if self.list.is_some() && !self.checking {
                let name = tr("Refresh — re-check availability");
                style::icon(ui, "models-refresh", refresh, '\u{E72C}', 14.0, name, Msg::RefreshModels);
            } else {
                style::glyph(ui, '\u{E72C}', refresh.center(), 14.0, p.ink5);
            }
        }

        let area = Rect::new(menu.x + 8.0, menu.y + 9.0 + HEAD, menu.w - 16.0, body);
        if !self.providers && self.list.is_none() {
            let at = Point::new(area.x + 20.0, area.center().y);
            self.spinner(ui, at, p.ink4);
            let row = Rect::new(area.x + 34.0, area.y, area.w - 40.0, area.h);
            style::label(ui, tr("Checking availability…"), row, text(12.0, 400), p.ink4);
        } else if rows == 0 {
            let (message, color) = match &self.list {
                Some(Err(e)) => (e.as_str(), hex(0xfcd34d)),
                _ => (tr("No models available"), p.ink4),
            };
            style::label(ui, message, Rect::new(area.x + 12.0, area.y, area.w - 24.0, area.h), text(12.0, 400), color);
        } else {
            let items: Vec<(String, String, bool, Msg)> = if self.providers {
                provider::PROVIDERS
                    .iter()
                    .map(|(id, name)| {
                        ((*id).to_owned(), (*name).to_owned(), *id == data.provider, Msg::PickProvider(id))
                    })
                    .collect()
            } else {
                let list = self.list.as_ref().and_then(|l| l.as_ref().ok()).map(Vec::as_slice).unwrap_or_default();
                list.iter().map(|m| (m.clone(), m.clone(), *m == data.model, Msg::PickModel(m.clone()))).collect()
            };
            ui.scroll_view("models-list", area, &mut self.scroll, content, |ui| {
                let top = ui.remaining().y;
                for (i, (key, name, active, action)) in items.into_iter().enumerate() {
                    let row = Rect::new(area.x, top + i as f32 * ROW, area.w, ROW);
                    let id = ui.make_id(&key);
                    let mut spec = Spec::clickable(Role::Button, &name, action);
                    spec.selected = active;
                    let r = ui.widget(id, row, spec);
                    if active {
                        ui.fill(row, 8.0, hex(0x3b82f6).with_alpha(0.15));
                    } else if r.hovered {
                        ui.fill(row, 8.0, p.tint(0.1));
                    }
                    let inner = Rect::new(row.x + 12.0, row.y, row.w - 40.0, row.h);
                    let color = if active { hex(0xbfdbfe) } else { p.ink2 };
                    style::label(ui, &name, inner, mono(12.0, 400), color);
                    if active {
                        let at = Point::new(row.right() - 16.0, row.center().y);
                        ui.line(Point::new(at.x - 5.0, at.y), Point::new(at.x - 1.5, at.y + 3.5), 1.5, color);
                        ui.line(Point::new(at.x - 1.5, at.y + 3.5), Point::new(at.x + 5.0, at.y - 3.5), 1.5, color);
                    }
                    style::focus_ring(ui, &r, 8.0);
                }
            });
        }

        let y = area.bottom() + 7.0;
        ui.fill(Rect::new(menu.x + 12.0, y, menu.w - 24.0, 1.0), 0.0, p.tint(0.08));
        let row = Rect::new(menu.x + 8.0, y + 3.0, menu.w - 16.0, 27.0);
        let name = tr("AI Settings…");
        let r = style::hit(ui, "ai-settings", row, name, Msg::AiSettings);
        let inner = Rect::new(row.x + 12.0, row.y, row.w - 24.0, row.h);
        style::label(ui, name, inner, text(11.0, 400), if r.hovered { p.ink3 } else { p.ink5 });
        style::focus_ring(ui, &r, 8.0);
    }
}
