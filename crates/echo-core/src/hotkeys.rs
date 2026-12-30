//! Which chords the keyboard hook takes, and what to tell the user about the others.

use crate::keys::{Action, Binding, Chord, Trigger};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The saved value is not a key combination.
    Invalid(String),
    /// `--try` only: another program registered the chord, so it keeps it.
    Taken(String),
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub bindings: Vec<Binding>,
    pub problems: Vec<Problem>,
}

/// `voice` is `None` while voice mode is turned off. A `trial` (`--try`) runs beside another
/// Echo and the Windows shell: it takes only the two configured chords, and only those for
/// which `free` says nobody else has registered them. The full app also takes Win tap and Win+S.
pub fn plan(text: &str, voice: Option<&str>, trial: bool, free: impl Fn(Chord) -> bool) -> Plan {
    let mut plan = Plan::default();
    if !trial {
        plan.bindings.push(Binding::new(Trigger::WinTap, Action::ToggleSpotlight));
        if let Ok(b) = Binding::parse("Win+S", Action::ToggleSpotlight) {
            plan.bindings.push(b);
        }
    }
    // The text hotkey comes first: if both are the same chord, typing wins.
    for (spec, action) in [(Some(text), Action::ToggleInput), (voice, Action::ToggleVoice)] {
        if let Some(spec) = spec {
            plan.add(spec, action, trial, &free);
        }
    }
    plan
}

impl Plan {
    /// One more configured chord. An earlier one that is the same wins.
    pub fn add(&mut self, spec: &str, action: Action, trial: bool, free: &impl Fn(Chord) -> bool) {
        match Trigger::parse(spec) {
            Ok(Trigger::Off) => {}
            // A trial never takes the Start menu.
            Ok(Trigger::WinTap) if trial => {}
            Ok(Trigger::Chord(chord)) if trial && !free(chord) => self.problems.push(Problem::Taken(spec.into())),
            Ok(trigger) => self.bindings.push(Binding::new(trigger, action)),
            Err(_) => self.problems.push(Problem::Invalid(spec.into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{Decision, KeyEvent, KeyMachine, VK_CONTROL, VK_LMENU, VK_SPACE};

    fn fired(plan: Plan, modifier: u16) -> Vec<Action> {
        let mut m = KeyMachine::new(plan.bindings);
        m.handle(KeyEvent::down(modifier, 0));
        let out = m.handle(KeyEvent::down(VK_SPACE, 10));
        assert_eq!(out.decision == Decision::Pass, out.actions.is_empty());
        out.actions.into_iter().map(|a| a.action).collect()
    }

    #[test]
    fn default_hotkeys_fire_in_the_full_app_and_in_a_trial() {
        for trial in [false, true] {
            let make = || plan("Alt+Space", Some("Ctrl+Space"), trial, |_| true);
            assert_eq!(fired(make(), VK_LMENU), [Action::ToggleInput], "trial {trial}");
            assert_eq!(fired(make(), VK_CONTROL), [Action::ToggleVoice], "trial {trial}");
        }
    }

    #[test]
    fn a_trial_leaves_the_start_menu_alone() {
        let spotlight = |p: Plan| p.bindings.iter().filter(|b| b.action == Action::ToggleSpotlight).count();
        assert_eq!(spotlight(plan("Alt+Space", None, false, |_| true)), 2);
        assert_eq!(spotlight(plan("Alt+Space", None, true, |_| true)), 0);
        assert!(plan("WinTap", None, true, |_| true).bindings.is_empty());
    }

    #[test]
    fn a_trial_reports_a_chord_another_program_owns() {
        let p = plan("Alt+Space", Some("Ctrl+Space"), true, |c| c.mods != crate::keys::MOD_ALT);
        assert_eq!(p.problems, [Problem::Taken("Alt+Space".into())]);
        assert_eq!(fired(p, VK_CONTROL), [Action::ToggleVoice]);
        // The full app's hook takes the chord whoever registered it.
        assert!(plan("Alt+Space", None, false, |_| false).problems.is_empty());
    }

    #[test]
    fn off_and_disabled_voice_are_silent_but_a_typo_is_reported() {
        let p = plan("off", None, true, |_| true);
        assert!(p.bindings.is_empty() && p.problems.is_empty());
        let p = plan("Alt+Spcae", Some("Ctrl+Space"), true, |_| true);
        assert_eq!(p.problems, [Problem::Invalid("Alt+Spcae".into())]);
        assert_eq!(p.bindings.len(), 1);
    }

    #[test]
    fn the_clipboard_takes_win_v_and_only_that() {
        use crate::keys::VK_LWIN;
        let mut p = plan("Alt+Space", None, false, |_| true);
        p.add("Win+V", Action::ToggleClipboard, false, &|_| true);
        let mut m = KeyMachine::new(p.bindings);
        m.handle(KeyEvent::down(VK_LWIN, 0));
        let out = m.handle(KeyEvent::down(u16::from(b'V'), 10));
        assert_eq!(out.actions.iter().map(|a| a.action).collect::<Vec<_>>(), [Action::ToggleClipboard]);
        assert_ne!(out.decision, Decision::Pass);
        // Without it Windows gets the keys.
        let mut m = KeyMachine::new(plan("Alt+Space", None, false, |_| true).bindings);
        m.handle(KeyEvent::down(VK_LWIN, 0));
        assert_eq!(m.handle(KeyEvent::down(u16::from(b'V'), 10)).decision, Decision::Pass);
    }

    #[test]
    fn the_same_chord_types_rather_than_talks() {
        assert_eq!(fired(plan("Ctrl+Space", Some("Ctrl+Space"), true, |_| true), VK_CONTROL), [Action::ToggleInput]);
    }
}
