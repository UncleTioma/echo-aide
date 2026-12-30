use echo_core::keys::*;

fn machine() -> KeyMachine {
    KeyMachine::new(vec![
        Binding::parse("Ctrl+Space", Action::ToggleVoice).unwrap().held(),
        Binding::new(Trigger::WinTap, Action::ToggleSpotlight),
    ])
}

#[test]
fn lost_ctrl_up_is_dropped_by_resync() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    assert_eq!(m.held_keys(), &[VK_LCONTROL]);
    // lock screen swallowed the key-up; OS says nothing is down
    assert!(m.resync(&|_| false).is_empty());
    assert!(m.held_keys().is_empty());
    // Space alone must no longer look like Ctrl+Space
    assert_eq!(m.handle(KeyEvent::down(VK_SPACE, 10)).decision, Decision::Pass);
}

#[test]
fn resync_keeps_keys_the_os_still_holds() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    m.handle(KeyEvent::down(VK_LSHIFT, 1));
    m.resync(&|vk| vk == VK_LSHIFT);
    assert_eq!(m.held_keys(), &[VK_LSHIFT]);
}

#[test]
fn resync_ends_push_to_talk_when_chord_lost() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    m.handle(KeyEvent::down(VK_SPACE, 1));
    let out = m.resync(&|_| false);
    assert_eq!(out, vec![Emitted { action: Action::ToggleVoice, pressed: false }]);
    assert!(m.held_keys().is_empty());
    // a late up for the forgotten swallowed key is harmless
    assert_eq!(m.handle(KeyEvent::up(VK_SPACE, 5)).actions, vec![]);
}

#[test]
fn resync_cancels_pending_tap() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LWIN, 0));
    m.resync(&|_| false);
    assert!(m.handle(KeyEvent::up(VK_LWIN, 50)).actions.is_empty());
}

#[test]
fn resync_on_clean_state_is_a_noop() {
    let mut m = machine();
    assert!(m.resync(&|_| false).is_empty());
}
