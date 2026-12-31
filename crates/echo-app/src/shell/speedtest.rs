//! The internet speed test of the running app: one at a time, whoever asked for it. The network
//! popup shows it; `/speedtest` opens that popup, or, where no bar can show one, writes into the
//! command's own card.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use echo_brain::{http::CancelToken, speedtest as transfer};
use echo_core::{
    i18n::tr,
    speedtest::{
        colo_text, down_label, ms_text, speed_with_unit, traffic_text, up_label, via_text, Entry, Failure, History,
        Live, Outcome, Phase, Stage,
    },
    widgets::Update,
};
use echo_platform::{
    net_facts::{self, NetFacts},
    uiloop::{self, Event},
    warn,
};

type Measure = dyn Fn(&CancelToken, &dyn Fn(Live)) -> Outcome + Send + Sync;

pub struct SpeedTest {
    facts: fn() -> NetFacts,
    measure: Box<Measure>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    stage: Stage,
    history: History,
    /// Stops the test under way.
    cancel: Option<CancelToken>,
    /// Number of the test under way: a stopped one that still winds up says nothing any more.
    number: u64,
    /// The popup shows it, and ends it by closing.
    in_popup: bool,
    /// Started from the widget on this screen: a question about traffic has yet to be asked there.
    ask_on: Option<usize>,
    /// The failure was on screen in the popup.
    seen: bool,
    /// `history` holds what is on disk.
    loaded: bool,
    /// A bar is there to show the popup.
    popup: bool,
    /// The command wants the popup; `true`: also on a metered connection.
    asked: Option<bool>,
    changed: bool,
}

/// The speed test of the running app.
pub fn app() -> &'static Arc<SpeedTest> {
    static APP: OnceLock<Arc<SpeedTest>> = OnceLock::new();
    APP.get_or_init(|| Arc::new(SpeedTest::new(net_facts::read, Box::new(measure))))
}

/// The real server; never from a test run, that would be the user's traffic.
fn measure(cancel: &CancelToken, report: &dyn Fn(Live)) -> Outcome {
    if cfg!(test) || std::env::var_os("ECHO_TEST").is_some() {
        return Outcome { failure: Some(Failure::Offline), ..Default::default() };
    }
    transfer::run(&transfer::Options::default(), cancel, report)
}

impl SpeedTest {
    fn new(facts: fn() -> NetFacts, measure: Box<Measure>) -> Self {
        Self { facts, measure, state: Mutex::default() }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changed(mut state: MutexGuard<'_, State>) {
        state.changed = true;
        drop(state);
        uiloop::post(Event::WorkerReady);
    }

    /// False when one is already running. `confirmed`: also on a metered connection.
    pub fn start(self: &Arc<Self>, dir: &Path, confirmed: bool, in_popup: bool) -> bool {
        let mut state = self.state();
        if state.stage.is_running() {
            return false;
        }
        let cancel = CancelToken::new();
        state.number += 1;
        let number = state.number;
        state.stage = Stage::Running(Live::default());
        state.cancel = Some(cancel.clone());
        state.in_popup = in_popup;
        state.ask_on = None;
        state.seen = false;
        Self::changed(state);
        let (this, dir) = (self.clone(), dir.to_owned());
        let spawned = std::thread::Builder::new()
            .name("echo-speedtest".into())
            .spawn(move || this.work(&dir, number, &cancel, confirmed));
        if let Err(e) = spawned {
            warn!("speed test: cannot start: {e}");
            self.stop();
        }
        true
    }

    /// From the widget: it runs without the popup, which comes up only to ask about traffic.
    pub fn start_from_widget(self: &Arc<Self>, dir: &Path, screen: usize) {
        if self.start(dir, false, false) {
            self.state().ask_on = Some(screen);
        }
    }

    /// The screen where a test started from the widget waits for its answer; once.
    pub fn take_question(&self) -> Option<usize> {
        let mut state = self.state();
        if state.stage == Stage::Metered {
            state.ask_on.take()
        } else {
            None
        }
    }

    fn work(&self, dir: &Path, number: u64, cancel: &CancelToken, confirmed: bool) {
        let facts = (self.facts)();
        if facts.metered && !confirmed {
            let mut state = self.state();
            if state.number == number && state.stage.is_running() {
                state.stage = Stage::Metered;
                state.cancel = None;
                Self::changed(state);
            }
            return;
        }
        let outcome = (self.measure)(cancel, &|live| {
            let mut state = self.state();
            if state.number == number && state.stage.progress(live) {
                Self::changed(state);
            }
        });
        if let Some(why) = &outcome.failure {
            warn!("speed test: {why:?} while {:?}", outcome.live.phase);
        }
        let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let mut state = self.state();
        if state.number != number || !state.stage.is_running() {
            return;
        }
        state.cancel = None;
        if let Some(entry) = state.stage.finish(outcome, |o| Entry::new(o, &facts.link, facts.vpn, at)) {
            // Read again: the popup may never have been opened.
            let mut history = History::load(dir);
            history.add(entry);
            if let Err(e) = history.save(dir) {
                warn!("speed test: cannot save the result: {e}");
            }
            state.history = history;
            state.loaded = true;
        }
        Self::changed(state);
    }

    /// Ends the test, or its question, at once; its connections close with it.
    pub fn stop(&self) {
        let mut state = self.state();
        if let Some(cancel) = state.cancel.take() {
            cancel.cancel();
        }
        if matches!(state.stage, Stage::Running(_) | Stage::Metered) {
            state.stage = Stage::Idle;
            Self::changed(state);
        }
    }

    /// The popup is about to open: the last results, and no old ending but a failure that only the
    /// widget has told of.
    pub fn opened(&self, dir: &Path) {
        let history = History::load(dir);
        let mut state = self.state();
        match state.stage {
            Stage::Running(_) => {}
            // Closing the popup now answers no.
            Stage::Metered => state.in_popup = true,
            Stage::Failed(..) if !state.seen => {}
            _ => state.stage = Stage::Idle,
        }
        state.history = history;
        state.loaded = true;
    }

    /// The widget is on the bar: reads the last results once. True when they were read now.
    pub fn load_once(&self, dir: &Path) -> bool {
        if self.state().loaded {
            return false;
        }
        let history = History::load(dir);
        let mut state = self.state();
        state.history = history;
        state.loaded = true;
        true
    }

    /// The popup folds back into the widget, which goes on showing the test.
    pub fn leave_popup(&self) {
        let mut state = self.state();
        if state.stage.is_running() {
            state.in_popup = false;
        }
    }

    /// Closing the popup would end a test.
    pub fn held_by_popup(&self) -> bool {
        let state = self.state();
        state.in_popup && state.stage.is_running()
    }

    pub fn clear(&self, dir: &Path) {
        let mut state = self.state();
        state.history = History::default();
        if let Err(e) = state.history.save(dir) {
            warn!("speed test: cannot clear the results: {e}");
        }
        Self::changed(state);
    }

    pub fn view(&self) -> (Stage, Vec<Entry>) {
        let state = self.state();
        (state.stage.clone(), state.history.entries.clone())
    }

    pub fn take_changed(&self) -> bool {
        std::mem::take(&mut self.state().changed)
    }

    /// Every turn of the bar: whether it can show the popup, and whether it does. A popup that is
    /// gone takes its test with it, and a failure it has shown.
    pub fn sync_popup(&self, can_show: bool, open: bool) {
        let mut state = self.state();
        state.popup = can_show;
        let left = state.in_popup && !open && matches!(state.stage, Stage::Running(_) | Stage::Metered);
        if matches!(state.stage, Stage::Failed(..)) {
            if open {
                state.seen = true;
            } else if state.seen {
                state.stage = Stage::Idle;
                return Self::changed(state);
            }
        }
        drop(state);
        if left {
            self.stop();
        }
    }

    /// The command asks for the popup; false when there is no bar to show it.
    pub fn ask_popup(&self, confirmed: bool) -> bool {
        let mut state = self.state();
        if !state.popup {
            return false;
        }
        state.asked = Some(confirmed);
        Self::changed(state);
        true
    }

    pub fn take_asked(&self) -> Option<bool> {
        self.state().asked.take()
    }

    /// The test inside a command's card, on the card's own thread.
    pub fn run_in_card(
        self: &Arc<Self>,
        dir: &Path,
        confirmed: bool,
        stopped: &dyn Fn() -> bool,
        emit: &dyn Fn(Update),
    ) {
        if !self.start(dir, confirmed, false) {
            return emit(Update::RunFailed(tr("A speed test is already running").into()));
        }
        let mut said = None::<Phase>;
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if stopped() {
                self.stop();
            }
            match self.view().0 {
                Stage::Running(live) => {
                    if said != Some(live.phase) {
                        said = Some(live.phase);
                        emit(Update::Line(live.phase.text().into()));
                    }
                }
                Stage::Idle => return emit(Update::Exit { code: 0, stopped: true }),
                Stage::Metered => {
                    self.stop();
                    emit(Update::Line(metered_text().into()));
                    emit(Update::Line(tr("To run it anyway, type /speedtest now").into()));
                    return emit(Update::Exit { code: 0, stopped: true });
                }
                Stage::Failed(why, live) => {
                    // What was measured before that is still good.
                    if live.down.is_some() {
                        emit(Update::Line(format!("{}: {}", down_label(), speed_with_unit(live.down))));
                    }
                    if live.ping.is_some() {
                        emit(Update::Line(ping_line(live.ping, live.jitter)));
                    }
                    return emit(Update::RunFailed(why.text()));
                }
                Stage::Done(entry) => {
                    result_lines(&entry).into_iter().for_each(|line| emit(Update::Line(line)));
                    return emit(Update::Exit { code: 0, stopped: false });
                }
            }
        }
    }
}

pub fn metered_text() -> &'static str {
    tr("Windows marks this connection as metered. A test may use up to 600 MB of traffic.")
}

fn ping_line(ping: Option<f64>, jitter: Option<f64>) -> String {
    format!("{}: {} · {}: {}", tr("Ping"), ms_text(ping), tr("Jitter"), ms_text(jitter))
}

fn result_lines(e: &Entry) -> Vec<String> {
    let mut lines = vec![
        format!("{}: {}", down_label(), speed_with_unit(Some(e.down))),
        format!("{}: {}", up_label(), speed_with_unit(Some(e.up))),
        ping_line(e.ping, e.jitter),
    ];
    lines.extend(e.colo.as_deref().map(|c| format!("{} {}", tr("Server:"), colo_text(c))));
    lines.push(format!("{} · {}", e.network, traffic_text(e.used)));
    lines.extend(via_text(e.proxy, e.vpn).map(str::to_string));
    lines.push(tr("Ping is measured over HTTP").into());
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::speedtest::Link;
    use std::cell::RefCell;
    use std::time::Instant;

    fn good() -> Outcome {
        let live = Live { down: Some(94.0), up: Some(41.0), ping: Some(12.0), used: 90_000_000, ..Default::default() };
        Outcome { live, colo: Some("KBP".into()), ..Default::default() }
    }

    fn plain() -> NetFacts {
        NetFacts { link: Link::Ethernet, ..Default::default() }
    }

    fn metered() -> NetFacts {
        NetFacts { metered: true, ..plain() }
    }

    /// Runs until it is stopped.
    fn endless(cancel: &CancelToken, report: &dyn Fn(Live)) -> Outcome {
        while !cancel.is_cancelled() {
            report(Live { phase: Phase::Download, ..Default::default() });
            std::thread::sleep(Duration::from_millis(5));
        }
        Outcome { failure: Some(Failure::Stopped), ..Default::default() }
    }

    fn dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-speedtest-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wait(test: &SpeedTest, until: impl Fn(&Stage) -> bool) -> Stage {
        let started = Instant::now();
        loop {
            let stage = test.view().0;
            if until(&stage) {
                return stage;
            }
            assert!(started.elapsed() < Duration::from_secs(5), "{stage:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_result_is_kept_and_can_be_cleared() {
        let dir = dir("kept");
        let test = Arc::new(SpeedTest::new(plain, Box::new(|_, _| good())));
        assert!(test.start(&dir, false, true));
        let Stage::Done(entry) = wait(&test, |s| matches!(s, Stage::Done(_))) else { unreachable!() };
        assert_eq!((entry.down, entry.network.as_str()), (94.0, "Ethernet"));
        assert_eq!(test.view().1, [entry]);
        assert_eq!(History::load(&dir).entries.len(), 1);
        test.opened(&dir);
        assert_eq!((test.view().0, test.view().1.len()), (Stage::Idle, 1));
        test.clear(&dir);
        assert!(test.view().1.is_empty() && History::load(&dir).entries.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_metered_connection_is_asked_about_first() {
        let dir = dir("metered");
        let test = Arc::new(SpeedTest::new(metered, Box::new(|_, _| good())));
        test.start(&dir, false, true);
        wait(&test, |s| *s == Stage::Metered);
        assert!(History::load(&dir).entries.is_empty(), "nothing ran");
        test.start(&dir, true, true);
        wait(&test, |s| matches!(s, Stage::Done(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_at_a_time_and_closing_the_popup_ends_it() {
        let dir = dir("one");
        let test = Arc::new(SpeedTest::new(plain, Box::new(endless)));
        assert!(test.start(&dir, false, true));
        assert!(!test.start(&dir, false, true), "one at a time");
        wait(&test, |s| matches!(s, Stage::Running(l) if l.phase == Phase::Download));
        let cancel = test.state().cancel.clone().unwrap();
        test.sync_popup(true, true);
        assert!(test.view().0.is_running());
        test.sync_popup(true, false);
        assert!(cancel.is_cancelled());
        assert_eq!(test.view().0, Stage::Idle);
        // A new one may start while the old one winds up, and hears nothing from it.
        assert!(test.start(&dir, false, false));
        std::thread::sleep(Duration::from_millis(50));
        assert!(test.view().0.is_running());
        // Not the popup's, so the popup does not end it.
        test.sync_popup(true, false);
        assert!(test.view().0.is_running());
        test.stop();
        assert!(History::load(&dir).entries.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_test_from_the_widget_runs_without_the_popup() {
        let dir = dir("widget");
        let test = Arc::new(SpeedTest::new(plain, Box::new(endless)));
        test.start_from_widget(&dir, 0);
        wait(&test, |s| matches!(s, Stage::Running(l) if l.phase == Phase::Download));
        assert_eq!(test.take_question(), None);
        // The popup may come and go meanwhile.
        test.opened(&dir);
        test.sync_popup(true, true);
        assert!(!test.held_by_popup());
        test.sync_popup(true, false);
        assert!(test.view().0.is_running());
        test.stop();
        assert_eq!(test.view().0, Stage::Idle);
        // One of the popup's goes on when a click on the widget closes it.
        test.start(&dir, false, true);
        test.sync_popup(true, true);
        assert!(test.held_by_popup());
        test.leave_popup();
        test.sync_popup(true, false);
        assert!(test.view().0.is_running());
        test.stop();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_widget_asks_about_traffic_in_the_popup() {
        let dir = dir("widget-metered");
        let test = Arc::new(SpeedTest::new(metered, Box::new(|_, _| good())));
        test.start_from_widget(&dir, 1);
        wait(&test, |s| *s == Stage::Metered);
        assert_eq!((test.take_question(), test.take_question()), (Some(1), None));
        test.opened(&dir);
        assert_eq!(test.view().0, Stage::Metered, "the question is there");
        test.sync_popup(true, true);
        test.sync_popup(true, false);
        assert_eq!(test.view().0, Stage::Idle, "closing it says no");
        assert!(History::load(&dir).entries.is_empty(), "nothing ran");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_failure_stays_until_the_popup_has_shown_it() {
        let dir = dir("widget-failed");
        let refused = Outcome { failure: Some(Failure::Limited(None)), ..good() };
        let test = Arc::new(SpeedTest::new(plain, Box::new(move |_, _| refused.clone())));
        test.start_from_widget(&dir, 0);
        let failed = |s: &Stage| matches!(s, Stage::Failed(..));
        wait(&test, failed);
        test.sync_popup(true, false);
        test.opened(&dir);
        test.sync_popup(true, true);
        assert!(failed(&test.view().0), "the popup tells why");
        test.sync_popup(true, false);
        assert_eq!(test.view().0, Stage::Idle);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_last_results_are_read_once_after_a_restart() {
        let mut layout = echo_core::settings::BarLayout::default();
        layout.entries.clear();
        assert!(!crate::shell::popups::SpeedCard::needs_history(&layout, false));
        assert!(crate::shell::popups::SpeedCard::needs_history(&layout, true), "the hub alone must load history");

        let dir = dir("widget-restart");
        let first = Arc::new(SpeedTest::new(plain, Box::new(|_, _| good())));
        first.start(&dir, false, false);
        wait(&first, |s| matches!(s, Stage::Done(_)));
        assert!(!first.load_once(&dir), "known already");
        let again = SpeedTest::new(plain, Box::new(endless));
        assert!(again.view().1.is_empty());
        assert!(again.load_once(&dir) && !again.load_once(&dir));
        assert_eq!((again.view().0, again.view().1), (Stage::Idle, first.view().1));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_command_gets_the_popup_only_from_a_bar() {
        let test = SpeedTest::new(plain, Box::new(endless));
        assert!(!test.ask_popup(false));
        assert_eq!(test.take_asked(), None);
        test.sync_popup(true, false);
        assert!(test.ask_popup(true));
        assert_eq!((test.take_asked(), test.take_asked()), (Some(true), None));
    }

    #[test]
    fn a_card_tells_the_result_the_question_and_the_stop() {
        let dir = dir("card");
        let said = |test: &Arc<SpeedTest>, stopped: bool| {
            let got = RefCell::new(Vec::new());
            test.run_in_card(&dir, false, &|| stopped, &|u| got.borrow_mut().push(u));
            got.into_inner()
        };
        let got = said(&Arc::new(SpeedTest::new(plain, Box::new(|_, _| good()))), false);
        assert!(got.contains(&Update::Line("Download: 94.0 Mbit/s".into())), "{got:?}");
        assert_eq!(got.last(), Some(&Update::Exit { code: 0, stopped: false }));
        let got = said(&Arc::new(SpeedTest::new(metered, Box::new(|_, _| good()))), false);
        assert!(got.iter().any(|u| matches!(u, Update::Line(l) if l.contains("/speedtest now"))), "{got:?}");
        let got = said(&Arc::new(SpeedTest::new(plain, Box::new(endless))), true);
        assert_eq!(got.last(), Some(&Update::Exit { code: 0, stopped: true }));
        let refused = Outcome { failure: Some(Failure::Limited(None)), ..good() };
        let got = said(&Arc::new(SpeedTest::new(plain, Box::new(move |_, _| refused.clone()))), false);
        assert!(matches!(got.last(), Some(Update::RunFailed(e)) if e.contains("429")), "{got:?}");
        assert!(got.contains(&Update::Line("Download: 94.0 Mbit/s".into())), "{got:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
