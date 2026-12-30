//! Echo theme tokens: Dark, Light, Midnight, Follow Windows, high contrast.
//!
//! Values are ported from the web Echo (`theme/tokens.css` and `bar/bar.css`); the CSS variable is named next to
//! each token. Controls read only tokens, never colour literals.

use crate::canvas::TextStyle;
use crate::geom::Color;

/// Windows 11 UI face; `echo-gfx` falls back to Segoe UI when it is missing.
pub const FONT_FAMILY: &str = "Segoe UI Variable Text";
pub const ICON_FAMILY: &str = "Segoe Fluent Icons";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeKind {
    Dark,
    Light,
    Midnight,
    HighContrast,
}

/// Colours of one control in one state.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub fill: Color,
    pub border: Color,
    pub text: Color,
}

impl Look {
    pub const fn new(fill: Color, border: Color, text: Color) -> Look {
        Look { fill, border, text }
    }
}

/// One `Look` per control state, so no control invents its own hover or disabled colour.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ControlStyle {
    pub rest: Look,
    pub hover: Look,
    pub pressed: Look,
    pub disabled: Look,
    pub focused: Look,
}

impl ControlStyle {
    pub fn look(&self, enabled: bool, pressed: bool, hovered: bool, focus_visible: bool) -> Look {
        if !enabled {
            self.disabled
        } else if pressed {
            self.pressed
        } else if hovered {
            self.hover
        } else if focus_visible {
            self.focused
        } else {
            self.rest
        }
    }
}

/// Drop shadow under a glass surface (CSS `0 dy blur color`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shadow {
    pub dy: f32,
    pub blur: f32,
    pub color: Color,
}

/// System colours used when Windows high contrast is on (`GetSysColor`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct HighContrast {
    pub window: Color,
    pub window_text: Color,
    pub highlight: Color,
    pub highlight_text: Color,
    pub button_face: Color,
    pub button_text: Color,
    pub gray_text: Color,
}

impl HighContrast {
    /// The "Night sky"-like black scheme, for renders and as a fallback when the host cannot read the system.
    pub fn black() -> HighContrast {
        HighContrast {
            window: rgb(0x000000),
            window_text: rgb(0xffffff),
            highlight: rgb(0x1aebff),
            highlight_text: rgb(0x000000),
            button_face: rgb(0x000000),
            button_text: rgb(0xffffff),
            gray_text: rgb(0x3ff23f),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub kind: ThemeKind,
    // ---- surfaces ----
    pub bg: Color,
    pub bar_bg: Color,
    pub surface: Color,
    pub surface_hover: Color,
    pub surface_pressed: Color,
    pub card: Color,
    pub card_line: Color,
    pub popup_bg: Color,
    pub popup_solid: Color,
    pub widget_bg: Color,
    pub input_bg: Color,
    pub selected: Color,
    pub scrim: Color,
    // ---- tints (translucent fills over glass) ----
    pub fill: Color,
    pub fill_hover: Color,
    pub hover: Color,
    pub track: Color,
    pub scroll_thumb: Color,
    pub scroll_thumb_hover: Color,
    // ---- lines ----
    pub border: Color,
    pub line: Color,
    pub divider: Color,
    pub input_line: Color,
    // ---- text ----
    pub text: Color,
    pub text_dim: Color,
    pub text_faint: Color,
    pub text_strong: Color,
    pub icon: Color,
    pub selection: Color,
    // ---- accent ----
    pub accent: Color,
    pub accent_hover: Color,
    pub accent_pressed: Color,
    pub on_accent: Color,
    pub accent_bg: Color,
    pub accent_line: Color,
    pub accent_line_strong: Color,
    pub switch_on: Color,
    pub switch_off: Color,
    pub knob: Color,
    pub focus_ring: Color,
    // ---- status ----
    pub danger: Color,
    pub danger_bg: Color,
    pub ok: Color,
    pub warn: Color,
    pub info: Color,

    // ---- control states ----
    pub primary: ControlStyle,
    pub secondary: ControlStyle,
    pub subtle: ControlStyle,
    pub field: ControlStyle,

    pub disabled_alpha: f32,
    /// High contrast greys disabled text instead of fading it.
    pub disabled_text: Option<Color>,

    // ---- elevation ----
    pub shadow_popup: Shadow,
    pub shadow_strong: Shadow,
    pub shadow_tooltip: Shadow,

    // ---- shape and spacing ----
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
    pub radius_widget: f32,
    pub radius_card: f32,
    pub radius_popup: f32,
    pub space_xs: f32,
    pub space_sm: f32,
    pub space_md: f32,
    pub space_lg: f32,
    pub control_h: f32,
    pub row_h: f32,
    pub pad_x: f32,

    // ---- type scale ----
    pub font_badge: TextStyle,
    pub font_tiny: TextStyle,
    pub font_caption: TextStyle,
    pub font_label: TextStyle,
    pub font_body: TextStyle,
    pub font_strong: TextStyle,
    pub font_subtitle: TextStyle,
    pub font_title: TextStyle,
    pub font_headline: TextStyle,
    pub font_icon_size: f32,
}

fn rgb(v: u32) -> Color {
    Color::hex(v, 1.0)
}

/// `0xRRGGBBAA`, the CSS form used by `bar.css`.
fn rgba(v: u32) -> Color {
    Color::hex(v >> 8, (v & 0xff) as f32 / 255.0)
}

/// The colours that differ between the ordinary themes; everything else is derived.
struct Palette {
    kind: ThemeKind,
    surface0: u32,
    surface1: u32,
    surface2: u32,
    surface3: u32,
    card: u32,
    card_line: u32,
    input: u32,
    input_line: u32,
    line2: u32,
    bar_bg: u32,
    popup_bg: u32,
    popup_solid: u32,
    widget_bg: u32,
    ink: u32,
    ink2: u32,
    ink3: u32,
    ink_strong: u32,
    icon: u32,
    accent: u32,
    accent_hover: u32,
    accent_pressed: u32,
    on_accent: u32,
    danger: u32,
    ok: u32,
    warn: u32,
    info: u32,
    line: u32,
    divider: u32,
    fill: u32,
    fill_hover: u32,
    hover: u32,
    track: u32,
    scroll: u32,
    scrim: u32,
    shadow: (f32, f32, u32),
    shadow_strong: (f32, f32, u32),
}

impl Theme {
    pub fn dark() -> Theme {
        Theme::build(Palette {
            kind: ThemeKind::Dark,
            surface0: 0x121214,
            surface1: 0x171717,
            surface2: 0x262626,
            surface3: 0x404040,
            card: 0x1c1c1c,
            card_line: 0x2a2a2a,
            input: 0x0d0d0d,
            input_line: 0x2f2f2f,
            line2: 0x404040,
            bar_bg: 0x121214,
            popup_bg: 0x18181bea,
            popup_solid: 0x18181b,
            widget_bg: 0x27272a99,
            ink: 0xe6e8f6,
            ink2: 0xa3a8c3,
            ink3: 0x737373,
            ink_strong: 0xffffff,
            icon: 0xa5b4fc,
            accent: 0x818cf8,
            accent_hover: 0xa5b4fc,
            accent_pressed: 0x6366f1,
            on_accent: 0x0f1029,
            danger: 0xfb7185,
            ok: 0x34d399,
            warn: 0xfbbf24,
            info: 0x60a5fa,
            line: 0xffffff14,
            divider: 0xffffff33,
            fill: 0xffffff0d,
            fill_hover: 0xffffff14,
            hover: 0xffffff1a,
            track: 0xffffff25,
            scroll: 0xffffff,
            scrim: 0x00000099,
            shadow: (8.0, 28.0, 0x00000088),
            shadow_strong: (8.0, 28.0, 0x0000008c),
        })
    }

    pub fn light() -> Theme {
        Theme::build(Palette {
            kind: ThemeKind::Light,
            surface0: 0xf6f6f4,
            surface1: 0xf0f0ed,
            surface2: 0xe5e5e1,
            surface3: 0xd4d4cf,
            card: 0xffffff,
            card_line: 0xddddd7,
            input: 0xffffff,
            input_line: 0xb8b8b0,
            line2: 0xbfbfb8,
            bar_bg: 0xf6f6f4,
            popup_bg: 0xffffffff,
            popup_solid: 0xffffff,
            widget_bg: 0xe9e9e6ff,
            ink: 0x242428,
            ink2: 0x60605c,
            ink3: 0x6a6a65,
            ink_strong: 0x18181b,
            icon: 0x4f46e5,
            accent: 0x4f46e5,
            accent_hover: 0x4338ca,
            accent_pressed: 0x3730a3,
            on_accent: 0xffffff,
            danger: 0xbe123c,
            ok: 0x047857,
            warn: 0x92400e,
            info: 0x1d4ed8,
            line: 0x18181b26,
            divider: 0x18181b26,
            fill: 0x18181b0a,
            fill_hover: 0x18181b10,
            hover: 0x18181b14,
            track: 0x18181b26,
            scroll: 0x18181b,
            scrim: 0x00000066,
            shadow: (6.0, 22.0, 0x18181b14),
            shadow_strong: (8.0, 26.0, 0x18181b20),
        })
    }

    pub fn midnight() -> Theme {
        Theme::build(Palette {
            kind: ThemeKind::Midnight,
            surface0: 0x0b1220,
            surface1: 0x101c2e,
            surface2: 0x19283e,
            surface3: 0x293d56,
            card: 0x132035,
            card_line: 0x293f59,
            input: 0x080f1d,
            input_line: 0x35506b,
            line2: 0x324d69,
            bar_bg: 0x0b1220,
            popup_bg: 0x101c2eff,
            popup_solid: 0x101c2e,
            widget_bg: 0x19283eff,
            ink: 0xe4f1fc,
            ink2: 0x98b5d0,
            ink3: 0x7893af,
            ink_strong: 0xf2f8ff,
            icon: 0x38bdf8,
            accent: 0x38bdf8,
            accent_hover: 0x7dd3fc,
            accent_pressed: 0x0ea5e9,
            on_accent: 0x0f1029,
            danger: 0xff92ad,
            ok: 0x5ee0b5,
            warn: 0xf5cd6c,
            info: 0x78baff,
            line: 0x8fcaff26,
            divider: 0x8fcaff26,
            fill: 0x8fcaff0d,
            fill_hover: 0x8fcaff18,
            hover: 0x8fcaff20,
            track: 0x8fcaff26,
            scroll: 0xb8d0e5,
            scrim: 0x00000099,
            shadow: (8.0, 28.0, 0x00000088),
            shadow_strong: (8.0, 28.0, 0x0000008c),
        })
    }

    /// Echo's "follow Windows" picks Dark or Light; `accent` is the Windows accent colour, `None` keeps Echo's.
    pub fn follow_windows(is_dark: bool, accent: Option<Color>) -> Theme {
        let t = if is_dark { Theme::dark() } else { Theme::light() };
        match accent {
            Some(a) => t.with_accent(a),
            None => t,
        }
    }

    /// Replaces every accent-derived token. Ignored in high contrast, where Windows owns the colours.
    pub fn with_accent(mut self, accent: Color) -> Theme {
        if self.kind == ThemeKind::HighContrast {
            return self;
        }
        let a = accent.with_alpha(1.0);
        let white = rgb(0xffffff);
        let black = rgb(0x000000);
        // A system accent can be very dark or very light; push it until it reads on the theme's surfaces.
        let dark = self.kind != ThemeKind::Light;
        let mut readable = a;
        for _ in 0..8 {
            if contrast(readable, self.bg) >= 3.0 {
                break;
            }
            readable = mix(readable, if dark { white } else { black }, 0.15);
        }
        let toward = if dark { white } else { black };
        self.accent = readable;
        self.accent_hover = mix(readable, toward, 0.2);
        self.accent_pressed = mix(readable, if dark { black } else { white }, 0.15);
        self.on_accent =
            if contrast(readable, white) >= contrast(readable, rgb(0x0f1029)) { white } else { rgb(0x0f1029) };
        self.icon = if dark { mix(readable, white, 0.25) } else { readable };
        self.switch_on = a;
        self.focus_ring = self.icon;
        self.derive_accent();
        self.derive_styles();
        self
    }

    pub fn high_contrast(c: HighContrast) -> Theme {
        let none = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let mut t = Theme::dark();
        t.kind = ThemeKind::HighContrast;
        for bg in [&mut t.bg, &mut t.bar_bg, &mut t.card, &mut t.popup_bg, &mut t.popup_solid] {
            *bg = c.window;
        }
        t.input_bg = c.window;
        t.widget_bg = c.button_face;
        t.surface = c.button_face;
        t.surface_hover = c.button_face;
        t.surface_pressed = c.button_face;
        t.scrim = c.window.with_alpha(0.8);
        t.fill = none;
        t.fill_hover = none;
        t.hover = none;
        t.track = c.window_text.with_alpha(0.4);
        t.scroll_thumb = c.button_text;
        t.scroll_thumb_hover = c.highlight;
        for line in [&mut t.border, &mut t.line, &mut t.divider, &mut t.input_line, &mut t.card_line] {
            *line = c.window_text;
        }
        for ink in [&mut t.text, &mut t.text_dim, &mut t.text_faint, &mut t.text_strong] {
            *ink = c.window_text;
        }
        t.icon = c.window_text;
        t.selected = c.highlight;
        t.selection = c.highlight;
        t.accent = c.highlight;
        t.accent_hover = c.highlight;
        t.accent_pressed = c.highlight;
        t.on_accent = c.highlight_text;
        t.accent_bg = c.highlight;
        t.accent_line = c.highlight;
        t.accent_line_strong = c.highlight;
        t.switch_on = c.highlight;
        t.switch_off = c.button_face;
        t.knob = c.button_text;
        t.focus_ring = c.highlight;
        t.danger = c.window_text;
        t.danger_bg = none;
        t.ok = c.window_text;
        t.warn = c.window_text;
        t.info = c.window_text;
        t.disabled_alpha = 1.0;
        t.disabled_text = Some(c.gray_text);
        let flat = Shadow { dy: 0.0, blur: 0.0, color: none };
        t.shadow_popup = flat;
        t.shadow_strong = flat;
        t.shadow_tooltip = flat;
        let rest = Look::new(c.button_face, c.button_text, c.button_text);
        let hot = Look::new(c.highlight, c.highlight, c.highlight_text);
        let off = Look::new(c.button_face, c.gray_text, c.gray_text);
        let focused = Look::new(c.button_face, c.highlight, c.button_text);
        t.secondary = ControlStyle { rest, hover: hot, pressed: hot, disabled: off, focused };
        t.primary = ControlStyle { rest: hot, hover: hot, pressed: rest, disabled: off, focused: hot };
        t.subtle = ControlStyle {
            rest: Look::new(none, none, c.button_text),
            hover: hot,
            pressed: hot,
            disabled: Look::new(none, none, c.gray_text),
            focused: Look::new(none, c.highlight, c.button_text),
        };
        t.field = ControlStyle {
            rest: Look::new(c.window, c.window_text, c.window_text),
            hover: Look::new(c.window, c.highlight, c.window_text),
            pressed: Look::new(c.window, c.highlight, c.window_text),
            disabled: Look::new(c.window, c.gray_text, c.gray_text),
            focused: Look::new(c.window, c.highlight, c.window_text),
        };
        t
    }

    fn derive_accent(&mut self) {
        let (light, a) = (self.kind == ThemeKind::Light, self.accent);
        // `--bar-accent-bg` is #..29 in Dark and #..14 in Light/Midnight.
        let bg = if self.kind == ThemeKind::Dark { 0x29 } else { 0x14 };
        self.accent_bg = a.with_alpha(bg as f32 / 255.0);
        self.accent_line = a.with_alpha(0x4d as f32 / 255.0);
        self.accent_line_strong = a.with_alpha(0x80 as f32 / 255.0);
        self.selected = self.accent_bg;
        self.selection = a.with_alpha(if light { 0.25 } else { 0.35 });
    }

    fn derive_styles(&mut self) {
        let none = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let k = self.disabled_alpha;
        let off = |l: Look| Look::new(l.fill.mul_alpha(k), l.border.mul_alpha(k), l.text.mul_alpha(k));
        let ring = self.focus_ring;
        let style = |rest: Look, hover: Look, pressed: Look| ControlStyle {
            rest,
            hover,
            pressed,
            disabled: off(rest),
            focused: Look { border: ring, ..rest },
        };
        let t = self.text_strong;
        self.primary = style(
            Look::new(self.accent, none, self.on_accent),
            Look::new(self.accent_hover, none, self.on_accent),
            Look::new(self.accent_pressed, none, self.on_accent),
        );
        self.secondary = style(
            Look::new(self.surface, self.border, self.text),
            Look::new(self.surface_hover, self.border, self.text),
            Look::new(self.surface_pressed, self.border, self.text),
        );
        self.subtle =
            style(Look::new(none, none, self.text), Look::new(self.hover, none, t), Look::new(self.fill, none, t));
        self.field = style(
            Look::new(self.input_bg, self.input_line, self.text),
            Look::new(self.input_bg, self.border, self.text),
            Look::new(self.input_bg, self.accent, self.text),
        );
        // The web inputs mark focus with an accent border, also after a mouse click.
        self.field.focused = Look::new(self.input_bg, self.accent, self.text);
    }

    fn build(p: Palette) -> Theme {
        let z = Color::rgba(0.0, 0.0, 0.0, 0.0);
        let dummy = Look::new(z, z, z);
        let dummy = ControlStyle { rest: dummy, hover: dummy, pressed: dummy, disabled: dummy, focused: dummy };
        let shadow = |s: (f32, f32, u32)| Shadow { dy: s.0, blur: s.1, color: rgba(s.2) };
        let mut t = Theme {
            kind: p.kind,
            bg: rgb(p.surface0),
            bar_bg: rgb(p.bar_bg),
            surface: rgb(p.surface2),
            surface_hover: rgb(p.surface3),
            surface_pressed: rgb(p.surface1),
            card: rgb(p.card),
            card_line: rgb(p.card_line),
            popup_bg: rgba(p.popup_bg),
            popup_solid: rgb(p.popup_solid),
            widget_bg: rgba(p.widget_bg),
            input_bg: rgb(p.input),
            selected: z,
            scrim: rgba(p.scrim),
            fill: rgba(p.fill),
            fill_hover: rgba(p.fill_hover),
            hover: rgba(p.hover),
            track: rgba(p.track),
            scroll_thumb: Color::hex(p.scroll, 0.18),
            scroll_thumb_hover: Color::hex(p.scroll, 0.35),
            border: rgb(p.line2),
            line: rgba(p.line),
            divider: rgba(p.divider),
            input_line: rgb(p.input_line),
            text: rgb(p.ink),
            text_dim: rgb(p.ink2),
            text_faint: rgb(p.ink3),
            text_strong: rgb(p.ink_strong),
            icon: rgb(p.icon),
            selection: z,
            accent: rgb(p.accent),
            accent_hover: rgb(p.accent_hover),
            accent_pressed: rgb(p.accent_pressed),
            on_accent: rgb(p.on_accent),
            accent_bg: z,
            accent_line: z,
            accent_line_strong: z,
            // `peer-checked:bg-indigo-500` is not themed in the web app.
            switch_on: rgb(0x6366f1),
            switch_off: rgb(p.surface3),
            knob: rgb(0xffffff),
            focus_ring: rgb(p.icon),
            danger: rgb(p.danger),
            danger_bg: Color::hex(p.danger, 0x1a as f32 / 255.0),
            ok: rgb(p.ok),
            warn: rgb(p.warn),
            info: rgb(p.info),
            primary: dummy,
            secondary: dummy,
            subtle: dummy,
            field: dummy,
            disabled_alpha: 0.6,
            disabled_text: None,
            shadow_popup: shadow(p.shadow),
            shadow_strong: shadow(p.shadow_strong),
            shadow_tooltip: Shadow { dy: 4.0, blur: 12.0, color: rgba(p.shadow.2) },
            radius_sm: 6.0,
            radius_md: 8.0,
            radius_lg: 12.0,
            radius_widget: 10.0,
            radius_card: 14.0,
            radius_popup: 18.0,
            space_xs: 4.0,
            space_sm: 8.0,
            space_md: 12.0,
            space_lg: 16.0,
            control_h: 32.0,
            row_h: 36.0,
            pad_x: 12.0,
            font_badge: TextStyle::new(10.0, 600),
            font_tiny: TextStyle::new(11.0, 400),
            font_caption: TextStyle::new(12.0, 400),
            font_label: TextStyle::new(12.0, 500),
            font_body: TextStyle::new(13.0, 400),
            font_strong: TextStyle::new(13.0, 600),
            font_subtitle: TextStyle::new(14.0, 600),
            font_title: TextStyle::new(15.0, 600),
            font_headline: TextStyle::new(18.0, 600),
            font_icon_size: 16.0,
        };
        t.derive_accent();
        t.derive_styles();
        t
    }
}

fn mix(a: Color, b: Color, k: f32) -> Color {
    let l = |x: f32, y: f32| x + (y - x) * k;
    Color::rgba(l(a.r, b.r), l(a.g, b.g), l(a.b, b.b), l(a.a, b.a))
}

/// WCAG contrast ratio of two opaque colours.
pub fn contrast(a: Color, b: Color) -> f32 {
    let lum = |c: Color| {
        let f = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> [Theme; 3] {
        [Theme::dark(), Theme::light(), Theme::midnight()]
    }

    #[test]
    fn echo_palette_is_kept() {
        assert_eq!(Theme::dark().bg, rgb(0x121214));
        assert_eq!(Theme::dark().accent, rgb(0x818cf8));
        assert_eq!(Theme::light().bar_bg, rgb(0xf6f6f4));
        assert_eq!(Theme::midnight().accent, rgb(0x38bdf8));
        assert_eq!(Theme::dark().popup_bg, rgba(0x18181bea));
        assert_eq!(Theme::light().popup_bg, rgb(0xffffff));
    }

    #[test]
    fn text_and_buttons_are_readable() {
        for t in all() {
            assert!(contrast(t.text, t.bg) >= 4.5, "{:?}", t.kind);
            assert!(contrast(t.text_dim, t.bg) >= 4.5, "{:?}", t.kind);
            assert!(contrast(t.on_accent, t.accent) >= 4.5, "{:?}", t.kind);
        }
    }

    #[test]
    fn every_state_differs_from_rest() {
        for t in all().into_iter().chain([Theme::high_contrast(HighContrast::black())]) {
            for s in [t.primary, t.secondary, t.subtle, t.field] {
                assert_ne!(s.disabled, s.rest, "{:?}", t.kind);
                assert_ne!(s.focused.border.a, 0.0);
            }
            assert_ne!(t.secondary.hover, t.secondary.rest);
            assert_ne!(t.secondary.pressed, t.secondary.rest);
        }
    }

    #[test]
    fn follow_windows_picks_scheme_and_accent() {
        assert_eq!(Theme::follow_windows(true, None).kind, ThemeKind::Dark);
        assert_eq!(Theme::follow_windows(false, None).accent, Theme::light().accent);
        // Windows default blue, and a navy that must be lifted on dark.
        for hex in [0x0078d4, 0x00004b, 0xffee00] {
            for dark in [true, false] {
                let t = Theme::follow_windows(dark, Some(rgb(hex)));
                assert!(contrast(t.accent, t.bg) >= 3.0, "{hex:x} dark={dark}");
                assert!(contrast(t.on_accent, t.accent) >= 3.0, "{hex:x} dark={dark}");
                assert_eq!(t.primary.rest.fill, t.accent);
            }
        }
    }

    #[test]
    fn high_contrast_ignores_accent() {
        let t = Theme::high_contrast(HighContrast::black()).with_accent(rgb(0xff0000));
        assert_eq!(t.accent, HighContrast::black().highlight);
        assert_eq!(t.disabled_alpha, 1.0);
    }
}
