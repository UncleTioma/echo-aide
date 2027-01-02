//! What Echo knows about updates, without Windows, threads or clocks of its own: when to look, what is
//! offered, how far an installation is, and which news was already told. The news and the offer outlive a
//! restart in a small file.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::flow::{explain, validate_manifest_with_key, Step, TrustMode};
use super::key::UPDATE_PUBLIC_KEY;
use super::{is_newer_version, SignatureVerifier, UpdateError, UpdateManifest};
use crate::pill::PillKind;

/// Lives in the data folder.
pub const FILE: &str = "updates.json";

/// Late enough to stay out of the way of the start.
pub const FIRST_CHECK: Duration = Duration::from_secs(45);
pub const EVERY: Duration = Duration::from_secs(60 * 60);
/// After a check that got no answer.
pub const RETRY: Duration = Duration::from_secs(30 * 60);
/// The network needs a moment after sleep.
pub const AFTER_WAKE: Duration = Duration::from_secs(20);

/// When the automatic checks happen. `Instant` runs on through the sleep of the PC.
#[derive(Clone, Debug)]
pub struct Schedule {
    next: Option<Instant>,
    unanswered: bool,
}

impl Schedule {
    pub fn new(on: bool, now: Instant) -> Self {
        Self { next: on.then(|| now + FIRST_CHECK), unanswered: false }
    }

    /// Time to sleep before the next check; `None` = automatic checks are off.
    pub fn due_in(&self, now: Instant) -> Option<Duration> {
        self.next.map(|at| at.saturating_duration_since(now))
    }

    pub fn configure(&mut self, on: bool, now: Instant) {
        if on != self.next.is_some() {
            *self = Self::new(on, now);
        }
    }

    /// A check has ended, whoever asked for it.
    pub fn checked(&mut self, answered: bool, now: Instant) {
        self.unanswered = !answered;
        if let Some(at) = &mut self.next {
            *at = now + if answered { EVERY } else { RETRY };
        }
    }

    /// The PC is awake again: what became due in the meantime happens once the network is back.
    pub fn woke(&mut self, now: Instant) {
        let soon = now + AFTER_WAKE;
        if let Some(at) = self.next.as_mut().filter(|at| self.unanswered || **at < soon) {
            *at = soon;
        }
    }
}

/// What is going on right now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Work {
    #[default]
    Idle,
    /// Only while the user waits for it.
    Checking,
    CheckFailed(String),
    /// The server has no manifest: nothing is broken, nothing to do.
    NothingPublished,
    /// Percent.
    Downloading(u8),
    Verifying,
    /// Everything is ready, but a recording is under way.
    Waiting,
    /// The exe is swapped; the app has to quit so the handover can start the new one.
    Restarting,
    InstallFailed(String),
}

impl Work {
    pub fn is_installing(&self) -> bool {
        matches!(self, Work::Downloading(_) | Work::Verifying | Work::Waiting | Work::Restarting)
    }
}

/// What the screens show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub offer: Option<UpdateManifest>,
    pub work: Work,
    /// Unix seconds of the last answer of the server.
    pub checked_at: Option<i64>,
    /// The running version with its notes, when it came by an update.
    pub installed: Option<UpdateManifest>,
    /// It did not start here once; only the button in the settings offers it again.
    pub failed: Option<String>,
    /// It is what the server has now, so nothing is offered.
    pub skipped: bool,
}

/// News to tell once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    Available(String),
    Installed(String),
}

/// What the user is doing when there are news to tell.
#[derive(Clone, Copy, Debug)]
pub struct Moment {
    /// Echo shows a bar, and so hears of fullscreen programs itself.
    pub bar: bool,
    pub fullscreen: bool,
    /// `SHQueryUserNotificationState`.
    pub user_state: i32,
    /// Echo records or listens.
    pub recording: bool,
    /// Another program holds the microphone for a call.
    pub in_call: bool,
    /// Typing into the pill, or editing the bar.
    pub busy: bool,
    pub pill: PillKind,
}

impl Moment {
    /// News about Echo itself disturb nobody now; otherwise they wait.
    pub fn suits(&self) -> bool {
        // A locked screen or a fullscreen program; then a game and a presentation.
        let away = matches!(self.user_state, 1 | 2) && !self.bar || matches!(self.user_state, 3 | 4);
        let pill = matches!(self.pill, PillKind::Idle | PillKind::Update | PillKind::Timer);
        pill && !(away || self.fullscreen || self.recording || self.in_call || self.busy)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Memory {
    /// Where `offer` comes from; another server's offer is not this one's.
    url: String,
    offer: Option<UpdateManifest>,
    installed: Option<UpdateManifest>,
    /// The last version announced as available.
    told: String,
    /// The last version whose arrival is known to the user.
    running: String,
    /// The last version that was put in place of the program.
    tried: String,
    failed: Option<String>,
}

#[derive(Debug, Default)]
pub struct Desk {
    path: Option<PathBuf>,
    version: String,
    memory: Memory,
    /// The server confirmed the offer since the start.
    confirmed: bool,
    skipped: bool,
    work: Work,
    checked_at: Option<i64>,
}

impl Desk {
    /// `rolled_back`: the last update did not start and the previous version (this one) is back.
    pub fn open(
        path: Option<PathBuf>,
        version: &str,
        url: &str,
        rolled_back: bool,
        trust: TrustMode,
        verifier: &dyn SignatureVerifier,
    ) -> Self {
        Self::open_with_key(path, version, url, rolled_back, trust, verifier, UPDATE_PUBLIC_KEY)
    }

    pub fn open_with_key(
        path: Option<PathBuf>,
        version: &str,
        url: &str,
        rolled_back: bool,
        trust: TrustMode,
        verifier: &dyn SignatureVerifier,
        public_key: &[u8],
    ) -> Self {
        let mut memory: Memory = path
            .as_deref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if rolled_back {
            memory.failed = Some(std::mem::take(&mut memory.tried)).filter(|v| !v.is_empty() && v != version);
        }
        if memory.offer.as_ref().is_some_and(|m| m.version == version) {
            memory.installed = memory.offer.take();
        }
        if memory.url != url {
            memory.offer = None;
            memory.url = url.into();
        }
        let failed = memory.failed.clone();
        memory.offer = memory.offer.take().filter(|m| {
            is_newer_version(&m.version, version)
                && Some(&m.version) != failed.as_ref()
                && validate_manifest_with_key(m, trust, verifier, public_key).is_ok()
        });
        memory.installed = memory.installed.take().filter(|m| m.version == version);
        // Nothing to compare with on the first start; an older version is no news either.
        if memory.running.is_empty() || !is_newer_version(version, &memory.running) {
            memory.running = version.into();
        }
        let desk = Self { path, version: version.into(), memory, ..Self::default() };
        desk.save();
        desk
    }

    pub fn status(&self) -> Status {
        Status {
            offer: self.memory.offer.clone(),
            work: self.work.clone(),
            checked_at: self.checked_at,
            installed: self.memory.installed.clone(),
            failed: self.memory.failed.clone(),
            skipped: self.skipped,
        }
    }

    pub fn has_offer(&self) -> bool {
        self.memory.offer.is_some()
    }

    pub fn work(&self) -> &Work {
        &self.work
    }

    /// What was not told yet.
    pub fn news(&self) -> Option<News> {
        if self.memory.running != self.version {
            return Some(News::Installed(self.version.clone()));
        }
        let m = self.memory.offer.as_ref()?;
        let known = self.memory.told == m.version || self.memory.failed.as_ref() == Some(&m.version);
        (!known && !self.work.is_installing()).then(|| News::Available(m.version.clone()))
    }

    pub fn told(&mut self, news: &News) {
        match news {
            News::Available(v) => self.memory.told.clone_from(v),
            News::Installed(v) => self.memory.running.clone_from(v),
        }
        self.save();
    }

    pub fn set_url(&mut self, url: &str) {
        if self.memory.url != url && !self.work.is_installing() {
            self.memory.url = url.into();
            self.memory.offer = None;
            self.work = Work::Idle;
            (self.checked_at, self.skipped) = (None, false);
            self.save();
        }
    }

    /// The user pressed the button; automatic checks do not say that they look.
    pub fn asked(&mut self) {
        if !self.work.is_installing() {
            self.work = Work::Checking;
        }
    }

    /// The end of a check. An automatic one that failed changes nothing.
    pub fn answered(&mut self, asked: bool, now: i64, answer: &Result<Option<UpdateManifest>, UpdateError>) {
        if self.work.is_installing() {
            return;
        }
        let found = match answer {
            Ok(found) => found,
            Err(e) => {
                if asked {
                    self.work = match e {
                        UpdateError::NotFound(_) => Work::NothingPublished,
                        e => Work::CheckFailed(explain(e).into()),
                    };
                }
                return;
            }
        };
        self.checked_at = Some(now);
        self.confirmed = true;
        let same = |a: &Option<UpdateManifest>| a.as_ref().map(|m| &m.version) == found.as_ref().map(|m| &m.version);
        let unwanted = !asked
            && found.as_ref().is_some_and(|m| Some(&m.version) == self.memory.failed.as_ref())
            && !same(&self.memory.offer);
        self.skipped = unwanted;
        let offer = found.clone().filter(|_| !unwanted);
        // A failed installation stays in the card for as long as it is about the same release.
        if !(matches!(self.work, Work::InstallFailed(_)) && same(&self.memory.offer)) || asked {
            self.work = Work::Idle;
        }
        if self.memory.offer != offer {
            self.memory.offer = offer;
            self.save();
        }
    }

    /// An offer from before the restart must be confirmed by a check before it is installed.
    pub fn is_confirmed(&self) -> bool {
        self.confirmed
    }

    /// Starts the installation of the offer.
    pub fn install(&mut self) -> Option<UpdateManifest> {
        let m = self.memory.offer.clone().filter(|_| !self.work.is_installing())?;
        self.work = Work::Downloading(0);
        Some(m)
    }

    /// True if there is something new to show.
    pub fn step(&mut self, step: Step, recording: bool) -> bool {
        let work = match step {
            Step::Downloading(percent) => Work::Downloading(percent.min(100)),
            Step::Verifying => Work::Verifying,
            Step::Ready if recording => Work::Waiting,
            Step::Ready => Work::Verifying,
        };
        let changed = self.work != work;
        self.work = work;
        if step == Step::Ready && !recording {
            // Written before the swap: only then a rollback knows what failed.
            self.memory.tried = self.memory.offer.as_ref().map(|m| m.version.clone()).unwrap_or_default();
            self.save();
        }
        changed
    }

    pub fn installed(&mut self, result: &Result<(), UpdateError>) {
        self.work = match result {
            Ok(()) => Work::Restarting,
            Err(e) => Work::InstallFailed(explain(e).into()),
        };
    }

    /// The installation did not begin: the check before it ended without this release.
    pub fn stop(&mut self) {
        self.work = Work::Idle;
    }

    /// Without the file the news is told once more after a restart, nothing worse.
    fn save(&self) {
        let Some(path) = &self.path else { return };
        let _ = write(path, &self.memory);
    }
}

fn write(path: &Path, memory: &Memory) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(memory)?)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::super::flow;
    use super::super::verify::test_support::{sign_manifest, FakeVerifier, TEST_PUBLIC_KEY};
    use super::super::{hash_hex, CancelFlag, UpdateTransport};
    use super::*;
    use std::io::Write;

    const URL: &str = "https://example.com/latest.json";

    struct Server(Result<&'static str, UpdateError>);

    impl UpdateTransport for Server {
        fn get_bytes(&self, _: &str, _: &[(&str, &str)]) -> Result<Vec<u8>, UpdateError> {
            let version = self.0.clone()?;
            Ok(serde_json::to_vec(&manifest(version)).unwrap())
        }
        fn download(
            &self,
            _: &str,
            _: &[(&str, &str)],
            _: &mut dyn Write,
            _: &CancelFlag,
            _: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<Option<u64>, UpdateError> {
            unreachable!()
        }
    }

    fn manifest(version: &str) -> UpdateManifest {
        let mut m = UpdateManifest {
            version: version.into(),
            url: format!("https://example.com/{version}.exe"),
            sha256: hash_hex(version.as_bytes()),
            size_bytes: version.len() as u64,
            notes: format!("- notes of {version}"),
            ..Default::default()
        };
        sign_manifest(&mut m, &TEST_PUBLIC_KEY);
        m
    }

    /// One check against a server that offers `version`.
    fn look(desk: &mut Desk, asked: bool, version: &'static str) {
        if asked {
            desk.asked();
        }
        let answer = flow::check_with_key(
            &Server(Ok(version)),
            &FakeVerifier,
            &desk.version,
            URL,
            TrustMode::Signed,
            &TEST_PUBLIC_KEY,
        );
        desk.answered(asked, 1000, &answer);
    }

    fn look_offline(desk: &mut Desk, asked: bool, e: UpdateError) {
        if asked {
            desk.asked();
        }
        let answer = flow::check_with_key(
            &Server(Err(e)),
            &FakeVerifier,
            &desk.version,
            URL,
            TrustMode::Signed,
            &TEST_PUBLIC_KEY,
        );
        desk.answered(asked, 2000, &answer);
    }

    fn offline() -> UpdateError {
        UpdateError::Http("no route".into())
    }

    fn offered(desk: &Desk) -> Option<String> {
        desk.status().offer.map(|m| m.version)
    }

    struct TempFile(PathBuf);

    impl TempFile {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!("echo-desk-{label}-{}.json", std::process::id()));
            let _ = std::fs::remove_file(&path);
            Self(path)
        }
        fn start(&self, version: &str) -> Desk {
            Desk::open_with_key(
                Some(self.0.clone()),
                version,
                URL,
                false,
                TrustMode::Signed,
                &FakeVerifier,
                &TEST_PUBLIC_KEY,
            )
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn mins(n: u64) -> Duration {
        Duration::from_secs(n * 60)
    }

    #[test]
    fn looks_soon_after_the_start_and_then_every_hour() {
        let t0 = Instant::now();
        let mut s = Schedule::new(true, t0);
        assert_eq!(s.due_in(t0), Some(FIRST_CHECK));
        let mut now = t0 + FIRST_CHECK;
        assert_eq!(s.due_in(now), Some(Duration::ZERO));
        for _ in 0..3 {
            s.checked(true, now);
            assert_eq!(s.due_in(now), Some(EVERY));
            now += EVERY;
        }
        s.checked(false, now);
        assert_eq!(s.due_in(now), Some(RETRY), "no storm without a network");
        // The button counts too.
        s.checked(true, now + mins(5));
        assert_eq!(s.due_in(now + mins(5)), Some(EVERY));

        s.configure(false, now);
        assert_eq!(s.due_in(now), None);
        s.checked(true, now);
        s.woke(now);
        assert_eq!(s.due_in(now), None);
        s.configure(true, now);
        assert_eq!(s.due_in(now), Some(FIRST_CHECK));
        s.configure(true, now + mins(1));
        assert_eq!(s.due_in(now + mins(1)), Some(Duration::ZERO), "saving other settings does not postpone it");
    }

    #[test]
    fn looks_after_sleep_when_an_hour_has_passed() {
        let t0 = Instant::now();
        let mut s = Schedule::new(true, t0);
        s.checked(true, t0);
        s.woke(t0 + mins(10));
        assert_eq!(s.due_in(t0 + mins(10)), Some(mins(50)), "a short nap changes nothing");
        s.woke(t0 + mins(500));
        assert_eq!(s.due_in(t0 + mins(500)), Some(AFTER_WAKE));
        // The check that ran before the network came back is repeated.
        s.checked(false, t0 + mins(500));
        s.woke(t0 + mins(500));
        assert_eq!(s.due_in(t0 + mins(500)), Some(AFTER_WAKE));
    }

    #[test]
    fn a_silent_failure_keeps_the_offer() {
        let mut d = Desk::open_with_key(None, "0.51.0", URL, false, TrustMode::Signed, &FakeVerifier, &TEST_PUBLIC_KEY);
        look(&mut d, false, "0.52.0");
        let before = d.status();
        assert_eq!((offered(&d).as_deref(), before.checked_at), (Some("0.52.0"), Some(1000)));
        look_offline(&mut d, false, offline());
        look_offline(&mut d, false, UpdateError::NotFound("404".into()));
        assert_eq!(d.status(), before);

        look_offline(&mut d, true, offline());
        assert!(matches!(d.work(), Work::CheckFailed(_)));
        assert_eq!(offered(&d).as_deref(), Some("0.52.0"));
        look_offline(&mut d, true, UpdateError::NotFound("404".into()));
        assert_eq!(*d.work(), Work::NothingPublished);
        look(&mut d, false, "0.52.0");
        assert_eq!(*d.work(), Work::Idle, "a later answer clears the old error");
    }

    #[test]
    fn a_newer_release_replaces_the_offer_and_a_withdrawn_one_goes() {
        let mut d = Desk::open_with_key(None, "0.51.0", URL, false, TrustMode::Signed, &FakeVerifier, &TEST_PUBLIC_KEY);
        look(&mut d, false, "0.52.0");
        look(&mut d, false, "0.53.0");
        assert_eq!(offered(&d).as_deref(), Some("0.53.0"));
        look(&mut d, false, "0.52.0");
        assert_eq!(offered(&d).as_deref(), Some("0.52.0"));
        look(&mut d, false, "0.51.0");
        assert_eq!((offered(&d), d.news()), (None, None));
    }

    #[test]
    fn a_version_is_announced_once_even_over_restarts() {
        let file = TempFile::new("once");
        let mut d = file.start("0.51.0");
        assert_eq!(d.news(), None);
        look(&mut d, false, "0.52.0");
        // Not told yet: a restart in between does not lose it.
        let mut d = file.start("0.51.0");
        let news = d.news().unwrap();
        assert_eq!(news, News::Available("0.52.0".into()));
        d.told(&news);
        assert_eq!(d.news(), None);
        look(&mut d, false, "0.52.0");
        assert_eq!(d.news(), None);

        let mut d = file.start("0.51.0");
        assert_eq!((offered(&d).as_deref(), d.news()), (Some("0.52.0"), None), "the quiet mark stays");
        assert!(!d.is_confirmed());
        look(&mut d, false, "0.52.1");
        assert_eq!(d.news(), Some(News::Available("0.52.1".into())));

        let other = Desk::open_with_key(
            Some(file.0.clone()),
            "0.51.0",
            "https://example.org/latest.json",
            false,
            TrustMode::Signed,
            &FakeVerifier,
            &TEST_PUBLIC_KEY,
        );
        assert_eq!(offered(&other), None, "the offer of another server");
    }

    #[test]
    fn progress_and_waiting_for_a_recording() {
        let mut d = Desk::open_with_key(None, "0.51.0", URL, false, TrustMode::Signed, &FakeVerifier, &TEST_PUBLIC_KEY);
        assert!(d.install().is_none());
        look(&mut d, false, "0.52.0");
        assert_eq!(d.install().unwrap().version, "0.52.0");
        assert!(d.install().is_none(), "once at a time");
        assert_eq!(d.news(), None, "the user is already at it");
        assert!(d.step(Step::Downloading(42), false));
        assert!(!d.step(Step::Downloading(42), false), "nothing new to draw");
        look(&mut d, false, "0.51.0");
        look(&mut d, true, "0.53.0");
        assert_eq!((offered(&d).as_deref(), d.work()), (Some("0.52.0"), &Work::Downloading(42)));
        assert!(d.step(Step::Verifying, false));
        assert!(d.step(Step::Ready, true));
        assert_eq!(*d.work(), Work::Waiting);
        d.step(Step::Ready, false);
        d.installed(&Ok(()));
        assert_eq!(*d.work(), Work::Restarting);
    }

    #[test]
    fn a_failed_installation_can_be_repeated() {
        let mut d = Desk::open_with_key(None, "0.51.0", URL, false, TrustMode::Signed, &FakeVerifier, &TEST_PUBLIC_KEY);
        look(&mut d, false, "0.52.0");
        d.install();
        d.installed(&Err(offline()));
        look(&mut d, false, "0.52.0");
        assert!(matches!(d.work(), Work::InstallFailed(_)), "the silent check does not wipe the message");
        assert!(d.install().is_some());
        d.installed(&Err(offline()));
        look(&mut d, false, "0.53.0");
        assert_eq!(*d.work(), Work::Idle);
    }

    #[test]
    fn after_an_update_the_notes_are_there_and_the_news_is_told_once() {
        let file = TempFile::new("after");
        let mut d = file.start("0.51.0");
        look(&mut d, false, "0.52.0");
        d.install();
        d.step(Step::Ready, false);

        let mut d = file.start("0.52.0");
        let news = d.news().unwrap();
        assert_eq!(news, News::Installed("0.52.0".into()));
        assert_eq!(d.status().installed.unwrap().notes, "- notes of 0.52.0");
        assert_eq!(offered(&d), None);
        d.told(&news);
        let d = file.start("0.52.0");
        assert_eq!(d.news(), None);
        assert!(d.status().installed.is_some(), "the card can still be opened");

        // Installed by hand over the top: news without notes. An older version is no news.
        let d = file.start("0.53.0");
        assert_eq!((d.news(), d.status().installed), (Some(News::Installed("0.53.0".into())), None));
        assert_eq!(file.start("0.50.0").news(), None);
    }

    #[test]
    fn a_move_to_another_address_keeps_the_news_but_not_the_offer() {
        let new_url = "https://example.org/latest.json";
        let open = |file: &TempFile, version, url| {
            Desk::open_with_key(
                Some(file.0.clone()),
                version,
                url,
                false,
                TrustMode::Signed,
                &FakeVerifier,
                &TEST_PUBLIC_KEY,
            )
        };
        let file = TempFile::new("move");
        let mut d = file.start("0.51.0");
        look(&mut d, false, "0.52.0");
        d.told(&News::Available("0.52.0".into()));
        d.install();
        d.step(Step::Ready, false);
        // The new version has another default address.
        let mut d = open(&file, "0.52.0", new_url);
        let news = d.news().unwrap();
        assert_eq!(news, News::Installed("0.52.0".into()));
        assert_eq!(d.status().installed.unwrap().notes, "- notes of 0.52.0");
        assert_eq!(offered(&d), None);
        d.told(&news);

        // Found at the old address, not installed: gone until the new one confirms it, and told once.
        let file = TempFile::new("move-offer");
        let mut d = file.start("0.51.0");
        look(&mut d, false, "0.53.0");
        d.told(&News::Available("0.53.0".into()));
        let mut d = open(&file, "0.52.0", new_url);
        assert_eq!((offered(&d), d.news()), (None, Some(News::Installed("0.52.0".into()))));
        d.told(&News::Installed("0.52.0".into()));
        look(&mut d, false, "0.53.0");
        assert_eq!((offered(&d).as_deref(), d.news()), (Some("0.53.0"), None));

        // The new version did not start: the old one, back at the old address, still knows which.
        let file = TempFile::new("move-back");
        let mut d = file.start("0.51.0");
        look(&mut d, false, "0.52.0");
        d.install();
        d.step(Step::Ready, false);
        drop(open(&file, "0.52.0", new_url));
        let mut d = Desk::open_with_key(
            Some(file.0.clone()),
            "0.51.0",
            URL,
            true,
            TrustMode::Signed,
            &FakeVerifier,
            &TEST_PUBLIC_KEY,
        );
        look(&mut d, false, "0.52.0");
        assert_eq!((d.status().failed.as_deref(), offered(&d)), (Some("0.52.0"), None));
    }

    #[test]
    fn a_failed_version_is_offered_only_by_the_button() {
        let file = TempFile::new("failed");
        let mut d = file.start("0.51.0");
        look(&mut d, false, "0.52.0");
        d.install();
        d.step(Step::Ready, false);
        // The new version lived for a moment and touched the file.
        drop(file.start("0.52.0"));

        let mut d = Desk::open_with_key(
            Some(file.0.clone()),
            "0.51.0",
            URL,
            true,
            TrustMode::Signed,
            &FakeVerifier,
            &TEST_PUBLIC_KEY,
        );
        assert_eq!(d.status().failed.as_deref(), Some("0.52.0"));
        look(&mut d, false, "0.52.0");
        assert_eq!((offered(&d), d.news(), d.status().skipped), (None, None, true));
        let mut d = file.start("0.51.0");
        look(&mut d, false, "0.52.0");
        assert_eq!(offered(&d), None, "remembered");
        look(&mut d, true, "0.52.0");
        look(&mut d, false, "0.52.0");
        assert_eq!((offered(&d).as_deref(), d.news()), (Some("0.52.0"), None));
        look(&mut d, false, "0.52.1");
        assert_eq!(d.news(), Some(News::Available("0.52.1".into())));
    }

    #[test]
    fn news_wait_for_a_quiet_moment() {
        let calm = Moment {
            bar: true,
            fullscreen: false,
            user_state: 5,
            recording: false,
            in_call: false,
            busy: false,
            pill: PillKind::Idle,
        };
        assert!(calm.suits() && Moment { pill: PillKind::Timer, ..calm }.suits());
        for bad in [
            Moment { fullscreen: true, ..calm },
            Moment { user_state: 3, ..calm },
            Moment { user_state: 4, ..calm },
            Moment { user_state: 2, bar: false, ..calm },
            Moment { recording: true, ..calm },
            Moment { in_call: true, ..calm },
            Moment { busy: true, ..calm },
            Moment { pill: PillKind::Notification, ..calm },
            Moment { pill: PillKind::Answering, ..calm },
        ] {
            assert!(!bad.suits(), "{bad:?}");
        }
        // Nothing is marked as told while it waits.
        let mut d = Desk::open_with_key(None, "0.51.0", URL, false, TrustMode::Signed, &FakeVerifier, &TEST_PUBLIC_KEY);
        look(&mut d, false, "0.52.0");
        for _ in 0..3 {
            assert!(d.news().is_some());
        }
    }

    #[test]
    fn a_damaged_file_is_a_fresh_start() {
        let file = TempFile::new("damaged");
        std::fs::write(&file.0, b"{\"told\": 5").unwrap();
        let d = file.start("0.51.0");
        assert_eq!((d.news(), offered(&d)), (None, None));
    }

    #[test]
    fn remembered_unsigned_or_tampered_offer_in_updates_json_is_dropped() {
        let file = TempFile::new("remembered");
        let mut unsigned = manifest("0.52.0");
        unsigned.signature.clear();
        let mem = Memory { url: URL.into(), offer: Some(unsigned.clone()), ..Default::default() };
        std::fs::write(&file.0, serde_json::to_vec(&mem).unwrap()).unwrap();

        let d = Desk::open_with_key(
            Some(file.0.clone()),
            "0.51.0",
            URL,
            false,
            TrustMode::Signed,
            &FakeVerifier,
            &TEST_PUBLIC_KEY,
        );
        assert_eq!((offered(&d), d.news()), (None, None));

        // EnvOverride keeps it.
        std::fs::write(&file.0, serde_json::to_vec(&mem).unwrap()).unwrap();
        let d_env = Desk::open_with_key(
            Some(file.0.clone()),
            "0.51.0",
            URL,
            false,
            TrustMode::EnvOverride,
            &FakeVerifier,
            &TEST_PUBLIC_KEY,
        );
        assert_eq!(offered(&d_env).as_deref(), Some("0.52.0"));

        // Explicit check failure from InvalidSignature surfaces user-facing explanation.
        let mut d = file.start("0.51.0");
        d.asked();
        d.answered(true, 1000, &Err(UpdateError::InvalidSignature("bad".into())));
        assert_eq!(*d.work(), Work::CheckFailed(explain(&UpdateError::InvalidSignature("bad".into())).into()));
    }
}
