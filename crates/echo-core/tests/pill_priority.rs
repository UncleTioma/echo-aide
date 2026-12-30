// Tests build state one field at a time on purpose, so each case reads as a single change.
#![allow(clippy::field_reassign_with_default)]

use std::time::Duration;

use echo_core::pill::*;

fn s(n: u64) -> Duration {
    Duration::from_secs(n)
}

const NOW: u64 = 100;

/// Switches one layer on, with facts that keep it visible at `NOW`.
fn activate(layer: PillKind, i: &mut PillInputs) {
    let now = s(NOW);
    match layer {
        PillKind::Error => i.error = Some("boom".into()),
        PillKind::Listening => i.listening = Some(0.4),
        PillKind::Answering => i.answering = Some("Hel".into()),
        PillKind::Thinking => i.thinking = true,
        PillKind::Speaking => i.speaking = true,
        PillKind::Recording => {
            i.recording = Some(Recording {
                started_at: Duration::ZERO,
                paused_at: None,
                paused_total: Duration::ZERO,
                mic: 0.3,
                system: 0.2,
            })
        }
        PillKind::Volume => i.volume = Some(Volume { value: 0.5, changed_at: now }),
        PillKind::TimerFinishing => i.timer = Some(Timer { ends_at: now + s(5), phase: None }),
        PillKind::Notification => i.notifications.push(Notification { text: "Done".into(), expires_at: now + s(30) }),
        PillKind::Timer => i.timer = Some(Timer { ends_at: now + s(600), phase: None }),
        PillKind::Update => i.update_available = true,
        PillKind::Idle => i.clock = Some(ClockTime { hour: 9, minute: 5, next_minute_at: now + s(30) }),
    }
}

fn only(layer: PillKind) -> PillInputs {
    let mut i = PillInputs::default();
    activate(layer, &mut i);
    i
}

#[test]
fn priority_table_is_declared_in_enum_order() {
    let mut sorted = PRIORITY;
    sorted.sort();
    assert_eq!(sorted, PRIORITY, "PRIORITY must follow the enum order, highest first");
    assert_eq!(PRIORITY.len(), 12);
}

#[test]
fn each_layer_alone_shows_its_own_view() {
    for layer in PRIORITY {
        let view = pill_state(&only(layer), s(NOW));
        assert_eq!(view.kind(), layer, "alone: {layer:?} -> {view:?}");
    }
}

#[test]
fn every_pair_higher_layer_wins_in_either_insert_order() {
    for (hi, &upper) in PRIORITY.iter().enumerate() {
        for &lower in &PRIORITY[hi + 1..] {
            // Timer and timer-finishing are two states of one timer, so they cannot coexist.
            if (upper, lower) == (PillKind::TimerFinishing, PillKind::Timer) {
                continue;
            }
            for (a, b) in [(upper, lower), (lower, upper)] {
                let mut i = PillInputs::default();
                activate(a, &mut i);
                activate(b, &mut i);
                let view = pill_state(&i, s(NOW));
                assert_eq!(view.kind(), upper, "{upper:?} must beat {lower:?}: {view:?}");
            }
        }
    }
}

#[test]
fn error_beats_listening_answering_and_thinking_together() {
    let mut i = PillInputs::default();
    i.error = Some("network".into());
    i.listening = Some(0.9);
    i.answering = Some("partial".into());
    i.thinking = true;
    assert_eq!(pill_state(&i, s(NOW)), PillView::Error { message: "network".into() });
}

#[test]
fn timer_finishing_beats_notification_and_timer_shows_otherwise() {
    let mut i = PillInputs::default();
    i.timer = Some(Timer { ends_at: s(NOW + 9), phase: Some(PomodoroPhase::Break) });
    i.notifications.push(Notification { text: "x".into(), expires_at: s(NOW + 30) });
    assert_eq!(pill_state(&i, s(NOW)), PillView::TimerFinishing { remaining: s(9), phase: Some(PomodoroPhase::Break) });

    i.timer = Some(Timer { ends_at: s(NOW + 60), phase: Some(PomodoroPhase::Focus) });
    assert_eq!(pill_state(&i, s(NOW)), PillView::Notification { text: "x".into() });
}

#[test]
fn timer_and_timer_finishing_are_one_timer_split_at_ten_seconds() {
    let mk = |left: u64| {
        let mut i = PillInputs::default();
        i.timer = Some(Timer { ends_at: s(NOW + left), phase: None });
        i
    };
    assert_eq!(pill_state(&mk(10), s(NOW)).kind(), PillKind::TimerFinishing);
    assert_eq!(pill_state(&mk(11), s(NOW)).kind(), PillKind::Timer);
    assert_eq!(pill_state(&mk(1), s(NOW)).kind(), PillKind::TimerFinishing);
}

#[test]
fn recording_shows_levels_and_pause_state() {
    let mut i = PillInputs::default();
    i.recording =
        Some(Recording { started_at: s(10), paused_at: Some(s(25)), paused_total: s(5), mic: 0.75, system: 2.0 });
    assert_eq!(pill_state(&i, s(NOW)), PillView::Recording { elapsed: s(10), paused: true, mic: 0.75, system: 1.0 });
}

#[test]
fn idle_without_clock_is_calm_and_empty() {
    assert_eq!(pill_state(&PillInputs::default(), s(NOW)), PillView::Idle { clock: None });
}
