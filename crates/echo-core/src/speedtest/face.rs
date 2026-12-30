//! The bar widget: the last result with its age, or the test under way.

use super::{down_label, ms_text, speed_with_unit, up_label, Entry, Phase, Stage};
use crate::{
    bar_faces::age_text,
    i18n::{tr, tr_in},
};

/// Id of the widget in the bar layout.
pub const WIDGET: &str = "speedtest";
/// A result older than this is drawn dimmed.
const OLD_SECS: u64 = 3600;
/// The progress bar moves in this many steps.
const STEPS: f32 = 50.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    pub running: Option<Running>,
    pub last: Option<Last>,
    /// The newest test broke; `last` is from before it.
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    pub phase: Phase,
    /// The number of the moment without its unit.
    pub value: String,
    /// 0..=1
    pub part: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Last {
    pub down: f64,
    pub up: f64,
    pub ping: Option<f64>,
    pub age: u64,
}

impl Last {
    pub fn is_old(&self) -> bool {
        self.age >= OLD_SECS
    }
}

/// `0.94`, `9.4`, `94`, `941`, `1234`, `12k`: never more than four characters, so nothing on the bar moves
/// or gets cut.
pub fn short_speed(mbps: f64) -> String {
    if !mbps.is_finite() || mbps < 0.0 {
        "—".into()
    } else if mbps < 0.995 {
        format!("{mbps:.2}")
    } else if mbps < 9.95 {
        format!("{mbps:.1}")
    } else if mbps < 9999.5 {
        format!("{mbps:.0}")
    } else {
        format!("{:.0}k", mbps / 1000.0)
    }
}

/// `now` and the results are in unix seconds; `entries` go newest first.
pub fn face(stage: &Stage, entries: &[Entry], now: i64) -> Face {
    let running = match stage {
        Stage::Running(live) => Some(Running {
            phase: live.phase,
            value: match live.phase {
                Phase::Connecting => "…".into(),
                Phase::Ping => live.ping.map_or_else(|| "…".into(), |ms| format!("{ms:.0}")),
                Phase::Download | Phase::Upload => short_speed(live.now),
            },
            part: (live.part.clamp(0.0, 1.0) * STEPS).round() / STEPS,
        }),
        _ => None,
    };
    let last = entries.first().map(|e| Last {
        down: e.down,
        up: e.up,
        ping: e.ping,
        // The clock may have been set back since.
        age: u64::try_from(now.saturating_sub(e.at)).unwrap_or(0),
    });
    Face { running, last, failed: matches!(stage, Stage::Failed(..)) }
}

/// One word for the phase, for a line that has no room for more.
pub fn phase_word(phase: Phase) -> &'static str {
    match phase {
        Phase::Connecting => tr("Connecting…"),
        Phase::Ping => tr("Ping"),
        Phase::Download => down_label(),
        Phase::Upload => up_label(),
    }
}

impl Face {
    /// The tooltip and the name for screen readers. No live number: it would change under them.
    pub fn text(&self) -> String {
        let title = tr_in("widget", "Speed test");
        if let Some(run) = &self.running {
            return format!("{title}: {}", run.phase.text());
        }
        let mut out = title.to_string();
        if let Some(last) = &self.last {
            out = format!(
                "{title}, {}. {}: {}, {}: {}",
                age_text(last.age),
                down_label(),
                speed_with_unit(Some(last.down)),
                up_label(),
                speed_with_unit(Some(last.up)),
            );
            if last.ping.is_some() {
                out = format!("{out}, {}: {}", tr("Ping"), ms_text(last.ping));
            }
        }
        if self.failed {
            out = format!("{out}. {}", tr("The last test failed"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speedtest::{Failure, Live};

    fn entry(at: i64) -> Entry {
        Entry { at, down: 312.4, up: 94.2, ping: Some(12.4), ..Entry::default() }
    }

    #[test]
    fn nothing_yet_is_only_the_name() {
        let f = face(&Stage::Idle, &[], 100);
        assert_eq!((f.clone(), f.text().as_str()), (Face::default(), "Speed test"));
    }

    #[test]
    fn a_result_always_tells_its_age() {
        let f = face(&Stage::Idle, &[entry(1000), entry(1)], 1000 + 5 * 60);
        assert_eq!(f.text(), "Speed test, 5 min ago. Download: 312 Mbit/s, Upload: 94.2 Mbit/s, Ping: 12 ms");
        assert!(!f.last.unwrap().is_old());
        let f = face(&Stage::Done(entry(1000)), &[entry(1000)], 1000 + 3 * 86_400);
        assert!(f.text().contains("3 days ago") && f.last.unwrap().is_old());
        assert_eq!(face(&Stage::Idle, &[entry(1000)], 10).last.unwrap().age, 0, "the clock went back");
    }

    #[test]
    fn a_test_under_way_shows_its_phase_and_number() {
        let run = |phase, now, ping| {
            let live = Live { phase, now, ping, part: 0.333, ..Live::default() };
            face(&Stage::Running(live), &[entry(1)], 2)
        };
        let f = run(Phase::Download, 1234.4, Some(9.0));
        assert_eq!(f.text(), "Speed test: Measuring download…");
        assert_eq!(f.running, Some(Running { phase: Phase::Download, value: "1234".into(), part: 0.34 }));
        for (phase, now, ping, want) in [
            (Phase::Connecting, 0.0, None, "…"),
            (Phase::Ping, 0.0, None, "…"),
            (Phase::Ping, 0.0, Some(12.4), "12"),
            (Phase::Upload, 87.4, Some(12.4), "87"),
        ] {
            assert_eq!(run(phase, now, ping).running.unwrap().value, want);
        }
    }

    #[test]
    fn a_failure_keeps_the_last_good_result() {
        let broken = Stage::Failed(Failure::Offline, Live::default());
        let f = face(&broken, &[entry(1000)], 1060);
        assert!(f.failed && f.last.is_some());
        assert!(f.text().contains("1 min ago") && f.text().ends_with("The last test failed"), "{}", f.text());
        assert_eq!(face(&broken, &[], 1).text(), "Speed test. The last test failed");
    }

    #[test]
    fn numbers_on_the_bar_never_pass_four_characters() {
        for (v, want) in
            [(0.04, "0.04"), (9.94, "9.9"), (9.96, "10"), (941.4, "941"), (1234.0, "1234"), (12_400.0, "12k")]
        {
            assert_eq!(short_speed(v), want);
        }
        assert_eq!(short_speed(f64::NAN), "—");
        assert!(short_speed(crate::speedtest::measure::MAX_MBPS).chars().count() <= 4);
    }
}
