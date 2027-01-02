//! The update thread: looks for releases by itself about once an hour and when asked, installs only when
//! asked. It sleeps otherwise.

use std::path::Path;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use echo_brain::update_http::UpdateHttp;
use echo_core::settings::Settings;
use echo_core::update::desk::{self, Desk, News, Schedule, Status, Work};
use echo_core::update::flow::{self, Step, TrustMode, ROLLBACK_MARKER};
use echo_core::update::{UpdateError, UpdateManifest};
use echo_platform::uiloop::{self, Event};
use echo_platform::{
    adopt, info,
    update::{self, ManifestVerifier},
    warn,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

enum Cmd {
    Check,
    Install,
    /// The switch, the manifest address, and whether `ECHO_UPDATE_URL` exempts it from signing.
    Configure(bool, String, TrustMode),
    Woke,
}

static TX: OnceLock<Sender<Cmd>> = OnceLock::new();
/// A recording is under way; the thread waits here for its end before it replaces the program.
static RECORDING: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

#[cfg(not(test))]
pub(super) fn with<R>(f: impl FnOnce(&mut Desk) -> R) -> R {
    static DESK: std::sync::LazyLock<Mutex<Desk>> = std::sync::LazyLock::new(Default::default);
    f(&mut DESK.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Tests run side by side, each with its own.
#[cfg(test)]
pub(super) fn with<R>(f: impl FnOnce(&mut Desk) -> R) -> R {
    thread_local!(static DESK: std::cell::RefCell<Desk> = Default::default());
    DESK.with_borrow_mut(f)
}

pub fn status() -> Status {
    with(|d| d.status())
}

pub fn has_offer() -> bool {
    with(|d| d.has_offer())
}

pub fn news() -> Option<News> {
    with(|d| d.news())
}

pub fn told(news: &News) {
    with(|d| d.told(news));
}

/// Changes the state and wakes the screens if that shows.
fn change(f: impl FnOnce(&mut Desk)) {
    let changed = with(|d| {
        let before = d.status();
        f(d);
        d.status() != before
    });
    if changed {
        uiloop::post(Event::WorkerReady);
    }
}

/// Without `start` (renders, tests) the requests below do nothing.
fn send(cmd: Cmd) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(cmd);
    }
}

pub fn check() {
    send(Cmd::Check);
}

pub fn install() {
    send(Cmd::Install);
}

/// The PC came back from sleep.
pub fn woke() {
    send(Cmd::Woke);
}

pub fn configure(settings: &Settings) {
    let (url, trust) = target(settings);
    send(Cmd::Configure(settings.auto_update_enabled, url, trust));
}

/// Dictation, a call or another recording: a restart would cut it off.
pub fn set_recording(on: bool) {
    let mut now = RECORDING.0.lock().unwrap_or_else(PoisonError::into_inner);
    if *now != on {
        *now = on;
        RECORDING.1.notify_all();
    }
}

pub fn recording() -> bool {
    *RECORDING.0.lock().unwrap_or_else(PoisonError::into_inner)
}

fn target(settings: &Settings) -> (String, TrustMode) {
    flow::server_target(std::env::var(flow::URL_ENV).ok().as_deref(), &settings.update_server_url)
}

/// Returns whether the last update was rolled back.
pub fn start(settings: &Settings, dir: &Path) -> bool {
    let (tx, rx) = channel();
    if TX.set(tx).is_err() {
        return false;
    }
    let rolled_back = std::fs::remove_file(dir.join(ROLLBACK_MARKER)).is_ok();
    let (auto, (url, trust)) = (settings.auto_update_enabled, target(settings));
    with(|d| *d = Desk::open(Some(dir.join(desk::FILE)), VERSION, &url, rolled_back, trust, &ManifestVerifier));
    if let Err(e) = std::thread::Builder::new().name("updater".into()).spawn(move || run(&rx, auto, url, trust)) {
        warn!("updater: {e}");
    }
    rolled_back
}

fn run(rx: &Receiver<Cmd>, auto: bool, mut url: String, mut trust: TrustMode) {
    if let Ok(exe) = std::env::current_exe() {
        flow::cleanup_leftovers(&exe);
        adopt::after_start(&exe, VERSION);
    }
    // Said once: the hourly check would repeat it for as long as it lasts.
    let mut last_error = String::new();
    let mut schedule = Schedule::new(auto, Instant::now());
    loop {
        let cmd = match schedule.due_in(Instant::now()) {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(c) => Some(c),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            },
        };
        match cmd {
            Some(Cmd::Woke) => schedule.woke(Instant::now()),
            Some(Cmd::Configure(on, address, next_trust)) => {
                schedule.configure(on, Instant::now());
                if address != url || next_trust != trust {
                    url = address;
                    trust = next_trust;
                    change(|d| d.set_url(&url));
                }
            }
            Some(Cmd::Install) => {
                if install_offer(&url, trust) {
                    // The app is on its way out.
                    return;
                }
            }
            Some(Cmd::Check) | None => {
                let asked = cmd.is_some();
                if asked {
                    change(Desk::asked);
                }
                let answer = flow::check(&UpdateHttp, &ManifestVerifier, VERSION, &url, trust);
                schedule
                    .checked(!matches!(answer, Err(ref e) if !matches!(e, UpdateError::NotFound(_))), Instant::now());
                let error = answer.as_ref().err().map(ToString::to_string).unwrap_or_default();
                if error != last_error && !error.is_empty() {
                    warn!("updater: {url}: {error}");
                }
                last_error = error;
                take(asked, &answer);
            }
        }
    }
}

fn take(asked: bool, answer: &Result<Option<UpdateManifest>, UpdateError>) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let before = with(|d| d.status().offer);
    change(|d| d.answered(asked, now, answer));
    let after = with(|d| d.status().offer);
    if let Some(m) = after.filter(|m| before.is_none_or(|b| b.version != m.version)) {
        info!("updater: {} is available", m.version);
    }
}

/// True when the new version is in place and only our quitting is missing.
fn install_offer(url: &str, trust: TrustMode) -> bool {
    let Some(mut m) = with(|d| d.status().offer) else { return false };
    let confirmed = with(|d| d.is_confirmed());
    change(|d| _ = d.install());
    if !confirmed {
        // Known from before the restart: it may have been replaced or withdrawn since.
        let answer = flow::check(&UpdateHttp, &ManifestVerifier, VERSION, url, trust);
        match &answer {
            Err(e) => {
                warn!("updater: {e}");
                change(|d| d.installed(&Err(e.clone())));
                return false;
            }
            Ok(found) => {
                let same = found.as_ref().filter(|f| f.version == m.version).cloned();
                change(Desk::stop);
                take(true, &answer);
                // Another release has other notes: the user decides again.
                let Some(same) = same else { return false };
                m = same;
                change(|d| _ = d.install());
            }
        }
    }
    info!("updater: installing {}", m.version);
    let done = std::env::current_exe()
        .map_err(|e| UpdateError::Io(e.to_string()))
        .and_then(|exe| update::install(&UpdateHttp, &m, &exe, trust, &mut on_step));
    if let Err(e) = &done {
        warn!("updater: {e}");
    }
    change(|d| d.installed(&done));
    with(|d| *d.work() == Work::Restarting)
}

fn on_step(step: Step) {
    if step == Step::Ready {
        let mut now = RECORDING.0.lock().unwrap_or_else(PoisonError::into_inner);
        while *now {
            change(|d| _ = d.step(step, true));
            now = RECORDING.1.wait(now).unwrap_or_else(PoisonError::into_inner);
        }
    }
    change(|d| _ = d.step(step, false));
}

/// A desk with `m` on offer, for renders and tests.
pub(super) fn sample(m: UpdateManifest, at: i64) -> Desk {
    let mut desk = Desk::open(None, VERSION, "", false, TrustMode::EnvOverride, &ManifestVerifier);
    desk.answered(true, at, &Ok(Some(m)));
    desk
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_recording_holds_the_restart_back() {
        set_recording(true);
        let (tx, rx) = channel();
        let worker = std::thread::spawn(move || {
            with(|d| {
                *d = sample(UpdateManifest { version: "9.9.9".into(), ..Default::default() }, 0);
                d.install();
            });
            on_step(Step::Ready);
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(200)).is_err(), "it must wait");
        set_recording(false);
        assert!(rx.recv_timeout(Duration::from_secs(10)).is_ok());
        worker.join().unwrap();
    }
}
