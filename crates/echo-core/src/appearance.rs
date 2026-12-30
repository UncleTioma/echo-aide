//! How Echo reacts to the Windows look settings. The host reads them, this decides.

/// The system colours of a high contrast scheme, `0xRRGGBB`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemColors {
    pub window: u32,
    pub window_text: u32,
    pub highlight: u32,
    pub highlight_text: u32,
    pub button_face: u32,
    pub button_text: u32,
    pub gray_text: u32,
}

/// What Windows asks of us. Transparency is read by the graphics layer itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemLook {
    /// "Animation effects".
    pub animations: bool,
    /// `Some` while high contrast is on.
    pub high_contrast: Option<SystemColors>,
}

impl Default for SystemLook {
    fn default() -> Self {
        SystemLook { animations: true, high_contrast: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    Dark,
    Light,
    Midnight,
    HighContrast(SystemColors),
}

/// High contrast beats the theme the user picked.
pub fn theme_choice(setting: &str, look: &SystemLook) -> ThemeChoice {
    match (look.high_contrast, setting) {
        (Some(colors), _) => ThemeChoice::HighContrast(colors),
        (None, "light") => ThemeChoice::Light,
        (None, "midnight") => ThemeChoice::Midnight,
        (None, _) => ThemeChoice::Dark,
    }
}

/// A `COLORREF` (`0x00BBGGRR`) as `0xRRGGBB`.
pub fn rgb_from_colorref(c: u32) -> u32 {
    ((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HC: SystemColors = SystemColors {
        window: 0,
        window_text: 0xffffff,
        highlight: 0x1aebff,
        highlight_text: 0,
        button_face: 0,
        button_text: 0xffffff,
        gray_text: 0x3ff23f,
    };

    #[test]
    fn high_contrast_overrides_the_chosen_theme() {
        let mut look = SystemLook::default();
        assert_eq!(theme_choice("light", &look), ThemeChoice::Light);
        assert_eq!(theme_choice("midnight", &look), ThemeChoice::Midnight);
        assert_eq!(theme_choice("wallpaper", &look), ThemeChoice::Dark);
        look.high_contrast = Some(HC);
        for setting in ["light", "midnight", "dark"] {
            assert_eq!(theme_choice(setting, &look), ThemeChoice::HighContrast(HC));
        }
    }

    #[test]
    fn colorref_is_swapped_to_rgb() {
        assert_eq!(rgb_from_colorref(0x00332211), 0x112233);
    }
}
