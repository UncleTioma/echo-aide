//! What the Echo pill shows. Pure: `pill_state` picks one view from the facts the app
//! already has, `next_change_at` says when the view changes by itself, so the UI can sleep
//! instead of polling. Times are monotonic `Duration`s since app start; tests need no clock.

use std::time::Duration;

/// How long a volume change stays on the pill.
pub const VOLUME_OSD_FOR: Duration = Duration::from_millis(1500);
/// A timer shows its "finishing" view for this long before it ends.
pub const TIMER_FINISHING_WITHIN: Duration = Duration::from_secs(10);

const SECOND: Duration = Duration::from_secs(1);

/// Priority, highest first. The order of this enum is the order of `PRIORITY`.
///
/// Errors beat everything so a failed request is never hidden. The assistant states beat
/// recording because a question asked during a recording is the thing the user looks at.
/// Volume beats timer and notifications because it is a direct answer to a key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PillKind {
    Error,
    Listening,
    Answering,
    /// The reply is being said aloud.
    Speaking,
    Thinking,
    Recording,
    Volume,
    TimerFinishing,
    Notification,
    Timer,
    Update,
    Idle,
}

pub const PRIORITY: [PillKind; 12] = [
    PillKind::Error,
    PillKind::Listening,
    PillKind::Answering,
    PillKind::Speaking,
    PillKind::Thinking,
    PillKind::Recording,
    PillKind::Volume,
    PillKind::TimerFinishing,
    PillKind::Notification,
    PillKind::Timer,
    PillKind::Update,
    PillKind::Idle,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PomodoroPhase {
    Focus,
    Break,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub started_at: Duration,
    /// Set while paused; the elapsed time freezes at this instant.
    pub paused_at: Option<Duration>,
    /// Time spent paused before the current pause.
    pub paused_total: Duration,
    /// Two levels, 0..=1 each (microphone and system loopback).
    pub mic: f32,
    pub system: f32,
}

impl Recording {
    pub fn elapsed(&self, now: Duration) -> Duration {
        let end = self.paused_at.unwrap_or(now);
        end.saturating_sub(self.started_at + self.paused_total)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timer {
    pub ends_at: Duration,
    /// `None` for a plain timer, `Some` for a pomodoro.
    pub phase: Option<PomodoroPhase>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    /// 0..=1.
    pub value: f32,
    pub changed_at: Duration,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub text: String,
    pub expires_at: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockTime {
    pub hour: u8,
    pub minute: u8,
    /// Instant at which the displayed minute ends.
    pub next_minute_at: Duration,
}

/// Facts the app knows at one instant. Each field is independent; `pill_state` decides.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PillInputs {
    pub error: Option<String>,
    /// Microphone level 0..=1 while listening.
    pub listening: Option<f32>,
    /// Answer text streamed so far.
    pub answering: Option<String>,
    pub thinking: bool,
    pub speaking: bool,
    pub recording: Option<Recording>,
    pub volume: Option<Volume>,
    pub timer: Option<Timer>,
    /// Oldest first; the first live one is shown.
    pub notifications: Vec<Notification>,
    pub update_available: bool,
    pub clock: Option<ClockTime>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PillView {
    Error { message: String },
    Listening { level: f32 },
    Answering { text: String },
    Thinking,
    Speaking,
    Recording { elapsed: Duration, paused: bool, mic: f32, system: f32 },
    Volume { value: f32 },
    TimerFinishing { remaining: Duration, phase: Option<PomodoroPhase> },
    Notification { text: String },
    Timer { remaining: Duration, phase: Option<PomodoroPhase> },
    Update,
    Idle { clock: Option<ClockTime> },
}

impl PillView {
    pub fn kind(&self) -> PillKind {
        match self {
            PillView::Error { .. } => PillKind::Error,
            PillView::Listening { .. } => PillKind::Listening,
            PillView::Answering { .. } => PillKind::Answering,
            PillView::Thinking => PillKind::Thinking,
            PillView::Speaking => PillKind::Speaking,
            PillView::Recording { .. } => PillKind::Recording,
            PillView::Volume { .. } => PillKind::Volume,
            PillView::TimerFinishing { .. } => PillKind::TimerFinishing,
            PillView::Notification { .. } => PillKind::Notification,
            PillView::Timer { .. } => PillKind::Timer,
            PillView::Update => PillKind::Update,
            PillView::Idle { .. } => PillKind::Idle,
        }
    }
}

/// NaN and out-of-range levels from the audio side must not reach the UI.
fn level(v: f32) -> f32 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}

fn timer_remaining(t: &Timer, now: Duration) -> Option<Duration> {
    // A timer at zero is over; the app turns that moment into a notification.
    (now < t.ends_at).then(|| t.ends_at - now)
}

fn volume_live(v: &Volume, now: Duration) -> bool {
    now < v.changed_at + VOLUME_OSD_FOR
}

/// The view for this instant. Walks `PRIORITY` top-down; the first layer that has something
/// to show wins. Expired volume, notifications and timers are skipped, not shown greyed out.
pub fn pill_state(i: &PillInputs, now: Duration) -> PillView {
    if let Some(message) = &i.error {
        return PillView::Error { message: message.clone() };
    }
    if let Some(mic) = i.listening {
        return PillView::Listening { level: level(mic) };
    }
    if let Some(text) = &i.answering {
        return PillView::Answering { text: text.clone() };
    }
    if i.speaking {
        return PillView::Speaking;
    }
    if i.thinking {
        return PillView::Thinking;
    }
    if let Some(r) = &i.recording {
        return PillView::Recording {
            elapsed: r.elapsed(now),
            paused: r.paused_at.is_some(),
            mic: level(r.mic),
            system: level(r.system),
        };
    }
    if let Some(v) = i.volume.as_ref().filter(|v| volume_live(v, now)) {
        return PillView::Volume { value: level(v.value) };
    }
    if let Some(t) = &i.timer {
        if let Some(remaining) = timer_remaining(t, now) {
            if remaining <= TIMER_FINISHING_WITHIN {
                return PillView::TimerFinishing { remaining, phase: t.phase };
            }
        }
    }
    if let Some(n) = i.notifications.iter().find(|n| now < n.expires_at) {
        return PillView::Notification { text: n.text.clone() };
    }
    if let Some(t) = &i.timer {
        if let Some(remaining) = timer_remaining(t, now) {
            return PillView::Timer { remaining, phase: t.phase };
        }
    }
    if i.update_available {
        return PillView::Update;
    }
    PillView::Idle { clock: i.clock }
}

/// The earliest instant after `now` at which `pill_state` can change without new inputs,
/// or `None` when nothing time-based is pending.
///
/// Covers every expiry in the inputs (volume, notifications, timer end, timer finishing
/// threshold, the clock minute while it is shown) and the next displayed second while the
/// recording or timer is on the pill. Deadlines are right-closed: at the returned instant the
/// view already has its new value.
pub fn next_change_at(i: &PillInputs, now: Duration) -> Option<Duration> {
    let view = pill_state(i, now);
    let mut best: Option<Duration> = None;
    let mut consider = |t: Duration| {
        if t > now {
            best = Some(best.map_or(t, |b| b.min(t)));
        }
    };

    if let Some(v) = &i.volume {
        consider(v.changed_at + VOLUME_OSD_FOR);
    }
    for n in &i.notifications {
        consider(n.expires_at);
    }
    if let Some(t) = &i.timer {
        consider(t.ends_at);
        consider(t.ends_at.saturating_sub(TIMER_FINISHING_WITHIN));
    }

    match &view {
        PillView::Recording { paused: false, .. } => {
            if let Some(r) = &i.recording {
                // Whole seconds of elapsed time; the step is what is left of the current second.
                let sub = r.elapsed(now).subsec_nanos();
                consider(now + (SECOND - Duration::from_nanos(u64::from(sub))));
            }
        }
        PillView::Timer { remaining, .. } | PillView::TimerFinishing { remaining, .. } => {
            let sub = remaining.subsec_nanos();
            let step = if sub == 0 { SECOND } else { Duration::from_nanos(u64::from(sub)) };
            consider(now + step);
        }
        PillView::Idle { clock: Some(c) } => consider(c.next_minute_at),
        _ => {}
    }

    best
}
