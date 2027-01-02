use echo_core::keys::*;
use std::time::Duration;

fn tap_chord(ls: &mut LayoutSwitch, first: u16, second: u16, release_first: u16, release_second: u16) -> (bool, bool) {
    assert!(!ls.handle(KeyEvent::down(first, 0)));
    assert!(!ls.handle(KeyEvent::down(second, 10)));
    let on_first_up = ls.handle(KeyEvent::up(release_first, 20));
    let on_second_up = ls.handle(KeyEvent::up(release_second, 30));
    (on_first_up, on_second_up)
}

#[test]
fn alt_shift_either_side_and_order_triggers_once_on_release() {
    let mut ls = LayoutSwitch::new();
    for (a, s) in [
        (VK_LMENU, VK_LSHIFT),
        (VK_RMENU, VK_RSHIFT),
        (VK_LMENU, VK_RSHIFT),
        (VK_RMENU, VK_LSHIFT),
        (VK_MENU, VK_SHIFT),
    ] {
        assert_eq!(tap_chord(&mut ls, a, s, s, a), (true, false));
        assert_eq!(tap_chord(&mut ls, a, s, a, s), (true, false));
        assert_eq!(tap_chord(&mut ls, s, a, a, s), (true, false));
        assert_eq!(tap_chord(&mut ls, s, a, s, a), (true, false));
    }
}

#[test]
fn ctrl_shift_either_side_and_order_triggers_once_on_release() {
    let mut ls = LayoutSwitch::new();
    for (c, s) in [
        (VK_LCONTROL, VK_LSHIFT),
        (VK_RCONTROL, VK_RSHIFT),
        (VK_LCONTROL, VK_RSHIFT),
        (VK_RCONTROL, VK_LSHIFT),
        (VK_CONTROL, VK_SHIFT),
    ] {
        assert_eq!(tap_chord(&mut ls, c, s, s, c), (true, false));
        assert_eq!(tap_chord(&mut ls, c, s, c, s), (true, false));
        assert_eq!(tap_chord(&mut ls, s, c, c, s), (true, false));
        assert_eq!(tap_chord(&mut ls, s, c, s, c), (true, false));
    }
}

#[test]
fn holding_alt_or_ctrl_and_tapping_shift_cycles_each_time() {
    let mut ls = LayoutSwitch::new();
    assert!(!ls.handle(KeyEvent::down(VK_LMENU, 0)));
    assert!(!ls.handle(KeyEvent::down(VK_LSHIFT, 10)));
    assert!(ls.handle(KeyEvent::up(VK_LSHIFT, 20)));
    assert!(!ls.handle(KeyEvent::down(VK_LSHIFT, 30)));
    assert!(ls.handle(KeyEvent::up(VK_LSHIFT, 40)));
    assert!(!ls.handle(KeyEvent::up(VK_LMENU, 50)));
}

#[test]
fn win_space_either_side_triggers_on_space_down() {
    let mut ls = LayoutSwitch::new();
    for win in [VK_LWIN, VK_RWIN] {
        assert!(!ls.handle(KeyEvent::down(win, 0)));
        assert!(ls.handle(KeyEvent::down(VK_SPACE, 10)));
        assert!(!ls.handle(KeyEvent::up(VK_SPACE, 20)));
        assert!(ls.handle(KeyEvent::down(VK_SPACE, 30)));
        assert!(!ls.handle(KeyEvent::up(VK_SPACE, 40)));
        assert!(!ls.handle(KeyEvent::up(win, 50)));
    }
}

#[test]
fn win_shift_space_also_triggers() {
    let mut ls = LayoutSwitch::new();
    assert!(!ls.handle(KeyEvent::down(VK_LWIN, 0)));
    assert!(!ls.handle(KeyEvent::down(VK_LSHIFT, 5)));
    assert!(ls.handle(KeyEvent::down(VK_SPACE, 10)));
    assert!(!ls.handle(KeyEvent::up(VK_SPACE, 20)));
    assert!(!ls.handle(KeyEvent::up(VK_LSHIFT, 25)));
    assert!(!ls.handle(KeyEvent::up(VK_LWIN, 30)));
}

#[test]
fn plain_typing_with_shift_never_triggers() {
    let mut ls = LayoutSwitch::new();
    for shift in [VK_LSHIFT, VK_RSHIFT] {
        assert!(!ls.handle(KeyEvent::down(shift, 0)));
        assert!(!ls.handle(KeyEvent::down(0x41, 10)));
        assert!(!ls.handle(KeyEvent::up(0x41, 20)));
        assert!(!ls.handle(KeyEvent::down(VK_SPACE, 30)));
        assert!(!ls.handle(KeyEvent::up(VK_SPACE, 40)));
        assert!(!ls.handle(KeyEvent::up(shift, 50)));

        assert!(!ls.handle(KeyEvent::down(shift, 60)));
        assert!(!ls.handle(KeyEvent::down(0x42, 70)));
        assert!(!ls.handle(KeyEvent::up(shift, 80)));
        assert!(!ls.handle(KeyEvent::up(0x42, 90)));
    }
}

#[test]
fn typing_before_alt_shift_does_not_block_layout_switch() {
    let mut ls = LayoutSwitch::new();
    assert!(!ls.handle(KeyEvent::down(0x41, 0)));
    assert!(!ls.handle(KeyEvent::up(0x41, 10)));
    assert_eq!(tap_chord(&mut ls, VK_LMENU, VK_LSHIFT, VK_LSHIFT, VK_LMENU), (true, false));
}

#[test]
fn chords_with_extra_keys_or_modifiers_do_not_trigger() {
    let mut ls = LayoutSwitch::new();
    assert!(!ls.handle(KeyEvent::down(VK_LCONTROL, 0)));
    assert!(!ls.handle(KeyEvent::down(VK_LSHIFT, 10)));
    assert!(!ls.handle(KeyEvent::down(0x54, 20)));
    assert!(!ls.handle(KeyEvent::up(0x54, 30)));
    assert!(!ls.handle(KeyEvent::up(VK_LSHIFT, 40)));
    assert!(!ls.handle(KeyEvent::up(VK_LCONTROL, 50)));

    assert!(!ls.handle(KeyEvent::down(VK_LMENU, 60)));
    assert!(!ls.handle(KeyEvent::down(VK_LSHIFT, 70)));
    assert!(!ls.handle(KeyEvent::down(VK_TAB, 80)));
    assert!(!ls.handle(KeyEvent::up(VK_TAB, 90)));
    assert!(!ls.handle(KeyEvent::up(VK_LSHIFT, 100)));
    assert!(!ls.handle(KeyEvent::up(VK_LMENU, 110)));

    assert!(!ls.handle(KeyEvent::down(VK_LCONTROL, 120)));
    assert!(!ls.handle(KeyEvent::down(VK_RMENU, 130)));
    assert!(!ls.handle(KeyEvent::down(VK_LSHIFT, 140)));
    assert!(!ls.handle(KeyEvent::up(VK_LSHIFT, 150)));
    assert!(!ls.handle(KeyEvent::up(VK_RMENU, 160)));
    assert!(!ls.handle(KeyEvent::up(VK_LCONTROL, 170)));

    assert!(!ls.handle(KeyEvent::down(VK_LCONTROL, 180)));
    assert!(!ls.handle(KeyEvent::down(VK_LWIN, 190)));
    assert!(!ls.handle(KeyEvent::down(VK_SPACE, 200)));
    assert!(!ls.handle(KeyEvent::up(VK_SPACE, 210)));
    assert!(!ls.handle(KeyEvent::up(VK_LWIN, 220)));
    assert!(!ls.handle(KeyEvent::up(VK_LCONTROL, 230)));

    assert!(!ls.handle(KeyEvent::down(VK_LWIN, 240)));
    assert!(!ls.handle(KeyEvent::up(VK_LWIN, 250)));
}

#[test]
fn injected_events_are_ignored() {
    let mut ls = LayoutSwitch::new();
    let mut ev = KeyEvent::down(VK_LWIN, 0);
    ev.injected = true;
    assert!(!ls.handle(ev));
    assert!(!ls.handle(KeyEvent::down(VK_SPACE, 10)));
    assert!(!ls.handle(KeyEvent::up(VK_SPACE, 20)));

    assert!(!ls.handle(KeyEvent::down(VK_LWIN, 30)));
    let mut sp = KeyEvent::down(VK_SPACE, 40);
    sp.injected = true;
    assert!(!ls.handle(sp));
    assert!(!ls.handle(KeyEvent::up(VK_LWIN, 50)));
}

#[test]
fn resync_clears_stale_modifiers() {
    let mut ls = LayoutSwitch::new();
    assert!(!ls.handle(KeyEvent::down(VK_LCONTROL, 0)));
    ls.resync(&|_| false);
    assert!(!ls.handle(KeyEvent::down(VK_LSHIFT, 10)));
    assert!(!ls.handle(KeyEvent::up(VK_LSHIFT, 20)));
}

#[test]
fn layout_refresh_runs_three_one_shot_reads_then_idles() {
    let mut r = LayoutRefresh::new();
    let t0 = Duration::from_millis(1_000);
    assert_eq!(r.next_wake(t0), None);
    assert!(!r.poll(t0));

    r.arm(t0);
    assert_eq!(r.next_wake(t0), Some(LayoutRefresh::FIRST_DELAY));
    assert!(!r.poll(t0 + Duration::from_millis(49)));

    let t1 = t0 + LayoutRefresh::FIRST_DELAY;
    assert!(r.poll(t1));
    assert_eq!(r.next_wake(t1), Some(LayoutRefresh::SECOND_DELAY - LayoutRefresh::FIRST_DELAY));
    assert!(!r.poll(t0 + Duration::from_millis(249)));

    let t2 = t0 + LayoutRefresh::SECOND_DELAY;
    assert!(r.poll(t2));
    assert_eq!(r.next_wake(t2), Some(LayoutRefresh::THIRD_DELAY - LayoutRefresh::SECOND_DELAY));
    assert!(!r.poll(t0 + Duration::from_millis(799)));

    let t3 = t0 + LayoutRefresh::THIRD_DELAY;
    assert!(r.poll(t3));
    assert_eq!(r.next_wake(t3), None);
    assert!(!r.poll(t3 + Duration::from_secs(10)));
}

#[test]
fn layout_refresh_rearm_mid_sequence_restarts_three_reads() {
    let mut r = LayoutRefresh::new();
    let t0 = Duration::from_millis(1_000);
    r.arm(t0);

    let t1 = t0 + LayoutRefresh::FIRST_DELAY;
    assert!(r.poll(t1));
    assert_eq!(r.next_wake(t1), Some(LayoutRefresh::SECOND_DELAY - LayoutRefresh::FIRST_DELAY));

    let hint = t0 + Duration::from_millis(220);
    r.arm(hint);
    assert_eq!(r.next_wake(hint), Some(LayoutRefresh::FIRST_DELAY));
    assert!(!r.poll(t0 + LayoutRefresh::SECOND_DELAY));

    let h1 = hint + LayoutRefresh::FIRST_DELAY;
    assert!(r.poll(h1));
    assert_eq!(r.next_wake(h1), Some(LayoutRefresh::SECOND_DELAY - LayoutRefresh::FIRST_DELAY));

    let h2 = hint + LayoutRefresh::SECOND_DELAY;
    assert!(r.poll(h2));
    assert_eq!(r.next_wake(h2), Some(LayoutRefresh::THIRD_DELAY - LayoutRefresh::SECOND_DELAY));

    let h3 = hint + LayoutRefresh::THIRD_DELAY;
    assert!(r.poll(h3));
    assert_eq!(r.next_wake(h3), None);
    assert!(!r.poll(h3 + Duration::from_secs(10)));
}
