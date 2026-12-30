use echo_core::keys::*;

const SPACE: u16 = VK_SPACE;

fn machine() -> KeyMachine {
    KeyMachine::new(vec![
        Binding::parse("Alt+Space", Action::ToggleSpotlight).unwrap(),
        Binding::parse("Ctrl+Space", Action::ToggleVoice).unwrap().held(),
        Binding::parse("Ctrl+Alt+K", Action::Custom(7)).unwrap(),
    ])
}

fn press(a: Action) -> Emitted {
    Emitted { action: a, pressed: true }
}
fn release(a: Action) -> Emitted {
    Emitted { action: a, pressed: false }
}

#[test]
fn alt_space_swallows_and_masks() {
    let mut m = machine();
    assert_eq!(m.handle(KeyEvent::down(VK_LMENU, 0)).decision, Decision::Pass);
    let o = m.handle(KeyEvent::down(SPACE, 10));
    assert!(matches!(o.decision, Decision::SwallowAndInject(ref s) if s.len() == 2));
    assert_eq!(o.actions, vec![press(Action::ToggleSpotlight)]);
    // swallowed down => swallowed up, no release event for a non-hold binding
    assert_eq!(m.handle(KeyEvent::up(SPACE, 60)), Outcome { decision: Decision::Swallow, actions: vec![] });
    assert_eq!(m.handle(KeyEvent::up(VK_LMENU, 70)).decision, Decision::Pass);
}

#[test]
fn ctrl_space_push_to_talk_press_and_release() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    let o = m.handle(KeyEvent::down(SPACE, 10));
    assert_eq!(o, Outcome { decision: Decision::Swallow, actions: vec![press(Action::ToggleVoice)] });
    // repeats: nothing new
    assert_eq!(m.handle(KeyEvent::down(SPACE, 500)), Outcome { decision: Decision::Swallow, actions: vec![] });
    let o = m.handle(KeyEvent::up(SPACE, 900));
    assert_eq!(o, Outcome { decision: Decision::Swallow, actions: vec![release(Action::ToggleVoice)] });
    assert_eq!(m.handle(KeyEvent::up(VK_LCONTROL, 950)), Outcome { decision: Decision::Pass, actions: vec![] });
}

#[test]
fn ctrl_released_first_ends_push_to_talk_once() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    m.handle(KeyEvent::down(SPACE, 10));
    let o = m.handle(KeyEvent::up(VK_LCONTROL, 400));
    assert_eq!(o, Outcome { decision: Decision::Pass, actions: vec![release(Action::ToggleVoice)] });
    // space up is still swallowed, with no second release
    assert_eq!(m.handle(KeyEvent::up(SPACE, 450)), Outcome { decision: Decision::Swallow, actions: vec![] });
}

#[test]
fn ctrl_space_passes_down_as_swallowed_even_if_binding_changes() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    m.handle(KeyEvent::down(SPACE, 10));
    m.set_bindings(vec![]);
    assert_eq!(m.handle(KeyEvent::up(SPACE, 20)).decision, Decision::Swallow);
}

#[test]
fn passed_down_gets_passed_up_even_when_binding_appears_later() {
    let mut m = KeyMachine::new(vec![]);
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    assert_eq!(m.handle(KeyEvent::down(SPACE, 5)).decision, Decision::Pass);
    m.set_bindings(vec![Binding::parse("Ctrl+Space", Action::ToggleVoice).unwrap()]);
    assert_eq!(m.handle(KeyEvent::up(SPACE, 10)), Outcome { decision: Decision::Pass, actions: vec![] });
}

#[test]
fn arbitrary_chord_and_exact_modifiers() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_RCONTROL, 0));
    m.handle(KeyEvent::down(VK_RMENU, 1));
    let o = m.handle(KeyEvent::down(0x4B, 2));
    assert_eq!(o.actions, vec![press(Action::Custom(7))]);
    assert!(matches!(o.decision, Decision::SwallowAndInject(_)));
    m.handle(KeyEvent::up(0x4B, 3));
    // with Shift added it does not match
    m.handle(KeyEvent::down(VK_LSHIFT, 4));
    assert_eq!(m.handle(KeyEvent::down(0x4B, 5)).decision, Decision::Pass);
}

#[test]
fn ctrl_chord_without_win_or_alt_injects_nothing() {
    let mut m = KeyMachine::new(vec![Binding::parse("Ctrl+Shift+F5", Action::Custom(1)).unwrap()]);
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    m.handle(KeyEvent::down(VK_LSHIFT, 1));
    assert_eq!(m.handle(KeyEvent::down(0x74, 2)).decision, Decision::Swallow);
}

#[test]
fn injected_events_are_ignored() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    let mut ev = KeyEvent::down(SPACE, 5);
    ev.injected = true;
    assert_eq!(m.handle(ev), Outcome { decision: Decision::Pass, actions: vec![] });
    let mut up = KeyEvent::up(VK_MASK, 6);
    up.injected = true;
    assert_eq!(m.handle(up).decision, Decision::Pass);
    assert_eq!(m.held_keys(), &[VK_LCONTROL]);
}

#[test]
fn injected_mask_does_not_cancel_a_tap_in_progress() {
    let mut m = KeyMachine::new(vec![Binding::new(Trigger::WinTap, Action::ToggleSpotlight)]);
    m.handle(KeyEvent::down(VK_LWIN, 0));
    let mut ev = KeyEvent::down(VK_MASK, 1);
    ev.injected = true;
    m.handle(ev);
    assert_eq!(m.handle(KeyEvent::up(VK_LWIN, 50)).actions.len(), 1);
}

#[test]
fn disabled_passes_everything_and_has_no_state() {
    let mut m = machine();
    assert!(m.set_enabled(false).is_empty());
    assert!(!m.is_enabled());
    assert_eq!(m.handle(KeyEvent::down(VK_LCONTROL, 0)).decision, Decision::Pass);
    assert_eq!(m.handle(KeyEvent::down(SPACE, 1)), Outcome { decision: Decision::Pass, actions: vec![] });
    assert!(m.held_keys().is_empty());
    m.set_enabled(true);
    m.handle(KeyEvent::down(VK_LCONTROL, 2));
    assert_eq!(m.handle(KeyEvent::down(SPACE, 3)).actions.len(), 1);
}

#[test]
fn disabling_during_push_to_talk_releases() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    m.handle(KeyEvent::down(SPACE, 1));
    assert_eq!(m.set_enabled(false), vec![release(Action::ToggleVoice)]);
}

#[test]
fn off_binding_does_nothing() {
    let mut m = KeyMachine::new(vec![Binding::new(Trigger::Off, Action::ToggleSpotlight)]);
    m.handle(KeyEvent::down(VK_LMENU, 0));
    assert_eq!(m.handle(KeyEvent::down(SPACE, 1)).decision, Decision::Pass);
}

#[test]
fn escape_is_taken_only_while_asked_for() {
    let mut m = KeyMachine::new(Vec::new());
    assert_eq!(m.handle(KeyEvent::down(VK_ESCAPE, 0)).decision, Decision::Pass);
    m.handle(KeyEvent::up(VK_ESCAPE, 1));
    m.set_escape(Some(Action::CancelVoice));
    let o = m.handle(KeyEvent::down(VK_ESCAPE, 2));
    assert_eq!(o, Outcome { decision: Decision::Swallow, actions: vec![press(Action::CancelVoice)] });
    // The release follows its press even after the capture ended.
    m.set_escape(None);
    assert_eq!(m.handle(KeyEvent::up(VK_ESCAPE, 3)).decision, Decision::Swallow);
}
