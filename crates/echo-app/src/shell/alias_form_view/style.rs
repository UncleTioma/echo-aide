//! Shared colors, typography, field frames, buttons and row context menu for aliases/workflows.

use echo_core::{alias_form::FormMode, i18n::tr, textbox::TextBox};
use echo_ui::{
    Color, FieldResponse, MenuItem, Point, Rect, Response, Role, SelectResponse, SelectState, Spec, TextAlign,
    TextOpts, TextStyle, ThemeKind, Ui,
};

pub const PAD: f32 = 12.0;
pub const AMBER: u32 = 0xf59e0b;
pub const AMBER_LIGHT: u32 = 0xfbbf24;
pub const AMBER_INK: u32 = 0x1c1404;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMenuAction {
    Run,
    Edit,
    Delete,
}

/// Theme-aware palette matching old Echo `tokens.css` and `bar.css`.
pub struct Palette {
    pub kind: ThemeKind,
    pub surface: Color,
    pub sunken: Color,
    pub surface1: Color,
    pub surface2: Color,
    pub tint: Color,
    pub line1: Color,
    pub line2: Color,
    pub input_bg: Color,
    pub input_line: Color,
    pub ink1: Color,
    pub ink2: Color,
    pub ink4: Color,
    pub ink5: Color,
    pub warn: Color,
    pub amber: Color,
    pub amber_text: Color,
    pub amber_focus: Color,
    pub danger: Color,
    pub ok: Color,
    pub hover: Color,
    pub btn_fill: Color,
    pub btn_hover: Color,
    pub accent_bg: Color,
    pub bar_icon: Color,
    pub transparent_fields: bool,
}

impl Palette {
    pub fn of<A: Clone>(ui: &Ui<'_, A>) -> Self {
        let t = ui.theme();
        let transparent_fields = t.field.rest.border.a == 0.0;
        let hex = |v| Color::hex(v, 1.0);
        match t.kind {
            ThemeKind::Dark => Self {
                kind: t.kind,
                surface: hex(0x171717),
                sunken: hex(0x0a0a0a),
                surface1: hex(0x171717),
                surface2: hex(0x262626),
                tint: hex(0xffffff),
                line1: hex(0x262626),
                line2: hex(0x404040),
                input_bg: t.input_bg,
                input_line: t.input_line,
                ink1: hex(0xf5f5f5),
                ink2: hex(0xe5e5e5),
                ink4: hex(0xa3a3a3),
                ink5: hex(0x737373),
                warn: hex(0xfbbf24),
                amber: hex(0xf59e0b),
                amber_text: hex(0xfcd34d),
                amber_focus: hex(0xfbbf24),
                danger: hex(0xfb7185),
                ok: t.ok,
                hover: t.hover,
                btn_fill: t.fill,
                btn_hover: t.fill_hover,
                accent_bg: t.accent_bg,
                bar_icon: t.icon,
                transparent_fields,
            },
            ThemeKind::Light => Self {
                kind: t.kind,
                surface: hex(0xf0f0ed),
                sunken: hex(0xe9e9e6),
                surface1: hex(0xf0f0ed),
                surface2: hex(0xe5e5e1),
                tint: hex(0x18181b),
                line1: hex(0xd8d8d2),
                line2: hex(0xbfbfb8),
                input_bg: t.input_bg,
                input_line: t.input_line,
                ink1: hex(0x222225),
                ink2: hex(0x303034),
                ink4: hex(0x60605c),
                ink5: hex(0x6a6a65),
                warn: hex(0x92400e),
                amber: hex(0x92400e),
                amber_text: hex(0x92400e),
                amber_focus: hex(0x92400e),
                danger: hex(0xbe123c),
                ok: t.ok,
                hover: t.hover,
                btn_fill: t.fill,
                btn_hover: t.fill_hover,
                accent_bg: t.accent_bg,
                bar_icon: t.icon,
                transparent_fields,
            },
            ThemeKind::Midnight => Self {
                kind: t.kind,
                surface: hex(0x101c2e),
                sunken: hex(0x070d18),
                surface1: hex(0x101c2e),
                surface2: hex(0x19283e),
                tint: hex(0xd8edff),
                line1: hex(0x223752),
                line2: hex(0x324d69),
                input_bg: t.input_bg,
                input_line: t.input_line,
                ink1: hex(0xe4f1fc),
                ink2: hex(0xd0e4f5),
                ink4: hex(0x98b5d0),
                ink5: hex(0x7893af),
                warn: hex(0xf5cd6c),
                amber: hex(0xf59e0b),
                amber_text: hex(0xfcd34d),
                amber_focus: hex(0xfbbf24),
                danger: hex(0xff92ad),
                ok: t.ok,
                hover: t.hover,
                btn_fill: t.fill,
                btn_hover: t.fill_hover,
                accent_bg: t.accent_bg,
                bar_icon: t.icon,
                transparent_fields,
            },
            ThemeKind::HighContrast => Self {
                kind: t.kind,
                surface: t.popup_solid,
                sunken: t.input_bg,
                surface1: t.surface,
                surface2: t.card,
                tint: t.text,
                line1: t.line,
                line2: t.border,
                input_bg: t.input_bg,
                input_line: t.input_line,
                ink1: t.text_strong,
                ink2: t.text,
                ink4: t.text_dim,
                ink5: t.text_dim,
                warn: t.text,
                amber: t.accent,
                amber_text: t.text,
                amber_focus: t.focus_ring,
                danger: t.danger,
                ok: t.ok,
                hover: t.hover,
                btn_fill: t.fill,
                btn_hover: t.fill_hover,
                accent_bg: t.accent_bg,
                bar_icon: t.accent,
                transparent_fields,
            },
        }
    }

    pub fn tint_alpha(&self, alpha: f32) -> Color {
        self.tint.with_alpha(alpha)
    }

    pub fn amber_alpha(&self, alpha: f32) -> Color {
        self.amber.with_alpha(alpha)
    }

    pub fn list_border(&self) -> Color {
        if self.kind == ThemeKind::HighContrast {
            self.line2
        } else {
            self.amber.with_alpha(0.3)
        }
    }
}

pub fn font(size: f32, weight: u16) -> TextStyle {
    TextStyle::new(size, weight)
}

pub fn mono(size: f32, weight: u16) -> TextStyle {
    TextStyle { size, weight, mono: true }
}

pub fn draw_text<A: Clone>(
    ui: &mut Ui<'_, A>,
    s: &str,
    r: Rect,
    size: f32,
    weight: u16,
    color: Color,
    align: TextAlign,
) {
    ui.draw_text(s, r, &font(size, weight), color, TextOpts { align, ellipsis: true });
}

pub fn draw_mono<A: Clone>(
    ui: &mut Ui<'_, A>,
    s: &str,
    r: Rect,
    size: f32,
    weight: u16,
    color: Color,
    align: TextAlign,
) {
    ui.draw_text(s, r, &mono(size, weight), color, TextOpts { align, ellipsis: true });
}

/// `r` with `d` cut from every side.
pub fn shrink(r: Rect, d: f32) -> Rect {
    Rect::new(r.x + d, r.y + d, r.w - 2.0 * d, r.h - 2.0 * d)
}

pub fn focus_ring<A: Clone>(ui: &mut Ui<'_, A>, resp: &Response, radius: f32) {
    if resp.focus_visible {
        let color = ui.theme().focus_ring;
        ui.stroke(resp.rect, radius, 2.0, color);
    }
}

/// `border border-dashed`: 3 px dashes walked around a rounded rectangle.
pub fn dashed_border<A: Clone>(ui: &mut Ui<'_, A>, r: Rect, radius: f32, color: Color) {
    let r = shrink(r, 0.5);
    for (_, b) in [(r.x, r.y), (r.x, r.bottom())] {
        let mut x = r.x + radius;
        while x < r.right() - radius {
            ui.line(Point::new(x, b), Point::new((x + 3.0).min(r.right() - radius), b), 1.0, color);
            x += 6.0;
        }
    }
    for x in [r.x, r.right()] {
        let mut y = r.y + radius;
        while y < r.bottom() - radius {
            ui.line(Point::new(x, y), Point::new(x, (y + 3.0).min(r.bottom() - radius)), 1.0, color);
            y += 6.0;
        }
    }
    let corners = [
        (r.x + radius, r.y + radius, 180.0),
        (r.right() - radius, r.y + radius, 270.0),
        (r.right() - radius, r.bottom() - radius, 0.0),
        (r.x + radius, r.bottom() - radius, 90.0),
    ];
    for (cx, cy, from) in corners {
        for i in 0..3 {
            ui.arc(Point::new(cx, cy), radius, from + 30.0 * i as f32 + 7.5, 15.0, 1.0, color);
        }
    }
}

/// Solid amber Save/Create button (`bg-amber-500 text-[#1c1404] hover:bg-amber-400`).
pub fn amber_button<A: Clone>(ui: &mut Ui<'_, A>, key: &str, r: Rect, label: &str, noop: &A) -> bool {
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, label, noop.clone()));
    ui.fill(r, 8.0, Color::hex(if resp.hovered { AMBER_LIGHT } else { AMBER }, 1.0));
    draw_text(ui, label, r, 12.0, 600, Color::hex(AMBER_INK, 1.0), TextAlign::Center);
    focus_ring(ui, &resp, 8.0);
    resp.clicked
}

/// Text button matching `AliasPopupForm.tsx` `buttonClass` (`hover:bg-tint/5`).
pub fn subtle_button<A: Clone>(ui: &mut Ui<'_, A>, key: &str, r: Rect, label: &str, k: &Palette, noop: &A) -> bool {
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, label, noop.clone()));
    if resp.hovered || resp.pressed {
        ui.fill(r, 8.0, k.tint_alpha(0.05));
    }
    draw_text(ui, label, r, 12.0, 400, k.ink2, TextAlign::Center);
    focus_ring(ui, &resp, 8.0);
    resp.clicked
}

/// Bar button matching `bar.css` `.aliases-new` / `.aliases-footer button`.
pub fn bar_button<A: Clone>(ui: &mut Ui<'_, A>, key: &str, r: Rect, label: &str, k: &Palette, noop: &A) -> bool {
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, label, noop.clone()));
    ui.fill(r, 6.0, if resp.hovered { k.btn_hover } else { k.btn_fill });
    draw_text(ui, label, r, 12.0, 400, k.ink1, TextAlign::Center);
    focus_ring(ui, &resp, 6.0);
    resp.clicked
}

/// Dashed amber button (`border-dashed border-amber-500/30 text-warn hover:bg-tint/5`).
pub fn dashed_button<A: Clone>(ui: &mut Ui<'_, A>, key: &str, r: Rect, label: &str, k: &Palette, noop: &A) -> bool {
    let id = ui.make_id(key);
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, label, noop.clone()));
    if resp.hovered {
        ui.fill(r, 8.0, k.tint_alpha(0.05));
    }
    dashed_border(ui, r, 8.0, k.amber_alpha(0.3));
    draw_text(ui, label, r, 12.0, 400, k.warn, TextAlign::Center);
    focus_ring(ui, &resp, 8.0);
    resp.clicked
}

/// Text input framed with `bg-surface-sunken` and `border-amber-500/30` when painted over chat theme.
#[allow(clippy::too_many_arguments)]
pub fn styled_field_at<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Palette,
    mode: FormMode,
    r: Rect,
    name: &str,
    tb: &mut TextBox,
    placeholder: &str,
    step_field: bool,
) -> FieldResponse {
    if k.transparent_fields {
        let (fill, rest_border, focus_border, radius) = if step_field {
            (k.surface1, k.line1, k.amber_focus, 4.0)
        } else if mode == FormMode::Alias {
            (k.sunken, k.amber_alpha(0.3), k.amber_focus, 8.0)
        } else {
            (k.input_bg, k.input_line, k.amber_focus, 6.0)
        };
        ui.fill(r, radius, fill);
        let resp = ui.text_field_at(r, name, tb, placeholder);
        let border = if resp.response.focused { focus_border } else { rest_border };
        ui.stroke(shrink(r, 0.5), radius, 1.0, border);
        resp
    } else {
        ui.text_field_at(r, name, tb, placeholder)
    }
}

/// Select dropdown framed to match old Echo inputs when painted over `chat_theme`.
#[allow(clippy::too_many_arguments)]
pub fn styled_select_at<A: Clone, S: AsRef<str>>(
    ui: &mut Ui<'_, A>,
    k: &Palette,
    mode: FormMode,
    r: Rect,
    name: &str,
    options: &[S],
    selected: usize,
    state: &mut SelectState,
    step_field: bool,
) -> SelectResponse {
    if k.transparent_fields {
        let (fill, rest_border, focus_border, radius) = if step_field {
            (k.surface1, k.line1, k.amber_focus, 4.0)
        } else if mode == FormMode::Alias {
            (k.sunken, k.amber_alpha(0.3), k.amber_focus, 8.0)
        } else {
            (k.input_bg, k.input_line, k.amber_focus, 6.0)
        };
        ui.fill(r, radius, fill);
        let resp = ui.select_at(r, name, options, selected, state);
        let border = if state.open || resp.response.focused { focus_border } else { rest_border };
        ui.stroke(shrink(r, 0.5), radius, 1.0, border);
        resp
    } else {
        ui.select_at(r, name, options, selected, state)
    }
}

/// Flat action list for the row right-click / Shift+F10 context menu (`0=Run, 1=Edit, 2=Sep, 3=Delete`).
pub fn row_menu_items<A: Clone>(noop: &A) -> Vec<MenuItem<A>> {
    vec![
        MenuItem::new(tr("Run"), noop.clone()).glyph('\u{E768}'),
        MenuItem::new(tr("Edit"), noop.clone()).glyph('\u{E70F}'),
        MenuItem::Separator,
        MenuItem::new(tr("Delete"), noop.clone()).glyph('\u{E74D}'),
    ]
}

pub fn row_menu_action(highlight: Option<usize>) -> Option<RowMenuAction> {
    match highlight {
        Some(0) => Some(RowMenuAction::Run),
        Some(1) => Some(RowMenuAction::Edit),
        Some(3) => Some(RowMenuAction::Delete),
        _ => None,
    }
}
