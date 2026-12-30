//! The old Echo chat's colours and small painters. Dark values are the web app's tokens.

use super::view::Msg;
use echo_ui::{Color, Point, Rect, Response, Role, Spec, TextAlign, TextOpts, TextStyle, Theme, ThemeKind, Ui};

pub const fn text(size: f32, weight: u16) -> TextStyle {
    TextStyle { size, weight, mono: false }
}
pub const fn mono(size: f32, weight: u16) -> TextStyle {
    TextStyle { size, weight, mono: true }
}
pub fn hex(rgb: u32) -> Color {
    Color::hex(rgb, 1.0)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub surface0: Color,
    pub surface1: Color,
    pub ink1: Color,
    pub ink2: Color,
    pub ink3: Color,
    pub ink4: Color,
    pub ink5: Color,
    /// White on dark themes, black on light; used with an alpha.
    tint: Color,
}

impl Palette {
    pub fn of(t: &Theme) -> Palette {
        match t.kind {
            ThemeKind::Dark => Palette {
                surface0: hex(0x121214),
                surface1: hex(0x19191b),
                ink1: hex(0xf5f5f5),
                ink2: hex(0xe5e5e5),
                ink3: hex(0xd4d4d4),
                ink4: hex(0xa3a3a3),
                ink5: hex(0x737373),
                tint: hex(0xffffff),
            },
            kind => Palette {
                surface0: if kind == ThemeKind::Midnight { hex(0x0b1220) } else { t.bar_bg },
                surface1: t.card,
                ink1: t.text_strong,
                ink2: t.text,
                ink3: t.text,
                ink4: t.text_dim,
                ink5: t.text_faint,
                tint: if kind == ThemeKind::Light { hex(0x18181b) } else { hex(0xffffff) },
            },
        }
    }

    pub fn tint(&self, alpha: f32) -> Color {
        self.tint.with_alpha(alpha)
    }

    /// `color` laid over the window background, opaque.
    pub fn over(&self, color: u32, alpha: f32) -> Color {
        mix(self.surface0, hex(color), alpha)
    }
}

pub fn mix(a: Color, b: Color, k: f32) -> Color {
    Color::rgba(a.r + (b.r - a.r) * k, a.g + (b.g - a.g) * k, a.b + (b.b - a.b) * k, 1.0)
}

/// The theme the chat's shared widgets (editor, markdown) are painted with.
pub fn chat_theme(base: &Theme) -> Theme {
    let p = Palette::of(base);
    let mut t = base.clone();
    let none = Color::rgba(0.0, 0.0, 0.0, 0.0);
    for look in [&mut t.field.rest, &mut t.field.hover, &mut t.field.pressed, &mut t.field.focused] {
        look.fill = none;
        look.border = none;
        look.text = p.ink1;
    }
    t.font_body = text(14.0, 400);
    if t.kind == ThemeKind::Dark {
        t.text = p.ink2;
        t.text_dim = p.ink5;
        t.text_strong = hex(0xffffff);
    }
    t
}

pub fn label(ui: &mut Ui<'_, Msg>, s: &str, rect: Rect, style: TextStyle, color: Color) {
    ui.draw_text(s, rect, &style, color, TextOpts::default());
}
pub fn right(ui: &mut Ui<'_, Msg>, s: &str, rect: Rect, style: TextStyle, color: Color) {
    ui.draw_text(s, rect, &style, color, TextOpts { align: TextAlign::End, ellipsis: false });
}
pub fn centered(ui: &mut Ui<'_, Msg>, s: &str, rect: Rect, style: TextStyle, color: Color) {
    ui.draw_text(s, rect, &style, color, TextOpts { align: TextAlign::Center, ellipsis: true });
}
pub fn width_of(ui: &mut Ui<'_, Msg>, s: &str, style: TextStyle) -> f32 {
    ui.measure(s, &style).x.ceil() + 1.0
}
/// Icons the system font lacks, drawn with lines.
pub const COINS: char = '\u{1}';
pub const CODE: char = '\u{2}';

pub fn glyph(ui: &mut Ui<'_, Msg>, g: char, center: Point, size: f32, color: Color) {
    if super::icons::draw(ui, g, center, size, color) {
        return;
    }
    let rect = Rect::new(center.x - size, center.y - size, size * 2.0, size * 2.0);
    ui.canvas().glyph(g, rect, size, color);
}

/// A four-point star with a small plus: the Echo mark (no such glyph in the icon font).
pub fn sparkles(ui: &mut Ui<'_, Msg>, c: Point, size: f32, color: Color) {
    let (r, w) = (size * 0.42, (size * 0.1).max(1.2));
    let c0 = Point::new(c.x - size * 0.06, c.y + size * 0.04);
    let k = r * 0.24;
    let points = [(0.0, -r), (k, -k), (r, 0.0), (k, k), (0.0, r), (-k, k), (-r, 0.0), (-k, -k)];
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        ui.line(Point::new(c0.x + a.0, c0.y + a.1), Point::new(c0.x + b.0, c0.y + b.1), w, color);
    }
    let (p, s) = (Point::new(c.x + size * 0.36, c.y - size * 0.34), size * 0.13);
    ui.line(Point::new(p.x - s, p.y), Point::new(p.x + s, p.y), w, color);
    ui.line(Point::new(p.x, p.y - s), Point::new(p.x, p.y + s), w, color);
}

/// Top-to-bottom gradient inside a rounded rectangle; `stops` are alphas at top, middle, bottom.
pub fn gradient(ui: &mut Ui<'_, Msg>, rect: Rect, radius: f32, color: Color, stops: [f32; 3]) {
    const BANDS: usize = 24;
    ui.clip(rect, radius, |ui| {
        let mut top = rect.y;
        for i in 0..BANDS {
            let bottom = ui.snap(rect.y + rect.h * (i + 1) as f32 / BANDS as f32);
            let at = (i as f32 + 0.5) / BANDS as f32 * 2.0;
            let k = if at < 1.0 { 0 } else { 1 };
            let alpha = stops[k] + (stops[k + 1] - stops[k]) * (at - k as f32);
            ui.fill(Rect::new(rect.x, top, rect.w, bottom - top), 0.0, color.with_alpha(alpha));
            top = bottom;
        }
    });
}

/// A rounded box whose one corner is sharp: the tail of a bubble or a card.
pub fn tailed(ui: &mut Ui<'_, Msg>, rect: Rect, fill: Color, border: Color, right_tail: bool) {
    ui.fill(rect, 16.0, fill);
    ui.stroke(rect, 16.0, 1.0, border);
    let x = if right_tail { rect.right() - 16.0 } else { rect.x };
    ui.clip(Rect::new(x, rect.y, 16.0, 16.0), 0.0, |ui| {
        ui.fill(rect, 4.0, fill);
        ui.stroke(rect, 4.0, 1.0, border);
    });
}

pub fn focus_ring(ui: &mut Ui<'_, Msg>, r: &Response, radius: f32) {
    if r.focus_visible {
        let color = ui.theme().focus_ring;
        ui.stroke(r.rect, radius, 2.0, color);
    }
}

/// A clickable area; the caller paints it.
pub fn hit(ui: &mut Ui<'_, Msg>, key: &str, rect: Rect, name: &str, action: Msg) -> Response {
    let id = ui.make_id(key);
    ui.widget(id, rect, Spec::clickable(Role::Button, name, action))
}

/// An icon-only button with a tooltip.
pub fn icon(ui: &mut Ui<'_, Msg>, key: &str, rect: Rect, g: char, size: f32, name: &str, action: Msg) {
    let p = Palette::of(ui.theme());
    let id = ui.make_id(key);
    let mut spec = Spec::clickable(Role::Button, name, action);
    spec.tooltip = Some(name.to_owned());
    let r = ui.widget(id, rect, spec);
    if r.hovered {
        ui.fill(rect, 12.0, p.tint(0.1));
    }
    glyph(ui, g, rect.center(), size, if r.hovered { p.ink1 } else { p.ink4 });
    focus_ring(ui, &r, 12.0);
}
