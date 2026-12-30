//! Where the bar goes: the saved layout, with environment overrides for trying things out.

use echo_core::bar_mode::BarMode;
use echo_core::screen_side::{snap_length, Align, Dock};
use echo_core::settings::BarLayout;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarConfig {
    pub dock: Dock,
    pub length_pct: u32,
    pub align: Align,
    pub mode: BarMode,
    /// Register an app bar: it reserves the strip and reports fullscreen programs.
    /// `--try` does not, so it moves nobody's windows.
    pub register: bool,
}

impl BarConfig {
    /// `ECHO_BAR_DOCK`, `ECHO_BAR_LENGTH` (30..100), `ECHO_BAR_ALIGN` and `ECHO_BAR_AUTOHIDE=1`
    /// override the layout.
    pub fn new(layout: &BarLayout, try_mode: bool, env: impl Fn(&str) -> Option<String>) -> BarConfig {
        let dock = match env("ECHO_BAR_DOCK").as_deref().unwrap_or(&layout.dock) {
            "top" => Dock::Top,
            "left" => Dock::Left,
            "right" => Dock::Right,
            _ => Dock::Bottom,
        };
        let align = match env("ECHO_BAR_ALIGN").as_deref().unwrap_or(&layout.align) {
            "start" => Align::Start,
            "end" => Align::End,
            _ => Align::Center,
        };
        let length = env("ECHO_BAR_LENGTH").and_then(|v| v.parse().ok()).unwrap_or(layout.length * 100.0);
        let mode = if env("ECHO_BAR_AUTOHIDE").is_some_and(|v| v == "1") {
            BarMode::AutoHide
        } else {
            BarMode::parse(&layout.mode)
        };
        BarConfig { dock, length_pct: snap_length(length), align, mode, register: !try_mode }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_the_default_and_env_wins() {
        let layout = BarLayout { dock: "left".into(), length: 0.74, ..BarLayout::default() };
        let c = BarConfig::new(&layout, false, |_| None);
        assert_eq!((c.dock, c.length_pct, c.align, c.mode), (Dock::Left, 75, Align::Center, BarMode::Reserve));
        assert!(c.register);
        let c = BarConfig::new(&layout, false, |n| match n {
            "ECHO_BAR_DOCK" => Some("top".into()),
            "ECHO_BAR_LENGTH" => Some("40".into()),
            "ECHO_BAR_ALIGN" => Some("end".into()),
            _ => None,
        });
        assert_eq!((c.dock, c.length_pct, c.align), (Dock::Top, 40, Align::End));
    }

    #[test]
    fn saved_mode_is_used_and_try_registers_nothing() {
        let layout = BarLayout { mode: "autohide".into(), ..BarLayout::default() };
        assert_eq!(BarConfig::new(&layout, false, |_| None).mode, BarMode::AutoHide);
        assert!(!BarConfig::new(&layout, true, |_| None).register);
        let hide = |n: &str| (n == "ECHO_BAR_AUTOHIDE").then(|| "1".to_string());
        assert_eq!(BarConfig::new(&BarLayout::default(), false, hide).mode, BarMode::AutoHide);
    }
}
