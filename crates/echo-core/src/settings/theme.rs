//! Theme metadata without environment or Windows access.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeInfo {
    pub id: &'static str,
    pub scheme: &'static str,
    pub backdrop: &'static str,
    pub experimental: bool,
}

pub const THEMES: [ThemeInfo; 4] = [
    ThemeInfo { id: "dark", scheme: "dark", backdrop: "none", experimental: false },
    ThemeInfo { id: "light", scheme: "light", backdrop: "none", experimental: false },
    ThemeInfo { id: "midnight", scheme: "dark", backdrop: "none", experimental: false },
    ThemeInfo { id: "glass", scheme: "dark", backdrop: "wallpaper", experimental: true },
];

pub fn theme_by_id(id: &str) -> Option<&'static ThemeInfo> {
    THEMES.iter().find(|theme| theme.id == id)
}

pub fn available_themes(experimental: bool) -> impl Iterator<Item = &'static ThemeInfo> {
    THEMES.iter().filter(move |theme| !theme.experimental || experimental)
}

pub fn theme_for_windows(dark: bool) -> &'static str {
    if dark {
        "dark"
    } else {
        "light"
    }
}
