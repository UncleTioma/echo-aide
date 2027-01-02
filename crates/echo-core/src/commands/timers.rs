//! Timers, reminders, stopwatch and pomodoro as one pure state machine. Time is passed in
//! (unix milliseconds), nothing sleeps: the UI asks `next_deadline()` and wakes exactly then.
//! `to_json`/`restore` keep everything across restarts; deadlines are absolute.

use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const STATE_VERSION: u32 = 1;
/// Phases replayed after a long sleep before the pomodoro restarts from "now".
const MAX_CATCH_UP_PHASES: u32 = 16;

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct ActiveTimer {
    pub id: String,
    pub title: String,
    pub total_sec: u64,
    pub created_ms: i64,
    /// Absolute deadline, unix ms.
    pub expires_ms: i64,
    pub is_remind: bool,
}

impl ActiveTimer {
    pub fn remaining_sec(&self, now_ms: i64) -> u64 {
        ((self.expires_ms - now_ms).max(0) / 1000) as u64
    }

    pub fn display_title(&self) -> String {
        self.display_title_for(crate::i18n::language())
    }

    pub fn display_title_for(&self, lang: crate::i18n::Language) -> String {
        let trimmed = self.title.trim();
        if trimmed.is_empty() {
            return crate::i18n::tr_for(lang, "Timer").to_string();
        }
        if !self.is_remind {
            if let Some((num, unit)) = trimmed.split_once(' ') {
                if (unit == "min" || unit == "хв") && num.parse::<u64>().ok().is_some_and(|m| m * 60 == self.total_sec)
                {
                    return format!("{num} {}", crate::i18n::tr_for(lang, "min"));
                }
            }
        }
        self.title.clone()
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct Stopwatch {
    pub running: bool,
    /// `now - elapsed` at the moment it was started; valid while running.
    pub anchor_ms: i64,
    /// Elapsed time as of the last pause; while running use `elapsed_ms(now)`.
    pub paused_elapsed_ms: i64,
    /// Cumulative lap times.
    pub laps: Vec<i64>,
}

impl Stopwatch {
    pub fn elapsed_ms(&self, now_ms: i64) -> i64 {
        if self.running {
            (now_ms - self.anchor_ms).max(0)
        } else {
            self.paused_elapsed_ms
        }
    }

    /// "start", "pause"/"stop", "reset" or "lap"; anything else does nothing.
    pub fn act(&mut self, now_ms: i64, action: &str) {
        match action.trim().to_lowercase().as_str() {
            "start" => {
                if !self.running {
                    self.running = true;
                    self.anchor_ms = now_ms - self.paused_elapsed_ms;
                }
            }
            "pause" | "stop" => {
                if self.running {
                    self.paused_elapsed_ms = (now_ms - self.anchor_ms).max(0);
                    self.running = false;
                }
            }
            "reset" => *self = Stopwatch::default(),
            "lap" if self.running => self.laps.push((now_ms - self.anchor_ms).max(0)),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum Phase {
    Work,
    ShortBreak,
    LongBreak,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Work => tr("Pomodoro"),
            Phase::ShortBreak => tr("Break"),
            Phase::LongBreak => tr("Long break"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct PomodoroSettings {
    pub work_min: u32,
    pub short_break_min: u32,
    pub long_break_min: u32,
    /// A long break after this many completed work phases.
    pub long_break_every: u32,
}

impl Default for PomodoroSettings {
    fn default() -> Self {
        Self { work_min: 25, short_break_min: 5, long_break_min: 15, long_break_every: 4 }
    }
}

impl PomodoroSettings {
    fn sanitized(self) -> Self {
        let d = Self::default();
        let fix = |v: u32, def: u32| if (1..=24 * 60).contains(&v) { v } else { def };
        Self {
            work_min: fix(self.work_min, d.work_min),
            short_break_min: fix(self.short_break_min, d.short_break_min),
            long_break_min: fix(self.long_break_min, d.long_break_min),
            long_break_every: fix(self.long_break_every, d.long_break_every).min(100),
        }
    }

    fn phase_ms(&self, phase: Phase) -> i64 {
        let min = match phase {
            Phase::Work => self.work_min,
            Phase::ShortBreak => self.short_break_min,
            Phase::LongBreak => self.long_break_min,
        };
        i64::from(min) * 60_000
    }

    /// Break that follows a finished work phase when `completed` work phases are done.
    fn break_after(&self, completed: u32) -> Phase {
        if completed > 0 && completed.is_multiple_of(self.long_break_every) {
            Phase::LongBreak
        } else {
            Phase::ShortBreak
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub struct Pomodoro {
    pub settings: PomodoroSettings,
    pub phase: Phase,
    pub phase_end_ms: i64,
    /// Set while paused: time left in the phase.
    pub paused_remaining_ms: Option<i64>,
    /// Work phases finished completely (skipped ones do not count).
    pub completed: u32,
}

/// Snapshot for the UI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PomodoroStatus {
    pub phase: Phase,
    pub next_phase: Phase,
    pub remaining_ms: i64,
    pub completed: u32,
    pub paused: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TimerEvent {
    /// A timer or reminder reached its time (already removed from the state).
    Finished(ActiveTimer),
    PomodoroPhase {
        from: Phase,
        to: Phase,
        completed: u32,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TimerNotice {
    pub pill: String,
    pub title: String,
    pub body: String,
    pub is_remind: bool,
}

impl TimerEvent {
    pub fn notice(&self) -> TimerNotice {
        match self {
            TimerEvent::Finished(t) => {
                let kind_label = tr(if t.is_remind { "Reminder" } else { "Timer finished" });
                let (pill, body) = if t.title.trim().is_empty() {
                    (kind_label.to_string(), tr("Time is up!").to_string())
                } else {
                    let display = t.display_title();
                    (format!("{kind_label}: {display}"), display)
                };
                let title =
                    tr(if t.is_remind { "Echo Aide: Reminder!" } else { "Echo Aide: Timer finished!" }).to_string();
                TimerNotice { pill, title, body, is_remind: t.is_remind }
            }
            TimerEvent::PomodoroPhase { to, .. } => {
                let text = format!("{}: {}", tr("Now"), to.label());
                TimerNotice {
                    pill: text.clone(),
                    title: tr("Echo Aide: Timer finished!").to_string(),
                    body: text,
                    is_remind: false,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Delivery {
    PillOnly,
    PillAndToast,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ToastPolicy {
    pub try_mode: bool,
    pub registered: bool,
}

pub fn decide_delivery(policy: ToastPolicy) -> Delivery {
    if !policy.try_mode && policy.registered {
        Delivery::PillAndToast
    } else {
        Delivery::PillOnly
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
struct StateFile {
    version: u32,
    next_id: u64,
    timers: Vec<ActiveTimer>,
    stopwatch: Stopwatch,
    pomodoro: Option<Pomodoro>,
    manual_advance: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TimerState {
    next_id: u64,
    timers: Vec<ActiveTimer>,
    stopwatch: Stopwatch,
    pomodoro: Option<Pomodoro>,
    /// Auto-cycle off: a finished phase waits, paused, for the user.
    manual_advance: bool,
}

impl TimerState {
    pub fn new() -> Self {
        Self::default()
    }

    fn take_id(&mut self) -> String {
        self.next_id += 1;
        format!("t{}", self.next_id)
    }

    fn insert(&mut self, t: ActiveTimer) {
        self.timers.push(t);
        self.timers.sort_by(|a, b| a.expires_ms.cmp(&b.expires_ms).then_with(|| a.id.cmp(&b.id)));
    }

    /// Countdown timer or relative reminder.
    pub fn create_timer(&mut self, now_ms: i64, duration: Duration, title: &str, is_remind: bool) -> ActiveTimer {
        let ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX / 4).min(i64::MAX / 4);
        self.create_at(now_ms, now_ms.saturating_add(ms), title, is_remind)
    }

    /// Reminder for an absolute time (unix ms). A time in the past fires on the next tick.
    pub fn create_reminder_at(&mut self, now_ms: i64, at_ms: i64, title: &str) -> ActiveTimer {
        self.create_at(now_ms, at_ms, title, true)
    }

    fn create_at(&mut self, now_ms: i64, expires_ms: i64, title: &str, is_remind: bool) -> ActiveTimer {
        let t = ActiveTimer {
            id: self.take_id(),
            title: title.to_string(),
            total_sec: ((expires_ms - now_ms).max(0) / 1000) as u64,
            created_ms: now_ms,
            expires_ms,
            is_remind,
        };
        self.insert(t.clone());
        t
    }

    pub fn cancel_timer(&mut self, id: &str) -> bool {
        let before = self.timers.len();
        self.timers.retain(|t| t.id != id);
        self.timers.len() != before
    }

    /// Active timers, soonest first.
    pub fn timers(&self) -> &[ActiveTimer] {
        &self.timers
    }

    // ---- stopwatch ----

    /// `start`, `pause`/`stop`, `reset`, `lap` (case-insensitive); anything else changes nothing.
    pub fn stopwatch_action(&mut self, now_ms: i64, action: &str) -> &Stopwatch {
        self.stopwatch.act(now_ms, action);
        &self.stopwatch
    }

    pub fn stopwatch(&self) -> &Stopwatch {
        &self.stopwatch
    }

    // ---- pomodoro ----

    pub fn pomodoro_start(&mut self, now_ms: i64, settings: PomodoroSettings) {
        let settings = settings.sanitized();
        self.pomodoro = Some(Pomodoro {
            settings,
            phase: Phase::Work,
            phase_end_ms: now_ms + settings.phase_ms(Phase::Work),
            paused_remaining_ms: None,
            completed: 0,
        });
    }

    /// Starts one phase by hand; the counter of finished work phases is kept.
    pub fn pomodoro_start_phase(&mut self, now_ms: i64, phase: Phase, settings: PomodoroSettings) {
        let completed = self.pomodoro.as_ref().map_or(0, |p| p.completed);
        self.pomodoro_start(now_ms, settings);
        if let Some(p) = self.pomodoro.as_mut() {
            p.phase = phase;
            p.phase_end_ms = now_ms + p.settings.phase_ms(phase);
            p.completed = completed;
        }
    }

    pub fn auto_advance(&self) -> bool {
        !self.manual_advance
    }

    pub fn set_auto_advance(&mut self, on: bool) {
        self.manual_advance = !on;
    }

    pub fn pomodoro_pause(&mut self, now_ms: i64) {
        if let Some(p) = self.pomodoro.as_mut().filter(|p| p.paused_remaining_ms.is_none()) {
            p.paused_remaining_ms = Some((p.phase_end_ms - now_ms).max(0));
        }
    }

    pub fn pomodoro_resume(&mut self, now_ms: i64) {
        if let Some(p) = self.pomodoro.as_mut() {
            if let Some(rem) = p.paused_remaining_ms.take() {
                p.phase_end_ms = now_ms + rem;
            }
        }
    }

    /// "Next phase": ends the current phase now. A skipped work phase does not count as completed.
    pub fn pomodoro_skip(&mut self, now_ms: i64) -> Option<TimerEvent> {
        let p = self.pomodoro.as_mut()?;
        let from = p.phase;
        let to = match from {
            Phase::Work => Phase::ShortBreak,
            _ => Phase::Work,
        };
        p.phase = to;
        p.phase_end_ms = now_ms + p.settings.phase_ms(to);
        p.paused_remaining_ms = None;
        Some(TimerEvent::PomodoroPhase { from, to, completed: p.completed })
    }

    pub fn pomodoro_stop(&mut self) {
        self.pomodoro = None;
    }

    pub fn pomodoro(&self) -> Option<&Pomodoro> {
        self.pomodoro.as_ref()
    }

    pub fn pomodoro_status(&self, now_ms: i64) -> Option<PomodoroStatus> {
        let p = self.pomodoro.as_ref()?;
        let next_phase = match p.phase {
            Phase::Work => p.settings.break_after(p.completed + 1),
            _ => Phase::Work,
        };
        Some(PomodoroStatus {
            phase: p.phase,
            next_phase,
            remaining_ms: p.paused_remaining_ms.unwrap_or((p.phase_end_ms - now_ms).max(0)),
            completed: p.completed,
            paused: p.paused_remaining_ms.is_some(),
        })
    }

    // ---- clock ----

    /// Fires everything that is due at `now_ms`, oldest first.
    pub fn tick(&mut self, now_ms: i64) -> Vec<TimerEvent> {
        let mut events = Vec::new();
        let (due, rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.timers).into_iter().partition(|t| t.expires_ms <= now_ms);
        self.timers = rest;
        events.extend(due.into_iter().map(TimerEvent::Finished));

        let manual = self.manual_advance;
        if let Some(p) = self.pomodoro.as_mut().filter(|p| p.paused_remaining_ms.is_none()) {
            let mut steps = 0;
            while p.phase_end_ms <= now_ms {
                let from = p.phase;
                let to = match from {
                    Phase::Work => {
                        p.completed += 1;
                        p.settings.break_after(p.completed)
                    }
                    _ => Phase::Work,
                };
                let start = p.phase_end_ms;
                p.phase = to;
                p.phase_end_ms = start + p.settings.phase_ms(to);
                events.push(TimerEvent::PomodoroPhase { from, to, completed: p.completed });
                if manual {
                    p.paused_remaining_ms = Some(p.settings.phase_ms(to));
                    break;
                }
                steps += 1;
                if steps >= MAX_CATCH_UP_PHASES {
                    p.phase_end_ms = now_ms + p.settings.phase_ms(p.phase);
                    break;
                }
            }
        }
        events
    }

    /// The next moment `tick` has work to do; `None` means the loop can sleep indefinitely.
    /// A running stopwatch needs no deadline: it only matters while it is drawn.
    pub fn next_deadline(&self) -> Option<i64> {
        let t = self.timers.iter().map(|t| t.expires_ms).min();
        let p = self.pomodoro.as_ref().filter(|p| p.paused_remaining_ms.is_none()).map(|p| p.phase_end_ms);
        match (t, p) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    // ---- persistence ----

    pub fn to_json(&self) -> String {
        let file = StateFile {
            version: STATE_VERSION,
            next_id: self.next_id,
            timers: self.timers.clone(),
            stopwatch: self.stopwatch.clone(),
            pomodoro: self.pomodoro.clone(),
            manual_advance: self.manual_advance,
        };
        serde_json::to_string_pretty(&file).unwrap_or_default()
    }

    /// Loads saved state. Timers whose time passed while Echo was closed are returned as missed
    /// (the caller shows them once) instead of being dropped silently.
    pub fn restore(json: &str, now_ms: i64) -> Result<(Self, Vec<ActiveTimer>), String> {
        let file: StateFile = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if file.version > STATE_VERSION {
            return Err(format!("timer state version {} is newer than supported", file.version));
        }
        let (alive, missed): (Vec<_>, Vec<_>) = file.timers.into_iter().partition(|t| t.expires_ms > now_ms);
        let mut state = TimerState {
            manual_advance: file.manual_advance,
            next_id: file.next_id,
            timers: Vec::new(),
            stopwatch: file.stopwatch,
            pomodoro: file.pomodoro.map(|mut p| {
                p.settings = p.settings.sanitized();
                p
            }),
        };
        for t in alive {
            state.next_id = state.next_id.max(t.id.trim_start_matches('t').parse().unwrap_or(0));
            state.insert(t);
        }
        Ok((state, missed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_700_000_000_000;
    const MIN: i64 = 60_000;

    #[test]
    fn go_timer_service_operations() {
        let mut s = TimerState::new();
        let t = s.create_timer(T0, Duration::from_secs(600), "Кава", false);
        assert!(!t.id.is_empty());
        assert_eq!(s.timers().len(), 1);
        assert_eq!(t.total_sec, 600);

        assert!(s.stopwatch_action(T0, "start").running);
        assert_eq!(s.stopwatch_action(T0 + 1000, "lap").laps, vec![1000]);
        assert!(!s.stopwatch_action(T0 + 2000, "pause").running);
        assert_eq!(s.stopwatch().elapsed_ms(T0 + 9999), 2000);
        let sw = s.stopwatch_action(T0 + 3000, "reset");
        assert!(!sw.running && sw.laps.is_empty());
        assert_eq!(s.stopwatch().elapsed_ms(T0 + 3000), 0);

        assert!(s.cancel_timer(&t.id));
        assert!(!s.cancel_timer(&t.id));
        assert!(s.timers().is_empty());
    }

    #[test]
    fn stopwatch_resume_keeps_elapsed() {
        let mut s = TimerState::new();
        s.stopwatch_action(T0, "START");
        s.stopwatch_action(T0 + 5000, "stop");
        s.stopwatch_action(T0 + 100_000, "start");
        assert_eq!(s.stopwatch().elapsed_ms(T0 + 103_000), 8000);
        // lap only while running, unknown action ignored
        s.stopwatch_action(T0 + 104_000, "bogus");
        s.stopwatch_action(T0 + 105_000, "pause");
        s.stopwatch_action(T0 + 106_000, "lap");
        assert!(s.stopwatch().laps.is_empty());
    }

    #[test]
    fn tick_fires_in_order_and_removes() {
        let mut s = TimerState::new();
        let b = s.create_timer(T0, Duration::from_secs(20), "b", false);
        let a = s.create_timer(T0, Duration::from_secs(10), "a", true);
        assert_eq!(s.next_deadline(), Some(T0 + 10_000));
        assert!(s.tick(T0 + 9_999).is_empty());
        assert_eq!(s.tick(T0 + 10_000), vec![TimerEvent::Finished(a)]);
        assert_eq!(s.next_deadline(), Some(T0 + 20_000));
        assert_eq!(s.tick(T0 + 99_000), vec![TimerEvent::Finished(b)]);
        assert_eq!(s.next_deadline(), None);
        assert!(s.tick(T0 + 200_000).is_empty());
    }

    #[test]
    fn absolute_reminder() {
        let mut s = TimerState::new();
        let r = s.create_reminder_at(T0, T0 + 90 * MIN, "Meeting");
        assert!(r.is_remind);
        assert_eq!(r.total_sec, 5400);
        assert_eq!(r.remaining_sec(T0 + 30 * MIN), 3600);
        assert_eq!(r.remaining_sec(T0 + 100 * MIN), 0);
        // in the past -> next tick
        s.create_reminder_at(T0, T0 - 5, "late");
        assert_eq!(s.tick(T0).len(), 1);
    }

    #[test]
    fn survives_restart_and_reports_missed() {
        let mut s = TimerState::new();
        s.create_timer(T0, Duration::from_secs(60), "short", false);
        let keep = s.create_reminder_at(T0, T0 + 600_000, "keep");
        s.stopwatch_action(T0, "start");
        s.pomodoro_start(T0, PomodoroSettings::default());
        let json = s.to_json();

        let (mut r, missed) = TimerState::restore(&json, T0 + 5 * MIN).unwrap();
        assert_eq!(missed.len(), 1);
        assert_eq!(missed[0].title, "short");
        assert_eq!(r.timers(), std::slice::from_ref(&keep));
        // deadline is still the absolute one: the timer kept running while Echo was closed
        assert_eq!(r.timers()[0].remaining_sec(T0 + 5 * MIN), 300);
        // the running stopwatch keeps counting through the restart
        assert_eq!(r.stopwatch().elapsed_ms(T0 + 5 * MIN), 5 * MIN);
        assert!(r.pomodoro().is_some());
        // ids never repeat after a restart
        let n = r.create_timer(T0 + 5 * MIN, Duration::from_secs(1), "n", false);
        assert_ne!(n.id, keep.id);
        assert_ne!(n.id, "t1");
        assert_ne!(n.id, "t2");
    }

    #[test]
    fn restore_rejects_garbage_and_future_versions() {
        assert!(TimerState::restore("not json", 0).is_err());
        assert!(TimerState::restore(r#"{"version":99,"next_id":0,"timers":[],"stopwatch":{"running":false,"anchor_ms":0,"paused_elapsed_ms":0,"laps":[]},"pomodoro":null}"#, 0).is_err());
        assert!(TimerState::restore("{}", 0).is_ok());
    }

    fn work_cycle(s: &mut TimerState, now: i64) -> (i64, Vec<TimerEvent>) {
        let end = s.next_deadline().unwrap();
        let ev = s.tick(end);
        assert!(now <= end);
        (end, ev)
    }

    #[test]
    fn pomodoro_cycle_with_long_break() {
        let mut s = TimerState::new();
        s.pomodoro_start(T0, PomodoroSettings::default());
        let st = s.pomodoro_status(T0).unwrap();
        assert_eq!(
            (st.phase, st.next_phase, st.remaining_ms, st.completed),
            (Phase::Work, Phase::ShortBreak, 25 * MIN, 0)
        );
        let mut now = T0;
        let mut breaks = Vec::new();
        for _ in 0..4 {
            let (end, ev) = work_cycle(&mut s, now); // work ends
            now = end;
            assert!(matches!(ev[0], TimerEvent::PomodoroPhase { from: Phase::Work, .. }));
            if let TimerEvent::PomodoroPhase { to, .. } = ev[0] {
                breaks.push(to);
            }
            let (end, ev) = work_cycle(&mut s, now); // break ends
            now = end;
            assert!(matches!(ev[0], TimerEvent::PomodoroPhase { to: Phase::Work, .. }));
        }
        assert_eq!(breaks, [Phase::ShortBreak, Phase::ShortBreak, Phase::ShortBreak, Phase::LongBreak]);
        assert_eq!(s.pomodoro().unwrap().completed, 4);
        // 4 * (25 + 5) minus 5 + 15 for the long break
        assert_eq!(now, T0 + (4 * 25 + 3 * 5 + 15) * MIN);
        let st = s.pomodoro_status(now).unwrap();
        assert_eq!((st.phase, st.next_phase), (Phase::Work, Phase::ShortBreak));
    }

    #[test]
    fn pomodoro_next_phase_preview_is_long_on_fourth() {
        let mut s = TimerState::new();
        s.pomodoro_start(T0, PomodoroSettings::default());
        s.pomodoro.as_mut().unwrap().completed = 3;
        assert_eq!(s.pomodoro_status(T0).unwrap().next_phase, Phase::LongBreak);
    }

    #[test]
    fn pomodoro_pause_resume_and_skip() {
        let mut s = TimerState::new();
        s.pomodoro_start(T0, PomodoroSettings::default());
        s.pomodoro_pause(T0 + 10 * MIN);
        assert_eq!(s.next_deadline(), None);
        assert!(s.tick(T0 + 999 * MIN).is_empty());
        let st = s.pomodoro_status(T0 + 500 * MIN).unwrap();
        assert!(st.paused);
        assert_eq!(st.remaining_ms, 15 * MIN);
        s.pomodoro_resume(T0 + 1000 * MIN);
        assert_eq!(s.next_deadline(), Some(T0 + 1015 * MIN));

        let ev = s.pomodoro_skip(T0 + 1001 * MIN).unwrap();
        assert_eq!(ev, TimerEvent::PomodoroPhase { from: Phase::Work, to: Phase::ShortBreak, completed: 0 });
        assert_eq!(s.pomodoro().unwrap().completed, 0);
        assert_eq!(s.next_deadline(), Some(T0 + 1006 * MIN));
        let ev = s.pomodoro_skip(T0 + 1002 * MIN).unwrap();
        assert!(matches!(ev, TimerEvent::PomodoroPhase { to: Phase::Work, .. }));
        s.pomodoro_stop();
        assert!(s.pomodoro_skip(0).is_none() && s.pomodoro_status(0).is_none());
    }

    #[test]
    fn pomodoro_catches_up_after_sleep_and_bad_settings_are_fixed() {
        let mut s = TimerState::new();
        s.pomodoro_start(
            T0,
            PomodoroSettings { work_min: 0, short_break_min: 99_999, long_break_min: 15, long_break_every: 0 },
        );
        let p = s.pomodoro().unwrap();
        assert_eq!((p.settings.work_min, p.settings.short_break_min, p.settings.long_break_every), (25, 5, 4));
        // Echo was asleep for 3 hours: phases are replayed, not skipped
        let ev = s.tick(T0 + 180 * MIN);
        assert!(ev.len() >= 5, "{}", ev.len());
        // a year later: bounded work, then a fresh phase from now
        let ev = s.tick(T0 + 365 * 24 * 60 * MIN);
        assert!(ev.len() <= MAX_CATCH_UP_PHASES as usize);
        assert!(s.next_deadline().unwrap() > T0 + 365 * 24 * 60 * MIN);
    }

    #[test]
    fn manual_cycle_waits_and_keeps_the_counter() {
        let mut s = TimerState::new();
        s.set_auto_advance(false);
        s.pomodoro_start(T0, PomodoroSettings::default());
        assert_eq!(s.tick(T0 + 25 * MIN).len(), 1);
        let st = s.pomodoro_status(T0 + 99 * MIN).unwrap();
        assert_eq!((st.phase, st.paused, st.remaining_ms, st.completed), (Phase::ShortBreak, true, 5 * MIN, 1));
        assert_eq!(s.next_deadline(), None);
        s.pomodoro_start_phase(T0 + 100 * MIN, Phase::LongBreak, PomodoroSettings::default());
        assert_eq!(s.pomodoro().unwrap().completed, 1);
        assert_eq!(s.next_deadline(), Some(T0 + 115 * MIN));
        let (r, _) = TimerState::restore(&s.to_json(), T0).unwrap();
        assert!(!r.auto_advance());
    }

    #[test]
    fn next_deadline_combines_timers_and_pomodoro() {
        let mut s = TimerState::new();
        s.pomodoro_start(T0, PomodoroSettings::default());
        assert_eq!(s.next_deadline(), Some(T0 + 25 * MIN));
        s.create_timer(T0, Duration::from_secs(60), "x", false);
        assert_eq!(s.next_deadline(), Some(T0 + MIN));
    }

    #[test]
    fn timer_and_reminder_notices_cover_titles_and_empty_bodies() {
        let timer = ActiveTimer {
            id: "t1".into(),
            title: "Tea".into(),
            total_sec: 300,
            created_ms: T0,
            expires_ms: T0 + 300_000,
            is_remind: false,
        };
        assert_eq!(
            TimerEvent::Finished(timer).notice(),
            TimerNotice {
                pill: "Timer finished: Tea".into(),
                title: "Echo Aide: Timer finished!".into(),
                body: "Tea".into(),
                is_remind: false,
            }
        );

        let untitled = ActiveTimer {
            id: "t2".into(),
            title: "   ".into(),
            total_sec: 60,
            created_ms: T0,
            expires_ms: T0 + 60_000,
            is_remind: false,
        };
        assert_eq!(
            TimerEvent::Finished(untitled).notice(),
            TimerNotice {
                pill: "Timer finished".into(),
                title: "Echo Aide: Timer finished!".into(),
                body: "Time is up!".into(),
                is_remind: false,
            }
        );

        let remind = ActiveTimer {
            id: "t3".into(),
            title: "Call mom".into(),
            total_sec: 60,
            created_ms: T0,
            expires_ms: T0 + 60_000,
            is_remind: true,
        };
        assert_eq!(
            TimerEvent::Finished(remind).notice(),
            TimerNotice {
                pill: "Reminder: Call mom".into(),
                title: "Echo Aide: Reminder!".into(),
                body: "Call mom".into(),
                is_remind: true,
            }
        );

        let untitled_remind = ActiveTimer {
            id: "t4".into(),
            title: String::new(),
            total_sec: 60,
            created_ms: T0,
            expires_ms: T0 + 60_000,
            is_remind: true,
        };
        assert_eq!(
            TimerEvent::Finished(untitled_remind).notice(),
            TimerNotice {
                pill: "Reminder".into(),
                title: "Echo Aide: Reminder!".into(),
                body: "Time is up!".into(),
                is_remind: true,
            }
        );

        assert_eq!(
            TimerEvent::PomodoroPhase { from: Phase::Work, to: Phase::ShortBreak, completed: 1 }.notice(),
            TimerNotice {
                pill: "Now: Break".into(),
                title: "Echo Aide: Timer finished!".into(),
                body: "Now: Break".into(),
                is_remind: false,
            }
        );
    }

    #[test]
    fn delivery_falls_back_to_pill_only_when_try_or_unregistered() {
        assert_eq!(decide_delivery(ToastPolicy { try_mode: true, registered: true }), Delivery::PillOnly);
        assert_eq!(decide_delivery(ToastPolicy { try_mode: true, registered: false }), Delivery::PillOnly);
        assert_eq!(decide_delivery(ToastPolicy { try_mode: false, registered: false }), Delivery::PillOnly);
        assert_eq!(decide_delivery(ToastPolicy { try_mode: false, registered: true }), Delivery::PillAndToast);
    }

    #[test]
    fn uk_toast_keys_exist_and_catalog_is_valid() {
        let uk = include_str!("../../i18n/uk.txt");
        assert!(crate::i18n::validate(uk).is_empty());
        assert!(uk.contains("Echo Aide: Timer finished!\tEcho Aide: Таймер завершено!"));
        assert!(uk.contains("Echo Aide: Reminder!\tEcho Aide: Нагадування!"));
        assert!(uk.contains("Time is up!\tЧас вийшов!"));
    }

    #[test]
    fn countdown_display_title_follows_active_language() {
        use crate::i18n::Language;

        let timer = ActiveTimer {
            id: "t1".into(),
            title: "5 min".into(),
            total_sec: 300,
            created_ms: T0,
            expires_ms: T0 + 300_000,
            is_remind: false,
        };
        let custom = ActiveTimer {
            id: "t2".into(),
            title: "Tea".into(),
            total_sec: 300,
            created_ms: T0,
            expires_ms: T0 + 300_000,
            is_remind: false,
        };
        assert_eq!(timer.display_title_for(Language::En), "5 min");
        assert_eq!(timer.display_title_for(Language::Uk), "5 хв");
        assert_eq!(custom.display_title_for(Language::Uk), "Tea");
    }
}
