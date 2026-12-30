// Tests build state one field at a time on purpose, so each case reads as a single change.
#![allow(clippy::field_reassign_with_default)]

use std::time::Duration;

use echo_core::pill::*;

fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn idle_with_clock(next_minute_at: Duration) -> PillInputs {
    PillInputs { clock: Some(ClockTime { hour: 14, minute: 30, next_minute_at }), ..Default::default() }
}

#[test]
fn volume_osd_shows_for_one_and_a_half_seconds_then_gives_way() {
    let mut i = idle_with_clock(s(1000));
    i.volume = Some(Volume { value: 0.42, changed_at: s(50) });

    let live = s(50) + VOLUME_OSD_FOR - Duration::from_nanos(1);
    assert_eq!(pill_state(&i, live), PillView::Volume { value: 0.42 });

    let expired = s(50) + VOLUME_OSD_FOR;
    assert_eq!(pill_state(&i, expired), PillView::Idle { clock: i.clock });
}

#[test]
fn volume_osd_deadline_is_its_expiry() {
    let mut i = PillInputs::default();
    i.volume = Some(Volume { value: 0.1, changed_at: s(50) });
    assert_eq!(next_change_at(&i, s(50)), Some(s(50) + VOLUME_OSD_FOR));
    assert_eq!(next_change_at(&i, s(50) + VOLUME_OSD_FOR), None);
}

#[test]
fn volume_value_is_clamped_and_nan_is_zero() {
    let mut i = PillInputs::default();
    i.volume = Some(Volume { value: 1.7, changed_at: s(5) });
    assert_eq!(pill_state(&i, s(5)), PillView::Volume { value: 1.0 });
    i.volume = Some(Volume { value: f32::NAN, changed_at: s(5) });
    assert_eq!(pill_state(&i, s(5)), PillView::Volume { value: 0.0 });
}

#[test]
fn notification_shows_first_live_one_and_skips_expired() {
    let i = PillInputs {
        notifications: vec![
            Notification { text: "old".into(), expires_at: s(10) },
            Notification { text: "new".into(), expires_at: s(40) },
            Notification { text: "later".into(), expires_at: s(90) },
        ],
        ..Default::default()
    };
    assert_eq!(pill_state(&i, s(9)), PillView::Notification { text: "old".into() });
    assert_eq!(pill_state(&i, s(10)), PillView::Notification { text: "new".into() });
    assert_eq!(pill_state(&i, s(40)), PillView::Notification { text: "later".into() });
    assert_eq!(pill_state(&i, s(90)), PillView::Idle { clock: None });
}

#[test]
fn notification_deadlines_are_all_expiries_in_the_future() {
    let i = PillInputs {
        notifications: vec![
            Notification { text: "a".into(), expires_at: s(90) },
            Notification { text: "b".into(), expires_at: s(40) },
            Notification { text: "gone".into(), expires_at: s(5) },
        ],
        ..Default::default()
    };
    assert_eq!(next_change_at(&i, s(20)), Some(s(40)));
    assert_eq!(next_change_at(&i, s(60)), Some(s(90)));
    assert_eq!(next_change_at(&i, s(90)), None);
}

#[test]
fn timer_ticks_once_per_displayed_second() {
    let ends = s(1000);
    let mut i = PillInputs::default();
    i.timer = Some(Timer { ends_at: ends, phase: Some(PomodoroPhase::Focus) });

    // 59.75 s left: the display changes at 59 s, a quarter second from now.
    let now = ends - s(60) + ms(250);
    assert_eq!(pill_state(&i, now), PillView::Timer { remaining: s(60) - ms(250), phase: Some(PomodoroPhase::Focus) });
    assert_eq!(next_change_at(&i, now), Some(now + ms(750)));

    // Exactly 60 s left: the next change is one second later.
    assert_eq!(next_change_at(&i, ends - s(60)), Some(ends - s(59)));
}

#[test]
fn timer_switches_to_finishing_at_ten_seconds_and_ends_at_zero() {
    let ends = s(1000);
    let mut i = PillInputs::default();
    i.timer = Some(Timer { ends_at: ends, phase: None });

    let threshold = ends - s(10);
    // Half a second before the threshold the display tick and the threshold coincide.
    assert_eq!(next_change_at(&i, ends - s(10) - ms(500)), Some(threshold));
    assert_eq!(pill_state(&i, threshold - ms(1)).kind(), PillKind::Timer);
    assert_eq!(pill_state(&i, threshold).kind(), PillKind::TimerFinishing);
    assert_eq!(pill_state(&i, ends - ms(1)).kind(), PillKind::TimerFinishing);
    assert_eq!(pill_state(&i, ends), PillView::Idle { clock: None });
}

#[test]
fn timer_finishing_ticks_every_second_until_end() {
    let ends = s(1000);
    let mut i = PillInputs::default();
    i.timer = Some(Timer { ends_at: ends, phase: None });
    let now = ends - s(4) + ms(100);
    assert_eq!(pill_state(&i, now).kind(), PillKind::TimerFinishing);
    assert_eq!(next_change_at(&i, now), Some(now + ms(900)));
}

#[test]
fn recording_ticks_each_whole_second_and_not_while_paused() {
    let mut i = PillInputs::default();
    i.recording =
        Some(Recording { started_at: s(10), paused_at: None, paused_total: Duration::ZERO, mic: 0.0, system: 0.0 });
    // 5.5 s elapsed.
    let now = s(15) + ms(500);
    assert_eq!(next_change_at(&i, now), Some(s(16)));
    assert_eq!(next_change_at(&i, s(15)), Some(s(16)));

    if let Some(r) = i.recording.as_mut() {
        r.paused_at = Some(now);
    }
    assert_eq!(next_change_at(&i, now + s(7)), None);
}

#[test]
fn recording_elapsed_freezes_while_paused() {
    let r = Recording { started_at: s(0), paused_at: Some(s(20)), paused_total: s(5), mic: 0.0, system: 0.0 };
    assert_eq!(r.elapsed(s(100)), s(15));
    assert_eq!(r.elapsed(s(21)), s(15));
}

#[test]
fn clock_changes_at_the_minute_only_while_shown() {
    let i = idle_with_clock(s(1000));
    assert_eq!(next_change_at(&i, s(990)), Some(s(1000)));

    // While something else is on the pill the clock is not displayed; no deadline for it.
    let mut busy = i.clone();
    busy.thinking = true;
    assert_eq!(next_change_at(&busy, s(990)), None);
}

#[test]
fn persistent_states_have_no_deadline() {
    let mut i = PillInputs::default();
    i.error = Some("x".into());
    assert_eq!(next_change_at(&i, s(1)), None);

    let mut i = PillInputs::default();
    i.listening = Some(0.2);
    assert_eq!(next_change_at(&i, s(1)), None);

    assert_eq!(next_change_at(&PillInputs::default(), s(1)), None);
}

#[test]
fn deadlines_are_always_strictly_after_now() {
    let mut i = PillInputs::default();
    i.volume = Some(Volume { value: 0.5, changed_at: s(10) });
    i.timer = Some(Timer { ends_at: s(12), phase: None });
    i.notifications.push(Notification { text: "n".into(), expires_at: s(11) });
    for step in 0..60 {
        let now = s(9) + ms(step * 50);
        if let Some(t) = next_change_at(&i, now) {
            assert!(t > now, "deadline {t:?} not after {now:?}");
        }
    }
}
