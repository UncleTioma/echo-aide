//! What the popup shows: asked, running, done or failed.

use super::Entry;
use crate::i18n::{tr, tr_args};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    /// Asking Windows about the network and reaching the server.
    #[default]
    Connecting,
    Ping,
    Download,
    Upload,
}

impl Phase {
    pub fn text(self) -> &'static str {
        match self {
            Phase::Connecting => tr("Connecting…"),
            Phase::Ping => tr("Measuring ping…"),
            Phase::Download => tr("Measuring download…"),
            Phase::Upload => tr("Measuring upload…"),
        }
    }
}

/// Why there is no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The user stopped it.
    Stopped,
    Offline,
    Proxy,
    NoAnswer,
    /// The server said no, with this HTTP status.
    Refused(u16),
    /// Enough for now (HTTP 429); minutes to wait, if the server said how long.
    Limited(Option<u64>),
    /// It answered with something else than the test.
    Changed,
    Stalled,
    Cut,
    TooSlow,
}

impl Failure {
    pub fn text(&self) -> String {
        match self {
            Failure::Stopped => tr("Stopped").into(),
            Failure::Offline => tr("No connection to the test server. Check the internet connection.").into(),
            Failure::Proxy => tr("The proxy does not let the test through.").into(),
            Failure::NoAnswer => tr("The test server does not answer. Try again later.").into(),
            Failure::Refused(status) => tr_args(
                "The test server refused the test (HTTP {status}). Try again later.",
                &[("status", &status.to_string())],
            ),
            Failure::Limited(Some(minutes)) => tr_args(
                "The test server limits how much can be tested. Try again in about {minutes} min (HTTP 429).",
                &[("minutes", &minutes.to_string())],
            ),
            Failure::Limited(None) => {
                tr("The test server limits how much can be tested. Try again in an hour (HTTP 429).").into()
            }
            Failure::Changed => tr("The test server gave an unexpected answer. This test may no longer work.").into(),
            Failure::Stalled => tr("Data stopped coming in the middle of the test. Check the network.").into(),
            Failure::Cut => tr("The connection broke in the middle of the test.").into(),
            Failure::TooSlow => tr("The connection is too slow to measure.").into(),
        }
    }
}

/// A test under way. Speeds are in Mbit/s, times in ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Live {
    pub phase: Phase,
    /// The speed right now.
    pub now: f64,
    /// How much of the whole test is over, 0..=1.
    pub part: f32,
    pub ping: Option<f64>,
    pub jitter: Option<f64>,
    pub down: Option<f64>,
    pub up: Option<f64>,
    pub used: u64,
}

/// What a finished or broken test measured.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub live: Live,
    pub colo: Option<String>,
    pub proxied: bool,
    pub failure: Option<Failure>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Idle,
    /// Paid or limited traffic: waits for the user's yes.
    Metered,
    Running(Live),
    Done(Entry),
    /// With what was measured before it broke.
    Failed(Failure, Live),
}

impl Stage {
    pub fn is_running(&self) -> bool {
        matches!(self, Stage::Running(_))
    }

    /// A report from the test; late ones, after a stop, change nothing.
    pub fn progress(&mut self, live: Live) -> bool {
        match self {
            Stage::Running(old) if *old != live => {
                *old = live;
                true
            }
            _ => false,
        }
    }

    /// The end of the test. `entry` makes a record of a complete one.
    pub fn finish(&mut self, outcome: Outcome, entry: impl FnOnce(&Outcome) -> Option<Entry>) -> Option<Entry> {
        if !self.is_running() {
            return None;
        }
        let made = if outcome.failure.is_none() { entry(&outcome) } else { None };
        *self = match (&made, outcome.failure) {
            (Some(entry), _) => Stage::Done(entry.clone()),
            (None, Some(Failure::Stopped)) => Stage::Idle,
            (None, failure) => Stage::Failed(failure.unwrap_or(Failure::TooSlow), outcome.live),
        };
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry { at: 1, down: 10.0, up: 5.0, ..Entry::default() }
    }

    #[test]
    fn a_test_runs_to_its_result() {
        let mut s = Stage::Running(Live::default());
        let live = Live { now: 5.0, ..Live::default() };
        assert!(s.progress(live) && !s.progress(live));
        assert_eq!(s.finish(Outcome::default(), |_| Some(entry())), Some(entry()));
        assert_eq!(s, Stage::Done(entry()));
    }

    #[test]
    fn reports_after_the_end_change_nothing() {
        for start in [Stage::Idle, Stage::Metered, Stage::Done(entry())] {
            let mut s = start.clone();
            assert!(!s.progress(Live { now: 5.0, ..Live::default() }));
            assert_eq!(s.finish(Outcome::default(), |_| Some(entry())), None);
            assert_eq!(s, start);
        }
    }

    #[test]
    fn a_failure_keeps_what_was_measured_and_is_never_a_result() {
        let live = Live { down: Some(50.0), ..Live::default() };
        let mut s = Stage::Running(live);
        let broken = Outcome { live, failure: Some(Failure::Limited(Some(60))), ..Outcome::default() };
        assert_eq!(s.finish(broken, |_| Some(entry())), None);
        assert_eq!(s, Stage::Failed(Failure::Limited(Some(60)), live));
        assert!(Failure::Refused(403).text().contains("403"));
        assert!(Failure::Limited(Some(60)).text().contains("60 min"));
        assert!(Failure::Limited(None).text().contains("an hour"));

        let mut s = Stage::Running(live);
        s.finish(Outcome::default(), |_| None);
        assert_eq!(s, Stage::Failed(Failure::TooSlow, Live::default()), "no number is not a result");
        let mut s = Stage::Running(live);
        s.finish(Outcome { failure: Some(Failure::Stopped), ..Outcome::default() }, |_| None);
        assert_eq!(s, Stage::Idle);
    }
}
