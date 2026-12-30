//! "Claude limits" in Settings, AI: Echo in Claude Code's status line, put there and taken away
//! only by this button.

use std::path::PathBuf;

use echo_core::{
    claude_status::{self as status, Limits, Refusal},
    i18n::tr,
};
use echo_platform::claude_status as platform;
use echo_ui::{Point, Rect, Ui};

use super::super::settings_look::{button, primary_button, put, status_chip, style, style_of, wrap_lines, Look, Tone};
use super::sections::{draw_group, RowSpec, PAD_X};
use super::{Effect, SettingsPage};

/// Where the group begins on the page when no card is open, less what is left in sight above it.
const PLACE: f32 = 440.0;

#[derive(Default)]
pub struct ClaudeLimits {
    /// Claude Code's settings folder; `None` in renders and tests.
    pub config: Option<PathBuf>,
    pub connected: bool,
    /// Claude Code has told nothing yet.
    pub waiting: bool,
    /// Why the button did nothing.
    pub problem: &'static str,
}

fn problem(refusal: &Refusal) -> &'static str {
    match refusal {
        Refusal::NoClaudeCode => tr("Claude Code was not found on this PC."),
        Refusal::BadSettings => tr("Claude Code's settings.json could not be read, so nothing was changed."),
        Refusal::Io(_) => tr("Claude Code's settings.json could not be changed."),
    }
}

impl SettingsPage {
    /// Opens the page where the button is.
    pub fn show_claude_limits(&mut self) {
        self.section = echo_core::settings_form::Section::Ai;
        self.scroll = PLACE;
    }

    pub(super) fn look_at_claude_limits(&mut self) {
        let Some(data) = &self.dir else { return };
        if let Some(config) = &self.claude_limits.config {
            self.claude_limits.connected = status::is_connected(config);
            self.claude_limits.waiting = Limits::load(data).is_none();
        }
    }

    pub(in crate::shell) fn switch_claude_limits(&mut self) {
        let Some(data) = self.dir.clone() else { return };
        let done = match (&self.claude_limits.config, self.claude_limits.connected) {
            (None, _) => Err(Refusal::NoClaudeCode),
            (Some(config), true) => status::disconnect(config, &data),
            (Some(config), false) => match platform::command() {
                Some(command) => status::connect(config, &data, &command),
                None => Err(Refusal::NoClaudeCode),
            },
        };
        self.claude_limits.problem = match &done {
            Ok(()) => "",
            Err(refusal) => {
                echo_platform::warn!("claude limits: {refusal:?}");
                problem(refusal)
            }
        };
        self.look_at_claude_limits();
        self.effects.push(Effect::ClaudeLimits);
    }

    pub(super) fn draw_claude_limits<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        noop: &A,
    ) {
        let on = self.claude_limits.connected;
        let label = if on { tr("Disconnect") } else { tr("Connect") };
        let width = (ui.measure(label, &style(12.0, 500)).x.ceil() + 26.0).max(84.0);
        let chip = tr("Connected");
        let chip_w = if on { ui.measure(chip, &style_of(11.0)).x.ceil() + 38.0 } else { 0.0 };
        let what = tr("Claude Code hands its limits to Echo through its status line. Echo does not touch your account. This works in a terminal, not in the VS Code extension.");
        let row = RowSpec::measure(ui, band.w, tr("Claude limits"), what, Point::new(chip_w + width, 30.0), false);
        let (more, ink) = match &self.claude_limits {
            l if !l.problem.is_empty() => (l.problem, k.danger),
            l if l.connected && l.waiting => (tr("The numbers come after the first answer of Claude Code in a terminal. Its VS Code extension does not pass them on."), k.ink2),
            _ => ("", k.ink4),
        };
        let more = if more.is_empty() {
            Vec::new()
        } else {
            wrap_lines(ui, more, band.w - 2.0 * PAD_X, &style_of(12.0))
        };
        let extra = if more.is_empty() { 0.0 } else { more.len() as f32 * 16.0 + 12.0 };
        draw_group(ui, k, band, y, Some(tr("Subscription limits")), &[row.height + extra], |ui, _, area| {
            let top = Rect::new(area.x, area.y, area.w, row.height);
            let c = row.draw_text(ui, k, top);
            if on {
                status_chip(ui, k, c.x + chip_w - 10.0, c.center().y, Tone::Ok, chip);
            }
            for (i, line) in more.iter().enumerate() {
                let at = Rect::new(area.x + PAD_X, top.bottom() - 2.0 + i as f32 * 16.0, area.w - 2.0 * PAD_X, 16.0);
                put(ui, line, at, style_of(12.0), ink);
            }
            let at = Rect::new(c.right() - width, c.y, width, 30.0);
            ui.push_id(&"claude-limits");
            let clicked =
                if on { button(ui, k, at, label, noop) } else { primary_button(ui, k, at, label, label, noop) };
            ui.pop_id();
            if clicked {
                self.switch_claude_limits();
            }
        });
    }
}
