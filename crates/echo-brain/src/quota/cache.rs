//! Single-flight TTL cache for quota providers.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::{pick, unavailable, ClockFn, QuotaProvider, Snapshot};
use crate::http::CancelToken;

pub const DEFAULT_TTL_SECS: i64 = 60;
/// Good figures outlive a failed read this long; `updated_at` tells their age. Not Claude's: they
/// come from a file, and without them the user has disconnected.
pub const KEEP_GOOD_SECS: i64 = 30 * 60;

struct EntryState {
    fetching: bool,
    ready: bool,
    fetched_unix: i64,
    /// When `snapshot` was last an available one that the provider itself gave.
    good_unix: i64,
    snapshot: Snapshot,
}

struct CacheEntry {
    provider: Arc<dyn QuotaProvider>,
    keep_good: bool,
    state: Mutex<EntryState>,
    cv: Condvar,
}

pub struct QuotaCache {
    entries: BTreeMap<String, CacheEntry>,
    now_unix: ClockFn,
    lang: String,
}

impl QuotaCache {
    pub fn new(providers: BTreeMap<String, Arc<dyn QuotaProvider>>, now_unix: ClockFn, lang: &str) -> Self {
        let mut entries = BTreeMap::new();
        for (id, provider) in providers {
            entries.insert(
                id.clone(),
                CacheEntry {
                    provider,
                    keep_good: id != "claude",
                    state: Mutex::new(EntryState {
                        fetching: false,
                        ready: false,
                        fetched_unix: 0,
                        good_unix: 0,
                        snapshot: unavailable(&id, ""),
                    }),
                    cv: Condvar::new(),
                },
            );
        }
        Self { entries, now_unix, lang: lang.to_string() }
    }

    pub fn read(&self, id: &str, mut force: bool, cancel: &CancelToken) -> Snapshot {
        let Some(entry) = self.entries.get(id) else {
            return unavailable(id, pick(&self.lang, "Unknown provider", "Невідомий провайдер"));
        };
        let cancelled_snap = || unavailable(id, pick(&self.lang, "Quota request cancelled", "Запит квоти скасовано"));

        loop {
            if cancel.is_cancelled() {
                return cancelled_snap();
            }
            let Ok(mut guard) = entry.state.lock() else {
                return unavailable(id, "cache lock poisoned");
            };
            if guard.fetching {
                while guard.fetching {
                    if cancel.is_cancelled() {
                        return cancelled_snap();
                    }
                    let (next, _) =
                        entry.cv.wait_timeout(guard, Duration::from_millis(20)).unwrap_or_else(|e| e.into_inner());
                    guard = next;
                }
                // A concurrent fetch already produced a fresh snapshot.
                force = false;
                continue;
            }
            let now = (self.now_unix)();
            if !force && guard.ready && now.saturating_sub(guard.fetched_unix) < DEFAULT_TTL_SECS {
                return guard.snapshot.clone();
            }
            guard.fetching = true;
            drop(guard);

            let mut snap = entry.provider.fetch(cancel);
            let mut guard = entry.state.lock().unwrap_or_else(|e| e.into_inner());
            if !cancel.is_cancelled() {
                let now = (self.now_unix)();
                if snap.available {
                    guard.good_unix = now;
                } else if entry.keep_good
                    && guard.snapshot.available
                    && now.saturating_sub(guard.good_unix) < KEEP_GOOD_SECS
                {
                    snap = guard.snapshot.clone();
                }
                guard.snapshot = snap.clone();
                guard.fetched_unix = now;
                guard.ready = true;
            }
            guard.fetching = false;
            entry.cv.notify_all();
            drop(guard);

            if cancel.is_cancelled() {
                return cancelled_snap();
            }
            return snap;
        }
    }

    /// Returns only cached data; never triggers or blocks on a provider fetch.
    pub fn peek(&self, id: &str) -> Option<Snapshot> {
        let entry = self.entries.get(id)?;
        let guard = entry.state.lock().ok()?;
        guard.ready.then(|| guard.snapshot.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quota::make_window;
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
    use std::sync::mpsc;

    const TEST_NOW: i64 = 1_794_916_800;

    struct FnProvider<F: Fn(&CancelToken) -> Snapshot + Send + Sync>(F);
    impl<F: Fn(&CancelToken) -> Snapshot + Send + Sync> QuotaProvider for FnProvider<F> {
        fn fetch(&self, cancel: &CancelToken) -> Snapshot {
            (self.0)(cancel)
        }
    }

    #[test]
    fn cache_ttl_refresh_and_isolation_port_of_go_test() {
        for id in ["claude", "chatgpt", "gemini"] {
            let now = Arc::new(AtomicI64::new(TEST_NOW));
            let calls = Arc::new(AtomicUsize::new(0));
            let calls_c = calls.clone();
            let id_owned = id.to_string();
            let p: Arc<dyn QuotaProvider> = Arc::new(FnProvider(move |_| {
                calls_c.fetch_add(1, Ordering::SeqCst);
                Snapshot {
                    provider: id_owned.clone(),
                    plan: String::new(),
                    windows: vec![make_window("a", "A", 10.0, None, TEST_NOW)],
                    updated_at_unix: Some(TEST_NOW),
                    available: true,
                    error: String::new(),
                }
            }));
            let mut map = BTreeMap::new();
            map.insert(id.to_string(), p);
            let now_c = now.clone();
            let cache = QuotaCache::new(map, Arc::new(move || now_c.load(Ordering::SeqCst)), "en");

            let mut s = cache.read(id, false, &CancelToken::new());
            s.windows[0].id = "changed".into();
            assert_eq!(cache.read(id, false, &CancelToken::new()).windows[0].id, "a");
            assert_eq!(calls.load(Ordering::SeqCst), 1);

            now.store(TEST_NOW + DEFAULT_TTL_SECS - 1, Ordering::SeqCst);
            cache.read(id, false, &CancelToken::new());
            assert_eq!(calls.load(Ordering::SeqCst), 1);

            now.store(TEST_NOW + DEFAULT_TTL_SECS, Ordering::SeqCst);
            cache.read(id, false, &CancelToken::new());
            cache.read(id, true, &CancelToken::new());
            assert_eq!(calls.load(Ordering::SeqCst), 3);
        }
    }

    #[test]
    fn a_failed_read_keeps_the_last_good_figures_for_a_while() {
        let now = Arc::new(AtomicI64::new(TEST_NOW));
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_c = calls.clone();
        let p: Arc<dyn QuotaProvider> = Arc::new(FnProvider(move |_| {
            if calls_c.fetch_add(1, Ordering::SeqCst) > 0 {
                return unavailable("chatgpt", "HTTP 429");
            }
            let mut snap = unavailable("chatgpt", "");
            snap.available = true;
            snap.windows = vec![make_window("a", "A", 10.0, None, TEST_NOW)];
            snap
        }));
        let now_c = now.clone();
        let map = BTreeMap::from([("chatgpt".to_string(), p)]);
        let cache = QuotaCache::new(map, Arc::new(move || now_c.load(Ordering::SeqCst)), "en");
        let good = cache.read("chatgpt", false, &CancelToken::new());
        now.store(TEST_NOW + DEFAULT_TTL_SECS, Ordering::SeqCst);
        assert_eq!(cache.read("chatgpt", false, &CancelToken::new()), good);
        assert_eq!(cache.read("chatgpt", false, &CancelToken::new()), good);
        assert_eq!(calls.load(Ordering::SeqCst), 2, "the failure is not retried within the TTL");
        now.store(TEST_NOW + KEEP_GOOD_SECS, Ordering::SeqCst);
        assert!(!cache.read("chatgpt", false, &CancelToken::new()).available);
    }

    #[test]
    fn cache_cancellation_and_peek_during_fetch_port_of_go_test() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(Some(release_rx));
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_c = calls.clone();

        let p: Arc<dyn QuotaProvider> = Arc::new(FnProvider(move |_| {
            let n = calls_c.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 1 {
                let _ = started_tx.send(());
                if let Some(rx) = release_rx.lock().unwrap().take() {
                    let _ = rx.recv();
                }
            }
            unavailable("claude", "fixture unavailable")
        }));
        let mut map = BTreeMap::new();
        map.insert("claude".to_string(), p);
        let cache = Arc::new(QuotaCache::new(map, Arc::new(|| TEST_NOW), "en"));

        let fetch_cancel = CancelToken::new();
        let fetch_cancel_c = fetch_cancel.clone();
        let cache_c = cache.clone();
        let done = std::thread::spawn(move || cache_c.read("claude", false, &fetch_cancel_c));

        started_rx.recv().unwrap();
        // Peek must not block on an active network fetch.
        assert!(cache.peek("claude").is_none());

        // Cancelled waiter returns immediately without waiting for the fetcher.
        let cancelled_waiter = CancelToken::new();
        cancelled_waiter.cancel();
        assert!(!cache.read("claude", false, &cancelled_waiter).available);

        fetch_cancel.cancel();
        let _ = release_tx.send(());
        let _ = done.join().unwrap();
        assert!(cache.peek("claude").is_none(), "cancelled fetch must not poison cache");

        // Unavailable result is cached on normal completion.
        cache.read("claude", false, &CancelToken::new());
        cache.read("claude", false, &CancelToken::new());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
