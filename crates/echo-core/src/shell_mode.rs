//! The Echo working modes (`settings.shell_mode`): what each one shows and how to switch.
//! Parity with Echo 0.50 (`internal/shell/mode.go`, `app_shell.go`).

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellMode {
    /// Echo only: the Windows taskbar is left alone and there is no bar.
    Assistant,
    /// The bar replaces the taskbar; text hotkeys open the assistant window.
    AssistantBar,
    /// The bar replaces the taskbar; text hotkeys type into the pill.
    Bar,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surfaces {
    /// The Echo Bar with its pill.
    pub bar: bool,
    /// The text hotkey opens the assistant window instead of the pill.
    pub hotkey_to_chat: bool,
    /// Echo takes the Win tap and Win+S: only where it replaces the taskbar.
    pub start_keys: bool,
    /// Nothing else would be on screen after the start.
    pub chat_at_start: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    HideChat,
    OpenBar,
    CloseBar,
    ShowChat,
}

impl ShellMode {
    /// Unknown values are the safe mode, which leaves Windows alone.
    pub fn parse(value: &str) -> ShellMode {
        match value {
            "assistant_bar" => ShellMode::AssistantBar,
            "bar" => ShellMode::Bar,
            _ => ShellMode::Assistant,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ShellMode::Assistant => "assistant",
            ShellMode::AssistantBar => "assistant_bar",
            ShellMode::Bar => "bar",
        }
    }

    /// The mode to run in. A `--try` copy before setup shows the bar, which is what it is for.
    pub fn effective(s: &Settings, try_mode: bool) -> ShellMode {
        if try_mode && !s.setup_completed {
            return ShellMode::AssistantBar;
        }
        ShellMode::parse(&s.shell_mode)
    }

    pub fn surfaces(self) -> Surfaces {
        let bar = self != ShellMode::Assistant;
        // Echo 0.50 `HotkeysToChat`: only "bar only" types into the pill.
        let hotkey_to_chat = self != ShellMode::Bar;
        Surfaces { bar, hotkey_to_chat, start_keys: bar, chat_at_start: !bar }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyStep {
    HideChat,
    /// Show the chat and give it the keyboard.
    ShowChat,
    /// A focused pill input lets go of the keyboard, another one takes it.
    TogglePill,
}

/// What the text hotkey does. `chat_in_front`: the chat is visible and has the keyboard; one
/// that is covered or minimized is brought forward, not hidden.
pub fn text_hotkey(mode: ShellMode, chat_in_front: bool) -> &'static [HotkeyStep] {
    use HotkeyStep::*;
    match (mode.surfaces().hotkey_to_chat, chat_in_front) {
        (true, true) => &[HideChat],
        (true, false) => &[ShowChat],
        (false, _) => &[HideChat, TogglePill],
    }
}

/// What to do, in order, to get from one mode to another while running. The Windows taskbar is
/// not a step: it follows the mode (`taskbar_state::hiding_requested`) once these are done.
pub fn switch_steps(from: ShellMode, to: ShellMode) -> Vec<Step> {
    let (had, wants) = (from.surfaces(), to.surfaces());
    let mut steps = Vec::new();
    if from == to {
        return steps;
    }
    // "Bar only" puts the assistant window away, as Echo 0.50 did.
    if to == ShellMode::Bar {
        steps.push(Step::HideChat);
    }
    if had.bar && !wants.bar {
        steps.push(Step::CloseBar);
        if from == ShellMode::Bar {
            steps.push(Step::ShowChat);
        }
    }
    if !had.bar && wants.bar {
        steps.push(Step::OpenBar);
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    use ShellMode::{Assistant, AssistantBar, Bar};

    #[test]
    fn echo_only_has_no_bar_and_leaves_the_taskbar() {
        let s = Assistant.surfaces();
        assert!(!s.bar && !s.start_keys);
        assert!(s.hotkey_to_chat && s.chat_at_start);
    }

    #[test]
    fn only_bar_only_types_into_the_pill() {
        let (both, only) = (AssistantBar.surfaces(), Bar.surfaces());
        assert!(both.bar && both.start_keys && both.hotkey_to_chat && !both.chat_at_start);
        assert!(only.bar && only.start_keys && !only.hotkey_to_chat && !only.chat_at_start);
    }

    #[test]
    fn the_text_hotkey_toggles_the_chat_or_the_pill() {
        use HotkeyStep::*;
        for mode in [Assistant, AssistantBar] {
            assert_eq!(text_hotkey(mode, true), [HideChat]);
            assert_eq!(text_hotkey(mode, false), [ShowChat]);
        }
        for front in [false, true] {
            assert_eq!(text_hotkey(Bar, front), [HideChat, TogglePill]);
        }
    }

    #[test]
    fn switching_steps() {
        use Step::*;
        assert_eq!(switch_steps(Assistant, AssistantBar), [OpenBar]);
        assert_eq!(switch_steps(Assistant, Bar), [HideChat, OpenBar]);
        assert_eq!(switch_steps(AssistantBar, Assistant), [CloseBar]);
        assert_eq!(switch_steps(Bar, Assistant), [CloseBar, ShowChat]);
        assert_eq!(switch_steps(AssistantBar, Bar), [HideChat]);
        assert_eq!(switch_steps(Bar, AssistantBar), []);
        assert_eq!(switch_steps(Bar, Bar), []);
    }

    #[test]
    fn values_round_trip_and_the_default_is_echo_only() {
        for m in [Assistant, AssistantBar, Bar] {
            assert_eq!(ShellMode::parse(m.as_str()), m);
        }
        assert_eq!(ShellMode::parse("future"), Assistant);
        assert_eq!(ShellMode::parse(&Settings::default().shell_mode), Assistant);
    }

    #[test]
    fn a_try_copy_shows_the_bar_before_setup() {
        let mut s = Settings::default();
        assert_eq!(ShellMode::effective(&s, true), AssistantBar);
        assert_eq!(ShellMode::effective(&s, false), Assistant);
        s.setup_completed = true;
        assert_eq!(ShellMode::effective(&s, true), Assistant);
    }
}
