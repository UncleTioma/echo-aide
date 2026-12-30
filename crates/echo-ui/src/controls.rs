//! Buttons, toggles, checkbox, radio, tabs and rows. Each records role/name/state for UI Automation.

use crate::canvas::{TextAlign, TextOpts};
use crate::geom::Rect;
use crate::layout::{Dir, Size};
use crate::record::{Cursor, Role};
use crate::ui::{Response, Spec, Ui};

const SWITCH_W: f32 = 34.0;
const SWITCH_H: f32 = 20.0;
const KNOB: f32 = 16.0;
const BOX: f32 = 16.0;
const CHECK: char = '\u{E73E}';
const TAB_H: f32 = 32.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ButtonKind {
    Primary,
    #[default]
    Secondary,
    /// No fill until hovered.
    Subtle,
    /// Destructive confirmation.
    Danger,
}

impl<A: Clone> Ui<'_, A> {
    /// Content-sized in a row, full width in a column.
    fn control_rect(&mut self, content_w: f32, h: f32) -> Rect {
        match self.flow_dir() {
            Dir::Row => self.alloc(Size::Fixed(content_w), Size::Fixed(h)),
            Dir::Column => self.alloc(Size::FILL, Size::Fixed(h)),
        }
    }

    pub(crate) fn focus_ring(&mut self, r: &Response, radius: f32) {
        if r.focus_visible {
            let c = self.theme().focus_ring;
            self.stroke(r.rect.inflate(2.0), radius + 2.0, 2.0, c);
        }
    }

    pub fn label(&mut self, text: &str) -> Rect {
        let style = self.theme().font_body;
        let m = self.measure(text, &style);
        let rect = match self.flow_dir() {
            Dir::Row => self.alloc(Size::Fixed(m.x), Size::Fixed(m.y)),
            Dir::Column => self.alloc(Size::FILL, Size::Fixed(m.y)),
        };
        let id = self.make_id(text);
        self.a11y_text(id, Role::Text, text, rect);
        let c = self.tint(self.theme().text);
        self.draw_text(text, rect, &style, c, TextOpts::default());
        rect
    }

    /// Secondary button.
    pub fn button(&mut self, text: &str, action: A) -> Response {
        self.button_kind(text, ButtonKind::Secondary, action)
    }

    pub fn button_kind(&mut self, text: &str, kind: ButtonKind, action: A) -> Response {
        let t = self.theme();
        let tw = self.measure(text, &t.font_label).x;
        let rect = self.control_rect(tw + 2.0 * t.pad_x, t.control_h);
        self.button_kind_at(rect, text, kind, action)
    }

    pub fn button_at(&mut self, rect: Rect, text: &str, action: A) -> Response {
        self.button_kind_at(rect, text, ButtonKind::Secondary, action)
    }

    pub fn button_kind_at(&mut self, rect: Rect, text: &str, kind: ButtonKind, action: A) -> Response {
        let t = self.theme();
        let id = self.make_id(text);
        let r = self.widget(id, rect, Spec::clickable(Role::Button, text, action));
        let style = match kind {
            ButtonKind::Primary | ButtonKind::Danger => t.primary,
            ButtonKind::Secondary => t.secondary,
            ButtonKind::Subtle => t.subtle,
        };
        let mut look = style.look(r.enabled, r.pressed, r.hovered, r.focus_visible);
        if kind == ButtonKind::Danger {
            let k = if !r.enabled {
                t.disabled_alpha
            } else if r.pressed {
                0.75
            } else if r.hovered {
                0.88
            } else {
                1.0
            };
            look.fill = t.danger.mul_alpha(k);
        }
        self.fill(rect, t.radius_md, look.fill);
        if look.border.a > 0.0 {
            self.stroke(rect, t.radius_md, 1.0, look.border);
        }
        let opts = TextOpts { align: TextAlign::Center, ellipsis: true };
        self.draw_text(text, rect, &t.font_label, look.text, opts);
        self.ripple(&r, t.radius_md);
        self.focus_ring(&r, t.radius_md);
        r
    }

    /// Square icon button; `name` is what Narrator reads and the tooltip shows.
    pub fn icon_button(&mut self, glyph: char, name: &str, action: A) -> Response {
        let t = self.theme();
        let rect = self.alloc(Size::Fixed(t.control_h), Size::Fixed(t.control_h));
        let id = self.make_id(name);
        let mut spec = Spec::clickable(Role::Button, name, action);
        spec.tooltip = Some(name.to_string());
        let r = self.widget(id, rect, spec);
        let look = t.subtle.look(r.enabled, r.pressed, r.hovered, r.focus_visible);
        if look.fill.a > 0.0 {
            self.fill(rect, t.radius_widget, look.fill);
        }
        let c = self.tint(t.icon);
        let c = if r.hovered && r.enabled { look.text } else { c };
        self.glyph(glyph, rect, c);
        self.ripple(&r, t.radius_widget);
        self.focus_ring(&r, t.radius_widget);
        r
    }

    /// Switch with a label; the caller owns `on` and flips it when `clicked`.
    pub fn toggle(&mut self, name: &str, on: bool, action: A) -> Response {
        let t = self.theme();
        let rect = self.alloc(Size::FILL, Size::Fixed(t.control_h));
        let id = self.make_id(name);
        let mut spec = Spec::clickable(Role::Switch, name, action);
        spec.checked = Some(on);
        let r = self.widget(id, rect, spec);
        let c = self.tint(t.text);
        let label = Rect::new(rect.x, rect.y, (rect.w - SWITCH_W - t.space_sm).max(0.0), rect.h);
        self.draw_text(name, label, &t.font_body, c, TextOpts::default());
        let track = Rect::new(rect.right() - SWITCH_W, rect.y + (rect.h - SWITCH_H) / 2.0, SWITCH_W, SWITCH_H);
        let mut track_c = if on { t.switch_on } else { t.switch_off };
        if r.hovered && r.enabled {
            track_c = track_c.mul_alpha(if r.pressed { 0.8 } else { 0.9 });
        }
        let track_c = if r.enabled { track_c } else { track_c.mul_alpha(t.disabled_alpha) };
        self.fill(track, SWITCH_H / 2.0, track_c);
        let inset = (SWITCH_H - KNOB) / 2.0;
        let kx = if on { track.right() - KNOB - inset } else { track.x + inset };
        self.fill(Rect::new(kx, track.y + inset, KNOB, KNOB), KNOB / 2.0, self.tint(t.knob));
        self.ripple(&r, t.radius_md);
        self.focus_ring(&r, t.radius_md);
        r
    }

    pub fn checkbox(&mut self, name: &str, checked: bool, action: A) -> Response {
        let t = self.theme();
        let tw = self.measure(name, &t.font_body).x;
        let rect = self.control_rect(BOX + t.space_sm + tw, t.control_h);
        let id = self.make_id(name);
        let mut spec = Spec::clickable(Role::CheckBox, name, action);
        spec.checked = Some(checked);
        let r = self.widget(id, rect, spec);
        let b = Rect::new(rect.x, rect.y + (rect.h - BOX) / 2.0, BOX, BOX);
        if checked {
            let look = t.primary.look(r.enabled, r.pressed, r.hovered, false);
            self.fill(b, 4.0, look.fill);
            self.canvas().glyph(CHECK, b, 12.0, look.text);
        } else {
            let look = t.field.look(r.enabled, r.pressed, r.hovered, false);
            self.fill(b, 4.0, look.fill);
            self.stroke(b, 4.0, 1.0, self.tint(t.text_faint));
        }
        let c = self.tint(t.text);
        let label = Rect::new(b.right() + t.space_sm, rect.y, (rect.w - BOX - t.space_sm).max(0.0), rect.h);
        self.draw_text(name, label, &t.font_body, c, TextOpts::default());
        self.ripple(&r, t.radius_sm);
        self.focus_ring(&r, t.radius_sm);
        r
    }

    /// One tab stop; arrows move and select. `action(i)` is the click action of option `i`.
    pub fn radio_group(&mut self, name: &str, options: &[&str], selected: usize, action: impl Fn(usize) -> A) {
        let t = self.theme();
        let rows = options.len() as f32;
        let area = self.alloc(Size::FILL, Size::Fixed(rows * t.control_h));
        self.a11y_group(Role::Group, name, area, |ui| {
            ui.focus_group(name, |ui| {
                for (i, label) in options.iter().enumerate() {
                    let rect = Rect::new(area.x, area.y + i as f32 * t.control_h, area.w, t.control_h);
                    ui.radio_at(rect, label, i == selected, action(i));
                }
            });
        });
    }

    fn radio_at(&mut self, rect: Rect, name: &str, on: bool, action: A) -> Response {
        let t = self.theme();
        let id = self.make_id(name);
        let mut spec = Spec::clickable(Role::Radio, name, action);
        spec.checked = Some(on);
        spec.selected = on;
        let r = self.widget(id, rect, spec);
        let b = Rect::new(rect.x, rect.y + (rect.h - BOX) / 2.0, BOX, BOX);
        if on {
            let look = t.primary.look(r.enabled, r.pressed, r.hovered, false);
            self.fill(b, BOX / 2.0, look.fill);
            self.fill(b.inflate(-5.0), 3.0, look.text);
        } else {
            let look = t.field.look(r.enabled, r.pressed, r.hovered, false);
            self.fill(b, BOX / 2.0, look.fill);
            self.stroke(b, BOX / 2.0, 1.0, self.tint(t.text_faint));
        }
        let c = self.tint(t.text);
        let label = Rect::new(b.right() + t.space_sm, rect.y, (rect.w - BOX - t.space_sm).max(0.0), rect.h);
        self.draw_text(name, label, &t.font_body, c, TextOpts::default());
        self.ripple(&r, t.radius_sm);
        self.focus_ring(&r, t.radius_sm);
        r
    }

    /// Tab strip with an accent underline; one tab stop, arrows switch.
    pub fn tabs(&mut self, name: &str, labels: &[&str], selected: usize, action: impl Fn(usize) -> A) {
        let t = self.theme();
        let strip = self.alloc(Size::FILL, Size::Fixed(TAB_H));
        self.fill(Rect::new(strip.x, strip.bottom() - 1.0, strip.w, 1.0), 0.0, t.line);
        self.a11y_group(Role::Group, name, strip, |ui| {
            ui.focus_group(name, |ui| {
                let mut x = strip.x;
                for (i, label) in labels.iter().enumerate() {
                    let w = ui.measure(label, &t.font_strong).x + 2.0 * t.pad_x;
                    let rect = Rect::new(x, strip.y, w, strip.h);
                    x += w + t.space_xs;
                    let id = ui.make_id(label);
                    let mut spec = Spec::clickable(Role::Tab, *label, action(i));
                    spec.selected = i == selected;
                    let r = ui.widget(id, rect, spec);
                    if r.hovered && r.enabled && i != selected {
                        ui.fill(rect, t.radius_sm, t.hover);
                    }
                    let c = ui.tint(if i == selected { t.text_strong } else { t.text_dim });
                    let opts = TextOpts { align: TextAlign::Center, ellipsis: true };
                    ui.draw_text(label, rect, &t.font_strong, c, opts);
                    if i == selected {
                        let line = Rect::new(rect.x + t.pad_x, rect.bottom() - 2.0, rect.w - 2.0 * t.pad_x, 2.0);
                        ui.fill(line, 1.0, ui.tint(t.accent));
                    }
                    ui.ripple(&r, t.radius_sm);
                    ui.focus_ring(&r, t.radius_sm);
                }
            });
        });
    }

    /// Full-width list row with a title; `selected` is drawn and reported to accessibility.
    pub fn list_row(&mut self, title: &str, selected: bool, action: A) -> Response {
        let t = self.theme();
        let rect = self.alloc(Size::FILL, Size::Fixed(t.row_h));
        self.list_row_at(rect, title, selected, action)
    }

    pub fn list_row_at(&mut self, rect: Rect, title: &str, selected: bool, action: A) -> Response {
        let t = self.theme();
        let id = self.make_id(title);
        let mut spec = Spec::clickable(Role::ListItem, title, action);
        spec.selected = selected;
        spec.cursor = Cursor::Arrow;
        let r = self.widget(id, rect, spec);
        if selected {
            self.fill(rect, t.radius_sm, self.tint(t.selected));
        } else if r.hovered && r.enabled {
            self.fill(rect, t.radius_sm, self.tint(t.hover));
        }
        let text_rect = Rect::new(rect.x + t.pad_x, rect.y, (rect.w - 2.0 * t.pad_x).max(0.0), rect.h);
        let c = self.tint(t.text);
        self.draw_text(title, text_rect, &t.font_body, c, TextOpts::default());
        self.ripple(&r, t.radius_sm);
        self.focus_ring(&r, t.radius_sm);
        r
    }

    /// Bubble for `Session::tooltip`, placed by the host with `place_popup`.
    pub fn tooltip_bubble(&mut self, rect: Rect, text: &str) {
        let t = self.theme();
        self.shadow(rect, t.radius_md, &t.shadow_tooltip);
        self.fill(rect, t.radius_md, t.popup_solid);
        self.stroke(rect, t.radius_md, 1.0, t.line);
        let id = self.make_id(text);
        self.a11y_text(id, Role::ToolTip, text, rect);
        let opts = TextOpts { align: TextAlign::Center, ellipsis: true };
        self.draw_text(text, rect, &t.font_caption, t.text, opts);
    }

    /// Size `tooltip_bubble` wants for `text`.
    pub fn tooltip_size(&mut self, text: &str) -> crate::geom::Point {
        let style = self.theme().font_caption;
        let m = self.measure(text, &style);
        crate::geom::Point::new(m.x + 16.0, m.y + 8.0)
    }
}
