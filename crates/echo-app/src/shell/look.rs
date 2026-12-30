//! Theme and glass style for the current system look.

use echo_core::appearance::{SystemColors, ThemeChoice};
use echo_gfx::GlassStyle;
use echo_ui::{Color, HighContrast, Theme, ThemeKind};

pub fn theme(choice: ThemeChoice) -> Theme {
    match choice {
        ThemeChoice::Dark => Theme::dark(),
        ThemeChoice::Light => Theme::light(),
        ThemeChoice::Midnight => Theme::midnight(),
        ThemeChoice::HighContrast(c) => Theme::high_contrast(high_contrast(c)),
    }
}

fn high_contrast(c: SystemColors) -> HighContrast {
    let rgb = |v| Color::hex(v, 1.0);
    HighContrast {
        window: rgb(c.window),
        window_text: rgb(c.window_text),
        highlight: rgb(c.highlight),
        highlight_text: rgb(c.highlight_text),
        button_face: rgb(c.button_face),
        button_text: rgb(c.button_text),
        gray_text: rgb(c.gray_text),
    }
}

/// Glass under `theme`; `tint_alpha` is how much of the bar colour covers the backdrop.
/// The solid fill (transparency off, high contrast) is the theme's opaque popup colour.
pub fn glass_style(theme: &Theme, tint_alpha: f32) -> GlassStyle {
    let color = |c: Color| echo_gfx::Color::rgba(c.r, c.g, c.b, c.a);
    let mut style = GlassStyle {
        tint: color(theme.bar_bg).with_alpha(tint_alpha),
        solid: color(theme.popup_solid),
        // The old bar's `--bar-line`, much fainter than `border`.
        rim_top: color(theme.line),
        rim_bottom: color(theme.line),
        ..Default::default()
    };
    if theme.kind == ThemeKind::HighContrast {
        style.shadow = style.shadow.with_alpha(0.0);
    }
    style
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rim_is_the_old_bar_line() {
        for (theme, rgb, alpha) in
            [(Theme::dark(), 0xffffff, 0x14), (Theme::light(), 0x18181b, 0x26), (Theme::midnight(), 0x8fcaff, 0x26)]
        {
            let c = Color::hex(rgb, f32::from(alpha as u8) / 255.0);
            let old = echo_gfx::Color::rgba(c.r, c.g, c.b, c.a);
            let style = glass_style(&theme, 1.0);
            assert_eq!((style.rim_top, style.rim_bottom), (old, old));
        }
    }

    #[test]
    fn high_contrast_uses_system_colours_and_casts_no_shadow() {
        let colors = SystemColors {
            window: 0x102030,
            window_text: 0xffffff,
            highlight: 0x1aebff,
            highlight_text: 0,
            button_face: 0,
            button_text: 0xffffff,
            gray_text: 0x3ff23f,
        };
        let t = theme(ThemeChoice::HighContrast(colors));
        assert_eq!(t.bg, Color::hex(0x102030, 1.0));
        let style = glass_style(&t, 0.55);
        assert_eq!(style.solid.a, 1.0);
        assert_eq!(style.shadow.a, 0.0);
        assert!(glass_style(&Theme::dark(), 0.55).shadow.a > 0.0);
    }
}
