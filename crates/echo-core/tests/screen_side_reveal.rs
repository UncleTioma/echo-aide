use echo_core::screen_side::*;

const BAR: Rect = Rect::new(100, 1040, 900, 1080);
const THREAD: Rect = Rect::new(100, 1078, 900, 1080);

fn reveal_at(r: &mut EdgeReveal, t: u32, x: i32, y: i32) -> bool {
    r.update(t, (x, y), THREAD, BAR, false, false)
}

#[test]
fn needs_30ms_dwell() {
    let mut r = EdgeReveal::default();
    assert!(!reveal_at(&mut r, 1000, 500, 1079));
    assert_eq!(r.next_deadline_ms(), Some(1030));
    assert!(!reveal_at(&mut r, 1029, 500, 1079));
    assert!(reveal_at(&mut r, 1030, 500, 1079));
    assert!(r.revealed());
    assert_eq!(r.next_deadline_ms(), None);
}

#[test]
fn passing_through_the_thread_does_not_reveal() {
    let mut r = EdgeReveal::default();
    reveal_at(&mut r, 0, 500, 1079);
    assert!(!reveal_at(&mut r, 10, 500, 900));
    // dwell restarts
    assert!(!reveal_at(&mut r, 100, 500, 1079));
    assert!(!reveal_at(&mut r, 120, 500, 1079));
    assert!(reveal_at(&mut r, 130, 500, 1079));
}

#[test]
fn thread_outside_bar_span_is_outside() {
    assert!(!THREAD.contains(50, 1079));
}

#[test]
fn leaves_when_pointer_is_80px_away() {
    let mut r = EdgeReveal::default();
    reveal_at(&mut r, 0, 500, 1079);
    reveal_at(&mut r, 40, 500, 1079);
    // 80 px above the bar top (1040): still near
    assert!(reveal_at(&mut r, 50, 500, 1040 - 80));
    assert!(!reveal_at(&mut r, 60, 500, 1040 - 81));
    assert!(!r.revealed());
}

#[test]
fn leaves_sideways_too() {
    let mut r = EdgeReveal::default();
    reveal_at(&mut r, 0, 500, 1079);
    reveal_at(&mut r, 40, 500, 1079);
    assert!(reveal_at(&mut r, 50, 100 - 80, 1060));
    assert!(!reveal_at(&mut r, 60, 100 - 81, 1060));
}

#[test]
fn hold_keeps_it() {
    let mut r = EdgeReveal::default();
    reveal_at(&mut r, 0, 500, 1079);
    reveal_at(&mut r, 40, 500, 1079);
    assert!(r.update(50, (500, 100), THREAD, BAR, true, false));
    assert!(!r.update(60, (500, 100), THREAD, BAR, false, false));
}

#[test]
fn suppress_resets() {
    let mut r = EdgeReveal::default();
    reveal_at(&mut r, 0, 500, 1079);
    reveal_at(&mut r, 40, 500, 1079);
    assert!(!r.update(50, (500, 1079), THREAD, BAR, false, true));
    assert!(!r.revealed());
    assert!(!reveal_at(&mut r, 60, 500, 1079), "dwell starts afresh after fullscreen");
}

#[test]
fn works_with_negative_origin_and_other_docks() {
    let mon = Rect::new(-1920, -200, 0, 880);
    for dock in [Dock::Bottom, Dock::Top, Dock::Left, Dock::Right] {
        let bar = bar_strip(mon, StripSpec { dock, length_pct: 50, align: Align::Center, thickness_dip: 48, dpi: 96 });
        let thread = edge_thread(mon, bar, dock, 96);
        let (cx, cy) = (thread.left, thread.top);
        let mut r = EdgeReveal::default();
        r.update(0, (cx, cy), thread, bar, false, false);
        assert!(r.update(30, (cx, cy), thread, bar, false, false), "{dock:?}");
        // the thread lies on the monitor edge and inside the bar's span
        assert!(mon.covers(&thread), "{dock:?}");
        match dock {
            Dock::Bottom | Dock::Top => assert!(thread.left == bar.left && thread.right == bar.right),
            _ => assert!(thread.top == bar.top && thread.bottom == bar.bottom),
        }
    }
}

#[test]
fn thread_is_2_dip_scaled() {
    let mon = Rect::new(0, 0, 1920, 1080);
    let bar = Rect::new(100, 1032, 500, 1080);
    assert_eq!(edge_thread(mon, bar, Dock::Bottom, 96).height(), 2);
    assert_eq!(edge_thread(mon, bar, Dock::Bottom, 144).height(), 3);
}

#[test]
fn distance_helper() {
    let b = Rect::new(0, 0, 10, 10);
    assert_eq!(b.distance_to(5, 5), 0.0);
    assert_eq!(b.distance_to(9, 9), 0.0);
    assert_eq!(b.distance_to(10, 5), 1.0);
    assert_eq!(b.distance_to(12, 13), 5.0);
}
