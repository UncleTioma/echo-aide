use echo_core::chat::feed::wrap_plain;
use echo_ui::{Color, Point, Rect, Response, Role, Spec, TextAlign, TextOpts, TextStyle, Theme, ThemeKind, Ui};

pub(super) fn hex(rgb: u32) -> Color {
    Color::hex(rgb, 1.0)
}

#[derive(Clone, Copy)]
pub(super) enum Tone {
    Ok,
    Warn,
    Bad,
    Neutral,
}

pub(super) struct Look {
    pub light: bool,
    pub panel: Color,
    pub header: Color,
    pub nav: Color,
    pub card: Color,
    pub card_line: Color,
    pub line: Color,
    pub line2: Color,
    pub line_key: Color,
    pub input: Color,
    pub input_line: Color,
    pub surface2: Color,
    pub surface3: Color,
    pub surface_voice: Color,
    pub ink1: Color,
    pub ink2: Color,
    pub ink4: Color,
    pub ink5: Color,
    pub label: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub primary_text: Color,
    pub switch_on: Color,
    pub switch_off: Color,
    pub danger: Color,
    pub ok: Color,
    pub warn: Color,
    pub indigo_soft: Color,
    tint: Color,
}

impl Look {
    pub fn of(t: &Theme) -> Look {
        let light = t.kind == ThemeKind::Light;
        match t.kind {
            ThemeKind::Light => Look {
                light,
                panel: hex(0xf0f0ed),
                header: hex(0xecece9),
                nav: hex(0xeeeee9),
                card: hex(0xffffff),
                card_line: hex(0xddddd7),
                line: hex(0xd8d8d2),
                line2: hex(0xbfbfb8),
                line_key: hex(0xbfbfb8),
                input: hex(0xffffff),
                input_line: hex(0xb8b8b0),
                surface2: hex(0xe5e5e1),
                surface3: hex(0xd4d4cf),
                surface_voice: hex(0xf0f0ed),
                ink1: hex(0x222225),
                ink2: hex(0x303034),
                ink4: hex(0x60605c),
                ink5: hex(0x6a6a65),
                label: hex(0x60605c),
                accent: hex(0x4f46e5),
                accent_hover: hex(0x4338ca),
                primary_text: hex(0xffffff),
                switch_on: hex(0x6366f1),
                switch_off: hex(0xd4d4cf),
                danger: hex(0xbe123c),
                ok: hex(0x065f46),
                warn: hex(0x92400e),
                indigo_soft: hex(0x4338ca),
                tint: hex(0x18181b),
            },
            ThemeKind::Midnight => Look {
                light,
                panel: hex(0x101c2e),
                header: hex(0x0c1626),
                nav: hex(0x0a1424),
                card: hex(0x132035),
                card_line: hex(0x293f59),
                line: hex(0x223752),
                line2: hex(0x324d69),
                line_key: hex(0x35506b),
                input: hex(0x080f1d),
                input_line: hex(0x35506b),
                surface2: hex(0x19283e),
                surface3: hex(0x293d56),
                surface_voice: hex(0x102034),
                ink1: hex(0xe4f1fc),
                ink2: hex(0xd0e4f5),
                ink4: hex(0x98b5d0),
                ink5: hex(0x7893af),
                label: hex(0x98b5d0),
                accent: hex(0x38bdf8),
                accent_hover: hex(0xa5b4fc),
                primary_text: hex(0x0f1029),
                switch_on: hex(0x6366f1),
                switch_off: hex(0x293d56),
                danger: hex(0xff92ad),
                ok: hex(0x5ee0b5),
                warn: hex(0xf5cd6c),
                indigo_soft: hex(0xa5b4fc),
                tint: hex(0xd8edff),
            },
            _ => Look {
                light,
                panel: hex(0x171717),
                header: hex(0x121212),
                nav: hex(0x111111),
                card: hex(0x1c1c1c),
                card_line: hex(0x2a2a2a),
                line: hex(0x262626),
                line2: hex(0x404040),
                line_key: hex(0x333333),
                input: hex(0x0d0d0d),
                input_line: hex(0x2f2f2f),
                surface2: hex(0x262626),
                surface3: hex(0x404040),
                surface_voice: hex(0x1a1a1d),
                ink1: hex(0xf5f5f5),
                ink2: hex(0xe5e5e5),
                ink4: hex(0xa3a3a3),
                ink5: hex(0x737373),
                label: hex(0x8f8f8f),
                accent: hex(0x818cf8),
                accent_hover: hex(0xa5b4fc),
                primary_text: hex(0x0f1029),
                switch_on: hex(0x6366f1),
                switch_off: hex(0x404040),
                danger: hex(0xfb7185),
                ok: hex(0x34d399),
                warn: hex(0xfbbf24),
                indigo_soft: hex(0xa5b4fc),
                tint: hex(0xffffff),
            },
        }
    }

    pub fn tint(&self, alpha: f32) -> Color {
        self.tint.with_alpha(alpha)
    }
}

pub(super) const fn style(size: f32, weight: u16) -> TextStyle {
    TextStyle { size, weight, mono: false }
}

pub(super) const fn style_of(size: f32) -> TextStyle {
    style(size, 400)
}

pub(super) const fn mono_of(size: f32) -> TextStyle {
    TextStyle { size, weight: 400, mono: true }
}

pub(super) fn put<A: Clone>(ui: &mut Ui<'_, A>, text: &str, rect: Rect, style: TextStyle, color: Color) {
    ui.draw_text(text, rect, &style, color, TextOpts::default());
}

pub(super) fn aligned<A: Clone>(
    ui: &mut Ui<'_, A>,
    text: &str,
    rect: Rect,
    style: TextStyle,
    color: Color,
    align: TextAlign,
) {
    ui.draw_text(text, rect, &style, color, TextOpts { align, ellipsis: true });
}

pub(super) fn wrap_lines<A: Clone>(ui: &mut Ui<'_, A>, text: &str, width: f32, st: &TextStyle) -> Vec<String> {
    if text.is_empty() {
        Vec::new()
    } else {
        wrap_plain(text, width.max(40.0), |s| ui.measure(s, st).x)
    }
}

pub(super) fn ring<A: Clone>(ui: &mut Ui<'_, A>, r: &Response, radius: f32) {
    if r.focus_visible {
        let color = ui.theme().focus_ring;
        ui.stroke(r.rect, radius, 2.0, color);
    }
}

pub(super) fn input_box<A: Clone>(ui: &mut Ui<'_, A>, k: &Look, rect: Rect) {
    ui.fill(rect, 8.0, k.input);
    ui.stroke(rect, 8.0, 1.0, k.input_line);
}

pub(super) fn button<A: Clone>(ui: &mut Ui<'_, A>, k: &Look, rect: Rect, name: &str, noop: &A) -> bool {
    button_a11y(ui, k, rect, name, name, noop)
}

pub(super) fn button_a11y<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    rect: Rect,
    caption: &str,
    a11y: &str,
    noop: &A,
) -> bool {
    let id = ui.make_id(a11y);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, a11y, noop.clone()));
    let fill = if r.hovered && r.enabled { k.surface3 } else { k.surface2 };
    ui.fill(rect, 8.0, fill);
    ui.stroke(rect, 8.0, 1.0, k.line2);
    aligned(ui, caption, rect, style(12.0, 500), k.ink1, TextAlign::Center);
    ring(ui, &r, 8.0);
    r.clicked
}

pub(super) fn primary_button<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    rect: Rect,
    caption: &str,
    a11y: &str,
    noop: &A,
) -> bool {
    let id = ui.make_id(a11y);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, a11y, noop.clone()));
    let fill = if r.hovered && r.enabled { k.accent_hover } else { k.accent };
    ui.fill(rect, 8.0, fill);
    aligned(ui, caption, rect, style(12.0, 500), k.primary_text, TextAlign::Center);
    ring(ui, &r, 8.0);
    r.clicked
}

pub(super) fn tinted_button<A: Clone>(
    ui: &mut Ui<'_, A>,
    rect: Rect,
    caption: &str,
    colors: [Color; 4],
    noop: &A,
) -> bool {
    let [fill, hover_fill, border, text] = colors;
    let id = ui.make_id(caption);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, caption, noop.clone()));
    ui.fill(rect, 8.0, if r.hovered && r.enabled { hover_fill } else { fill });
    ui.stroke(rect, 8.0, 1.0, border);
    aligned(ui, caption, rect, style(12.0, 500), text, TextAlign::Center);
    ring(ui, &r, 8.0);
    r.clicked
}

pub(super) fn toggle_switch<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    track: Rect,
    label: &str,
    on: bool,
    noop: &A,
) -> bool {
    let id = ui.make_id(label);
    let mut spec = Spec::clickable(Role::Switch, label, noop.clone());
    spec.checked = Some(on);
    let r = ui.widget(id, track, spec);
    ui.fill(track, 10.0, if on { k.switch_on } else { k.switch_off });
    let x = if on { track.right() - 18.0 } else { track.x + 2.0 };
    ui.fill(Rect::new(x, track.y + 2.0, 16.0, 16.0), 8.0, hex(0xffffff));
    ring(ui, &r, 10.0);
    r.clicked
}

pub(super) fn status_chip<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    right_x: f32,
    cy: f32,
    tone: Tone,
    text: &str,
) -> f32 {
    let st = style_of(11.0);
    let tw = ui.measure(text, &st).x.ceil();
    let w = tw + 28.0;
    let h = 22.0;
    let rect = Rect::new(right_x - w, cy - h / 2.0, w, h);
    let (dot, border, fg) = match tone {
        Tone::Ok => (
            if k.light { hex(0x047857) } else { hex(0x34d399) },
            if k.light { hex(0x047857).with_alpha(0.35) } else { hex(0x10b981).with_alpha(0.35) },
            k.ok,
        ),
        Tone::Warn => (
            if k.light { hex(0x92400e) } else { hex(0xfcd34d) },
            if k.light { hex(0x92400e).with_alpha(0.35) } else { hex(0xfbbf24).with_alpha(0.35) },
            k.warn,
        ),
        Tone::Bad => (
            if k.light { hex(0xbe123c) } else { hex(0xfb7185) },
            if k.light { hex(0xbe123c).with_alpha(0.35) } else { hex(0xf43f5e).with_alpha(0.35) },
            k.danger,
        ),
        Tone::Neutral => (hex(0x737373), k.line2, k.ink4),
    };
    ui.stroke(rect, 11.0, 1.0, border);
    ui.fill(Rect::new(rect.x + 8.0, cy - 3.0, 6.0, 6.0), 3.0, dot);
    put(ui, text, Rect::new(rect.x + 19.0, cy - 8.0, tw + 2.0, 16.0), st, fg);
    w
}

pub(super) fn provider_logo<A: Clone>(ui: &mut Ui<'_, A>, rect: Rect, letter: &str, color: u32) {
    ui.fill(rect, 8.0, hex(color));
    aligned(ui, letter, rect, style(12.0, 700), hex(0xffffff), TextAlign::Center);
}

#[derive(Clone, Copy)]
pub(super) enum Mark {
    Gear,
    Sliders,
    Sparkles,
    Mic,
    Record,
    Info,
    Zap,
    ChevronRight,
    ChevronDown,
}

pub(super) fn icon<A: Clone>(ui: &mut Ui<'_, A>, mark: Mark, c: Point, size: f32, color: Color) {
    let k = size / 16.0;
    let w = 1.35 * k;
    let at = |x: f32, y: f32| Point::new(c.x + (x - 8.0) * k, c.y + (y - 8.0) * k);
    let path = |ui: &mut Ui<'_, A>, points: &[(f32, f32)]| {
        for p in points.windows(2) {
            ui.line(at(p[0].0, p[0].1), at(p[1].0, p[1].1), w, color);
        }
    };
    match mark {
        Mark::Gear => {
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let (s, co) = a.sin_cos();
                ui.line(at(8.0 + co * 5.2, 8.0 + s * 5.2), at(8.0 + co * 7.2, 8.0 + s * 7.2), 2.4 * k, color);
            }
            ui.arc(c, 5.0 * k, 0.0, 360.0, w, color);
            ui.arc(c, 2.0 * k, 0.0, 360.0, w, color);
        }
        Mark::Sliders => {
            for (y, x) in [(3.0, 10.0), (8.0, 5.0), (13.0, 11.0)] {
                path(ui, &[(2.0, y), (14.0, y)]);
                path(ui, &[(x, y - 2.0), (x, y + 2.0)]);
            }
        }
        Mark::Sparkles => {
            path(ui, &[(7.0, 2.0), (8.5, 6.5), (13.0, 8.0), (8.5, 9.5), (7.0, 14.0), (5.5, 9.5), (1.0, 8.0)]);
            path(ui, &[(1.0, 8.0), (5.5, 6.5), (7.0, 2.0)]);
            path(ui, &[(13.0, 1.5), (13.0, 5.0)]);
            path(ui, &[(11.2, 3.2), (14.8, 3.2)]);
        }
        Mark::Mic => {
            ui.stroke(Rect::new(c.x - 2.2 * k, c.y - 7.0 * k, 4.4 * k, 9.0 * k), 2.2 * k, w, color);
            ui.arc(at(8.0, 7.5), 5.0 * k, 0.0, 180.0, w, color);
            path(ui, &[(8.0, 12.5), (8.0, 15.0)]);
        }
        Mark::Record => {
            ui.arc(c, 6.8 * k, 0.0, 360.0, w, color);
            ui.fill(Rect::new(c.x - 1.6 * k, c.y - 1.6 * k, 3.2 * k, 3.2 * k), 1.6 * k, color);
        }
        Mark::Info => {
            ui.arc(c, 6.8 * k, 0.0, 360.0, w, color);
            path(ui, &[(8.0, 7.2), (8.0, 11.2)]);
            path(ui, &[(8.0, 4.6), (8.0, 5.4)]);
        }
        Mark::Zap => {
            path(ui, &[(9.0, 1.0), (2.5, 9.2), (8.0, 9.2), (7.0, 15.0), (13.5, 6.8), (8.0, 6.8), (9.0, 1.0)]);
        }
        Mark::ChevronRight => {
            path(ui, &[(6.0, 4.0), (10.5, 8.0), (6.0, 12.0)]);
        }
        Mark::ChevronDown => {
            path(ui, &[(4.0, 6.0), (8.0, 10.5), (12.0, 6.0)]);
        }
    }
}
