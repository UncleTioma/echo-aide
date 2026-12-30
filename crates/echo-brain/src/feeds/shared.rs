//! One cache per data folder for every reader of a public feed (bar, popups, chat, Spotlight):
//! answers are shared and kept on disk, a refused source is left alone (`Retry-After`, else a
//! doubling pause), a lost connection is tried again soon, and the last good value is served
//! meanwhile.

use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::http::{CancelToken, HttpError};

/// First pause after a refusal; doubles with every further one.
pub const FIRST_PAUSE: u64 = 60;
pub const LONGEST_PAUSE: u64 = 3600;
/// Pauses while the source is out of reach or broken (no answer, 5xx); the last one repeats.
pub const OUTAGE_PAUSES: [u64; 4] = [30, 60, 120, 300];
/// A `Retry-After` longer than this is not believed.
const LONGEST_RETRY_AFTER: u64 = 6 * 3600;

pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// `ttl`: answered from the cache without asking. `keep`: how old a value may still be shown
/// when the source cannot be asked. Seconds.
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub ttl: u64,
    pub keep: u64,
}

#[derive(Debug)]
pub struct Got<T> {
    pub value: T,
    pub timestamp: u64,
    pub age: u64,
    /// The source could not be asked, so this is an old value.
    pub stale: bool,
    /// Set when this very call asked and was refused: worth one log line.
    pub failed: Option<HttpError>,
    /// With `stale`: seconds until the source may be asked again.
    pub retry_in: Option<u64>,
}

#[derive(Debug)]
pub struct Failure {
    pub error: HttpError,
    /// False while the source is being left alone.
    pub asked: bool,
    /// Seconds until the source may be asked again; `None` after a cancelled read.
    pub retry_in: Option<u64>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    value: Option<Value>,
    timestamp: u64,
    /// What the value was asked for (coins, quote currencies).
    tags: BTreeSet<String>,
    blocked_until: u64,
    failures: u32,
    status: u16,
    reason: String,
}

#[derive(Default)]
struct State {
    loaded: bool,
    busy: bool,
    record: Record,
}

#[derive(Default)]
struct Slot {
    state: Mutex<State>,
    done: Condvar,
}

pub struct SharedFeeds {
    dir: PathBuf,
    now: Clock,
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    fresh: Mutex<Fresh>,
}

/// Keys answered since the last look, for a reader that wants to hear of them.
#[derive(Default)]
struct Fresh {
    notify: Option<fn()>,
    keys: BTreeSet<String>,
}

/// The source answered and said no, as opposed to being out of reach or broken.
fn refusal(status: u16) -> bool {
    (1..500).contains(&status)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The process-wide cache of the data folder `dir`.
pub fn in_dir(dir: &Path) -> Arc<SharedFeeds> {
    static ALL: OnceLock<Mutex<HashMap<PathBuf, Arc<SharedFeeds>>>> = OnceLock::new();
    let mut all = lock(ALL.get_or_init(Default::default));
    let now: Clock = Arc::new(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()));
    all.entry(dir.to_owned()).or_insert_with(|| Arc::new(SharedFeeds::new(dir, now))).clone()
}

impl SharedFeeds {
    pub fn new(dir: &Path, now: Clock) -> Self {
        Self { dir: dir.to_owned(), now, slots: Default::default(), fresh: Default::default() }
    }

    /// `notify` is called, on the asking thread, after every answer from a source.
    pub fn on_fresh(&self, notify: fn()) {
        lock(&self.fresh).notify = Some(notify);
    }

    /// The keys answered since the last call. Empty without [`Self::on_fresh`].
    pub fn take_fresh(&self) -> BTreeSet<String> {
        std::mem::take(&mut lock(&self.fresh).keys)
    }

    /// The network may be back (the PC woke, the user changed what is asked): pauses after
    /// no answer at all end now. What a server asked for stays.
    pub fn network_back(&self) {
        let slots: Vec<_> = lock(&self.slots).values().cloned().collect();
        for slot in slots {
            let record = &mut lock(&slot.state).record;
            if record.status == 0 {
                (record.failures, record.blocked_until) = (0, 0);
            }
        }
    }

    fn slot(&self, key: &str) -> Arc<Slot> {
        lock(&self.slots).entry(key.to_owned()).or_default().clone()
    }

    fn file(&self, key: &str) -> PathBuf {
        let name: String = key.chars().map(|c| if c.is_alphanumeric() || c == '-' { c } else { '_' }).collect();
        self.dir.join(format!("feed-{name}.json"))
    }

    fn load(&self, key: &str, state: &mut State) {
        if !state.loaded {
            state.loaded = true;
            if let Some(record) = std::fs::read(self.file(key)).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                state.record = record;
            }
        }
    }

    /// Best effort: a lost cache only costs one request.
    fn save(&self, key: &str, record: &Record) {
        let file = self.file(key);
        let temp = file.with_extension("tmp");
        if let Ok(bytes) = serde_json::to_vec(record) {
            let _ = std::fs::create_dir_all(&self.dir);
            if std::fs::write(&temp, bytes).is_ok() {
                let _ = std::fs::rename(&temp, &file);
            }
        }
    }

    /// The cached value, however old, without asking anyone.
    pub fn peek<T: DeserializeOwned>(&self, key: &str) -> Option<(T, u64)> {
        let slot = self.slot(key);
        let mut state = lock(&slot.state);
        self.load(key, &mut state);
        let value = serde_json::from_value(state.record.value.clone()?).ok()?;
        Some((value, (self.now)().saturating_sub(state.record.timestamp)))
    }

    /// `want` names what the caller needs; `fetch` is given that and everything asked for
    /// before, so that readers with different needs share one request. Concurrent callers of
    /// one `key` wait for a single request. `force` skips the freshness check, never the pause.
    pub fn get<T: Serialize + DeserializeOwned>(
        &self,
        key: &str,
        policy: Policy,
        want: &[String],
        force: bool,
        cancel: &CancelToken,
        fetch: impl FnOnce(&BTreeSet<String>) -> Result<T, HttpError>,
    ) -> Result<Got<T>, Failure> {
        let cancelled = || Failure { error: HttpError::Cancelled, asked: false, retry_in: None };
        let slot = self.slot(key);
        let mut state = lock(&slot.state);
        while state.busy {
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            state = slot.done.wait_timeout(state, Duration::from_millis(20)).unwrap_or_else(|e| e.into_inner()).0;
        }
        self.load(key, &mut state);
        let now = (self.now)();
        let record = &state.record;
        let covered = want.iter().all(|w| record.tags.contains(w));
        let age = now.saturating_sub(record.timestamp);
        let cached =
            |record: &Record| -> Option<T> { record.value.clone().and_then(|v| serde_json::from_value(v).ok()) };
        if covered && !force && now >= record.timestamp && age < policy.ttl {
            if let Some(value) = cached(record) {
                return Ok(Got { value, timestamp: record.timestamp, age, stale: false, failed: None, retry_in: None });
            }
        }
        let old = |record: &Record, failed: Option<HttpError>| -> Option<Got<T>> {
            let age = now.saturating_sub(record.timestamp);
            let value = cached(record).filter(|_| covered && age < policy.keep)?;
            let retry_in = Some(record.blocked_until.saturating_sub(now));
            Some(Got { value, timestamp: record.timestamp, age, stale: true, failed, retry_in })
        };
        let pause = record.blocked_until.saturating_sub(now);
        // A longer wait than any we set means the clock moved.
        if pause > 0 && pause <= LONGEST_RETRY_AFTER {
            return old(record, None).ok_or_else(|| {
                let error = match record.status {
                    0 => HttpError::Network(record.reason.clone()),
                    status => HttpError::Status { status, body: record.reason.clone(), retry_after: Some(pause) },
                };
                Failure { error, asked: false, retry_in: Some(pause) }
            });
        }
        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        let mut tags = record.tags.clone();
        tags.extend(want.iter().cloned());
        state.busy = true;
        drop(state);

        // Not under the lock: `peek` and other keys stay free while the network is slow.
        let answer = fetch(&tags);
        let mut state = lock(&slot.state);
        state.busy = false;
        slot.done.notify_all();
        let now = (self.now)();
        let record = &mut state.record;
        match answer {
            Ok(value) => {
                record.value = serde_json::to_value(&value).ok();
                record.timestamp = now;
                record.tags = tags;
                (record.failures, record.blocked_until) = (0, 0);
                self.save(key, record);
                drop(state);
                let notify = {
                    let mut fresh = lock(&self.fresh);
                    if fresh.notify.is_some() {
                        fresh.keys.insert(key.to_owned());
                    }
                    fresh.notify
                };
                if let Some(notify) = notify {
                    notify();
                }
                Ok(Got { value, timestamp: now, age: 0, stale: false, failed: None, retry_in: None })
            }
            Err(HttpError::Cancelled) => Err(cancelled()),
            Err(error) => {
                let (status, reason, asked_to_wait) = match &error {
                    HttpError::Status { status, retry_after, .. } => {
                        (*status, String::new(), retry_after.unwrap_or(0).min(LONGEST_RETRY_AFTER))
                    }
                    other => (0, other.to_string(), 0),
                };
                // An outage before a refusal says nothing about how patient the server is.
                let before = if refusal(status) == refusal(record.status) { record.failures } else { 0 };
                let pause = if refusal(status) {
                    (FIRST_PAUSE << before.min(16)).min(LONGEST_PAUSE)
                } else {
                    OUTAGE_PAUSES[(before as usize).min(OUTAGE_PAUSES.len() - 1)]
                }
                .max(asked_to_wait);
                record.failures = before.saturating_add(1);
                (record.status, record.reason) = (status, reason);
                record.blocked_until = now + pause;
                self.save(key, record);
                old(record, Some(error.clone())).ok_or(Failure { error, asked: true, retry_in: Some(pause) })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    const P: Policy = Policy { ttl: 300, keep: 86_400 };

    struct Rig {
        dir: PathBuf,
        now: Arc<AtomicU64>,
        calls: AtomicUsize,
    }

    impl Rig {
        fn new(name: &str) -> Rig {
            let dir = std::env::temp_dir().join(format!("echo-feeds-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Rig { dir, now: Arc::new(AtomicU64::new(1_000_000)), calls: Default::default() }
        }

        /// A fresh instance is what a restart sees.
        fn feeds(&self) -> SharedFeeds {
            let now = self.now.clone();
            SharedFeeds::new(&self.dir, Arc::new(move || now.load(Ordering::SeqCst)))
        }

        fn pass(&self, secs: u64) {
            self.now.fetch_add(secs, Ordering::SeqCst);
        }

        fn ask(&self, f: &SharedFeeds, answer: Result<u32, HttpError>) -> Result<Got<u32>, Failure> {
            f.get("k", P, &[], false, &CancelToken::new(), |_| {
                self.calls.fetch_add(1, Ordering::SeqCst);
                answer
            })
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn refused(retry_after: Option<u64>) -> Result<u32, HttpError> {
        Err(HttpError::Status { status: 429, body: "slow down".into(), retry_after })
    }

    #[test]
    fn a_restart_reads_the_disk_and_says_the_age_when_refused() {
        let rig = Rig::new("disk");
        assert_eq!(rig.ask(&rig.feeds(), Ok(7)).unwrap().value, 7);
        rig.pass(100);
        let got = rig.ask(&rig.feeds(), Ok(8)).unwrap();
        assert_eq!((got.value, got.age, got.stale, rig.calls()), (7, 100, false, 1));

        rig.pass(300);
        let feeds = rig.feeds();
        let got = rig.ask(&feeds, refused(None)).unwrap();
        assert_eq!((got.value, got.age, got.stale, got.failed.is_some()), (7, 400, true, true));
        // The pause survives a restart too, and says nothing again.
        let got = rig.ask(&rig.feeds(), Ok(8)).unwrap();
        assert_eq!((got.value, got.stale, got.failed.is_none(), rig.calls()), (7, true, true, 2));

        rig.pass(P.keep);
        let got = rig.ask(&feeds, refused(None));
        assert!(got.is_err(), "a day-old price is not shown");
    }

    #[test]
    fn retry_after_is_honoured_and_pauses_double() {
        let rig = Rig::new("pause");
        let f = rig.feeds();
        assert!(rig.ask(&f, refused(Some(500))).unwrap_err().asked);
        rig.pass(499);
        let e = rig.ask(&f, Ok(1)).unwrap_err();
        assert!(!e.asked && matches!(e.error, HttpError::Status { status: 429, retry_after: Some(1), .. }), "{e:?}");
        rig.pass(1);
        assert!(rig.ask(&f, refused(None)).unwrap_err().asked);
        // Second failure in a row: two minutes.
        rig.pass(FIRST_PAUSE * 2 - 1);
        assert!(!rig.ask(&f, Ok(1)).unwrap_err().asked);
        rig.pass(1);
        assert_eq!(rig.ask(&f, Ok(1)).unwrap().value, 1);
        assert_eq!(rig.calls(), 3);
    }

    #[test]
    fn a_lost_connection_is_tried_again_soon_and_never_slower_than_every_five_minutes() {
        let rig = Rig::new("outage");
        let f = rig.feeds();
        let lost = || Err(HttpError::Timeout);
        for pause in [30, 60, 120, 300, 300, 300] {
            let e = rig.ask(&f, lost()).unwrap_err();
            assert_eq!((e.asked, e.retry_in), (true, Some(pause)));
            rig.pass(pause - 1);
            let e = rig.ask(&f, Ok(1)).unwrap_err();
            assert_eq!((e.asked, e.retry_in), (false, Some(1)));
            rig.pass(1);
        }
        // The outage does not lengthen the first pause after a refusal, nor the other way round.
        assert_eq!(rig.ask(&f, refused(None)).unwrap_err().retry_in, Some(FIRST_PAUSE));
        rig.pass(FIRST_PAUSE);
        assert_eq!(rig.ask(&f, lost()).unwrap_err().retry_in, Some(30));
        // A broken server may still name its time.
        rig.pass(30);
        let busy = HttpError::Status { status: 503, body: String::new(), retry_after: Some(900) };
        assert_eq!(rig.ask(&f, Err(busy)).unwrap_err().retry_in, Some(900));
        rig.pass(900);
        assert!(rig.ask(&f, Ok(1)).is_ok());
        rig.pass(P.ttl);
        // A success starts the row over, and the old value names the time too.
        let got = rig.ask(&f, lost()).unwrap();
        assert_eq!((got.value, got.stale, got.retry_in), (1, true, Some(30)));
    }

    #[test]
    fn a_network_that_is_back_ends_the_outage_pause_but_not_a_refusal() {
        let rig = Rig::new("back");
        let f = rig.feeds();
        assert!(rig.ask(&f, Err(HttpError::Timeout)).is_err());
        f.network_back();
        assert!(rig.ask(&f, refused(Some(500))).unwrap_err().asked);
        f.network_back();
        assert!(!rig.ask(&f, Ok(1)).unwrap_err().asked);
        assert_eq!(rig.calls(), 2);
    }

    #[test]
    fn a_fresh_answer_is_announced_once() {
        static TOLD: AtomicUsize = AtomicUsize::new(0);
        let rig = Rig::new("fresh");
        let f = rig.feeds();
        f.on_fresh(|| {
            TOLD.fetch_add(1, Ordering::SeqCst);
        });
        assert!(rig.ask(&f, Err(HttpError::Timeout)).is_err());
        assert!(f.take_fresh().is_empty());
        rig.pass(30);
        rig.ask(&f, Ok(1)).unwrap();
        // From the cache: nothing new.
        rig.ask(&f, Ok(2)).unwrap();
        assert_eq!(TOLD.load(Ordering::SeqCst), 1);
        assert_eq!(f.take_fresh().into_iter().collect::<Vec<_>>(), ["k"]);
        assert!(f.take_fresh().is_empty());
    }

    #[test]
    fn a_cancelled_read_counts_against_nobody() {
        let rig = Rig::new("cancel");
        let f = rig.feeds();
        assert!(rig.ask(&f, Err(HttpError::Cancelled)).is_err());
        assert_eq!(rig.ask(&f, Ok(2)).unwrap().value, 2);
    }

    #[test]
    fn readers_share_one_request_and_later_ones_ask_for_the_union() {
        let rig = Rig::new("share");
        let f = rig.feeds();
        let want = |w: &str| vec![w.to_owned()];
        let calls = &rig.calls;
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let got = f.get("k", P, &want("btc"), false, &CancelToken::new(), |_| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(100));
                        Ok(5u32)
                    });
                    assert_eq!(got.unwrap().value, 5);
                });
            }
        });
        assert_eq!(rig.calls(), 1);
        f.get("k", P, &want("eth"), false, &CancelToken::new(), |tags| {
            assert_eq!(tags.iter().collect::<Vec<_>>(), ["btc", "eth"]);
            Ok(6u32)
        })
        .unwrap();
        let got = f.get::<u32>("k", P, &want("btc"), false, &CancelToken::new(), |_| panic!("cached"));
        assert_eq!(got.unwrap().value, 6);
    }
}
