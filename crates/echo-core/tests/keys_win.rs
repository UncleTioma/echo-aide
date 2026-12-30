use echo_core::keys::*;

const WIN: u16 = VK_LWIN;
const E: u16 = 0x45;
const S: u16 = 0x53;

fn machine() -> KeyMachine {
    KeyMachine::new(vec![
        Binding::new(Trigger::WinTap, Action::ToggleSpotlight),
        Binding::parse("Win+S", Action::ToggleInput).unwrap(),
    ])
}

fn mask() -> Vec<Synth> {
    vec![Synth { vk: VK_MASK, down: true }, Synth { vk: VK_MASK, down: false }]
}

fn fired(o: &Outcome) -> Vec<Action> {
    o.actions.iter().filter(|a| a.pressed).map(|a| a.action).collect()
}

#[test]
fn win_tap_opens_spotlight_and_masks() {
    let mut m = machine();
    assert_eq!(m.handle(KeyEvent::down(WIN, 1000)).decision, Decision::Pass);
    let o = m.handle(KeyEvent::up(WIN, 1100));
    assert_eq!(o.decision, Decision::PassAndInject(mask()));
    assert_eq!(fired(&o), vec![Action::ToggleSpotlight]);
}

#[test]
fn win_tap_at_threshold_ok_just_over_not() {
    let mut m = machine();
    m.handle(KeyEvent::down(WIN, 0));
    assert_eq!(fired(&m.handle(KeyEvent::up(WIN, 400))), vec![Action::ToggleSpotlight]);
    m.handle(KeyEvent::down(WIN, 1000));
    assert!(m.handle(KeyEvent::up(WIN, 1401)).actions.is_empty());
}

#[test]
fn win_tap_survives_timer_wrap() {
    let mut m = machine();
    m.handle(KeyEvent::down(WIN, u32::MAX - 50));
    assert_eq!(fired(&m.handle(KeyEvent::up(WIN, 100))).len(), 1);
}

#[test]
fn custom_threshold() {
    let mut m = machine().with_tap_threshold(100);
    m.handle(KeyEvent::down(WIN, 0));
    assert!(m.handle(KeyEvent::up(WIN, 150)).actions.is_empty());
}

#[test]
fn win_e_passes_and_does_not_trigger() {
    let mut m = machine();
    m.handle(KeyEvent::down(WIN, 0));
    assert_eq!(m.handle(KeyEvent::down(E, 50)), Outcome { decision: Decision::Pass, actions: vec![] });
    assert_eq!(m.handle(KeyEvent::up(E, 90)).decision, Decision::Pass);
    let o = m.handle(KeyEvent::up(WIN, 120));
    assert_eq!(o, Outcome { decision: Decision::Pass, actions: vec![] });
}

#[test]
fn win_held_long_does_not_trigger() {
    let mut m = machine();
    m.handle(KeyEvent::down(WIN, 0));
    // auto-repeat does not restart the clock
    for t in [500, 530, 560] {
        assert_eq!(m.handle(KeyEvent::down(WIN, t)).decision, Decision::Pass);
    }
    let o = m.handle(KeyEvent::up(WIN, 2000));
    assert_eq!(o, Outcome { decision: Decision::Pass, actions: vec![] });
}

#[test]
fn autorepeat_does_not_reset_tap_clock() {
    let mut m = machine();
    m.handle(KeyEvent::down(WIN, 0));
    m.handle(KeyEvent::down(WIN, 390));
    assert!(m.handle(KeyEvent::up(WIN, 420)).actions.is_empty());
}

#[test]
fn win_with_modifier_first_is_not_a_tap() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_LCONTROL, 0));
    m.handle(KeyEvent::down(WIN, 10));
    assert!(m.handle(KeyEvent::up(WIN, 50)).actions.is_empty());
}

#[test]
fn two_taps_in_a_row() {
    let mut m = machine();
    for base in [0, 1000] {
        m.handle(KeyEvent::down(WIN, base));
        assert_eq!(fired(&m.handle(KeyEvent::up(WIN, base + 80))).len(), 1);
    }
}

#[test]
fn right_win_taps_too() {
    let mut m = machine();
    m.handle(KeyEvent::down(VK_RWIN, 0));
    assert_eq!(fired(&m.handle(KeyEvent::up(VK_RWIN, 50))).len(), 1);
}

#[test]
fn win_s_swallows_masks_and_up_follows() {
    let mut m = machine();
    m.handle(KeyEvent::down(WIN, 0));
    let o = m.handle(KeyEvent::down(S, 40));
    assert_eq!(o.decision, Decision::SwallowAndInject(mask()));
    assert_eq!(fired(&o), vec![Action::ToggleInput]);
    // auto-repeat stays swallowed and silent
    assert_eq!(m.handle(KeyEvent::down(S, 600)), Outcome { decision: Decision::Swallow, actions: vec![] });
    assert_eq!(m.handle(KeyEvent::up(S, 700)).decision, Decision::Swallow);
    // Win up is passed and is not a tap
    assert_eq!(m.handle(KeyEvent::up(WIN, 710)), Outcome { decision: Decision::Pass, actions: vec![] });
}

#[test]
fn win_shift_s_is_not_win_s() {
    let mut m = machine();
    m.handle(KeyEvent::down(WIN, 0));
    m.handle(KeyEvent::down(VK_LSHIFT, 5));
    assert_eq!(m.handle(KeyEvent::down(S, 10)).decision, Decision::Pass);
}

#[test]
fn plain_s_passes() {
    let mut m = machine();
    assert_eq!(m.handle(KeyEvent::down(S, 0)).decision, Decision::Pass);
    assert_eq!(m.handle(KeyEvent::up(S, 5)).decision, Decision::Pass);
}

#[test]
fn no_wintap_binding_means_plain_pass() {
    let mut m = KeyMachine::new(vec![Binding::new(Trigger::Off, Action::ToggleSpotlight)]);
    m.handle(KeyEvent::down(WIN, 0));
    assert_eq!(m.handle(KeyEvent::up(WIN, 50)), Outcome { decision: Decision::Pass, actions: vec![] });
}
