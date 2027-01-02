//! Workers that read what the bar's live widgets show. The app asks only while the bar is visible.

use super::quota_sources;
use echo_brain::{
    feeds::{
        currency,
        rates::{self, Endpoints},
        shared::{self, Failure, Got, SharedFeeds},
    },
    http::{CancelToken, HttpClient, HttpConfig, HttpError},
    quota::cache::QuotaCache,
};
use echo_core::{
    bar_faces::Crypto,
    bar_faces::{gpu_load, Failed, Needs, Readings, Schedule},
    i18n,
    settings::Settings,
};
use echo_platform::{
    bar_metrics, hardware,
    uiloop::{post, Event},
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU8, Ordering},
        mpsc, Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub trait Source: Send + 'static {
    /// Fills the fields of `out` that `needs` names.
    fn read(&mut self, needs: Needs, out: &mut Readings);
}

/// A counter delta over a longer gap (the bar was hidden) says nothing about now.
const STALE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Local {
    cpu: Option<(Instant, u64, u64)>,
    net: Option<(Instant, u64, u64)>,
    gpu: Option<(Instant, bar_metrics::GpuMeter)>,
}

impl Source for Local {
    fn read(&mut self, needs: Needs, out: &mut Readings) {
        let now = Instant::now();
        if needs.cpu {
            if let Some((idle, total)) = hardware::times() {
                out.cpu = self.cpu.filter(|p| now - p.0 < STALE && total > p.2).map(|(_, idle0, total0)| {
                    100.0 * (1.0 - idle.saturating_sub(idle0) as f64 / (total - total0) as f64).clamp(0.0, 1.0)
                });
                self.cpu = Some((now, idle, total));
            }
        }
        if needs.ram {
            out.ram = hardware::memory().filter(|m| m.1 > 0).map(|(used, total)| 100.0 * used as f64 / total as f64);
        }
        if needs.detail {
            out.ram_bytes = hardware::memory();
            out.cores = std::thread::available_parallelism().ok().map(|n| n.get());
            out.disks = hardware::disks();
        }
        if needs.net {
            if let Some((down, up)) = bar_metrics::net_octets() {
                let delta = self.net.filter(|p| now - p.0 < STALE);
                let rate = |new: u64, old: u64, secs: f64| new.saturating_sub(old) as f64 / secs.max(0.1);
                out.down = delta.map(|p| rate(down, p.1, (now - p.0).as_secs_f64()));
                out.up = delta.map(|p| rate(up, p.2, (now - p.0).as_secs_f64()));
                self.net = Some((now, down, up));
            }
        }
        if needs.gpu {
            let meter = self.gpu.take().filter(|g| now - g.0 < STALE).map(|g| g.1);
            let fresh = meter.is_none();
            if let Some(mut meter) = meter.or_else(bar_metrics::GpuMeter::new) {
                // A new meter only has its baseline.
                out.gpu =
                    (!fresh).then(|| meter.read()).flatten().map(|s| gpu_load(s.iter().map(|(n, v)| (n.as_str(), *v))));
                self.gpu = Some((now, meter));
            }
        }
    }
}

/// Ping, quotas and currency. The quotas are asked through [`quota_sources`].
struct Remote {
    /// `None` outside tests: the process-wide cache for the current language.
    quotas: Option<Arc<QuotaCache>>,
    /// Bit per provider: the next read skips the cache.
    forced: Arc<AtomicU8>,
    settings: Settings,
    client: HttpClient,
    cancel: CancelToken,
    /// Public rates, shared with the chat and kept on disk.
    feeds: Arc<SharedFeeds>,
    ends: Endpoints,
}

/// The bank rate the bar shows: the provider and the two currencies.
fn rate_wanted(s: &Settings) -> (String, String, String) {
    let (base, quote) = if !s.currency_base.trim().is_empty() && !s.currency_quote.trim().is_empty() {
        (s.currency_base.as_str(), s.currency_quote.as_str())
    } else if let Some((b, q)) = s.currency_pairs.first().and_then(|p| p.split_once('/')) {
        (b, q)
    } else {
        ("USD", "UAH")
    };
    let config = currency::Config::new(&s.currency_provider, base, quote, &s.crypto_coin, &s.crypto_quote);
    let (from, to) = config.pair("", "", false);
    (config.provider, from, to)
}

/// The answer has no such coin or currency: a later one may (a coin's id could not be looked up).
const NOT_THERE: Failed = Failed { retry_in: Duration::from_secs(300), offline: false };

impl Remote {
    /// The price with its age if it is an old one, and the failure if there was one.
    fn crypto(&self) -> (Option<(Crypto, Option<u64>)>, Option<Failed>) {
        let s = &self.settings;
        let coin = if s.crypto_coin.trim().is_empty() {
            s.crypto_coins.first().map(String::as_str).unwrap_or("BTC")
        } else {
            s.crypto_coin.as_str()
        };
        let config =
            currency::Config::new(&s.currency_provider, &s.currency_base, &s.currency_quote, coin, &s.crypto_quote);
        let (from, to) = config.pair("", "", true);
        let (symbols, quotes) = crypto_wanted(s, &from, &to);
        let asked = rates::crypto(&self.feeds, &self.client, &self.ends, &symbols, &quotes, false, &self.cancel);
        let got = match asked {
            Ok((_, got)) => got,
            Err(f) => return (None, refused("crypto", &f)),
        };
        let failed = note("crypto", &got);
        match currency::convert_crypto(&got.value, 1.0, &from, &to, &[]) {
            Ok(c) => {
                let age = got.stale.then_some(got.age);
                let crypto = Crypto { coin: c.from, price: c.rate, quote: c.to, change: c.change_24h_percent };
                (Some((crypto, age)), failed)
            }
            Err(e) => {
                echo_platform::warn!("bar crypto: {e}");
                (None, failed.or(Some(NOT_THERE)))
            }
        }
    }

    fn rate(&self) -> (Option<(String, f64, String)>, Option<Failed>) {
        let (provider, from, to) = rate_wanted(&self.settings);
        let asked = rates::fiat(&self.feeds, &self.client, &self.ends, &provider, &from, &self.cancel);
        let got = match asked {
            Ok(got) => got,
            Err(f) => return (None, refused("currency", &f)),
        };
        let failed = note("currency", &got);
        match currency::convert(&got.value, 1.0, &from, &to) {
            Ok(c) => (Some((c.from, c.result, c.to)), failed),
            Err(e) => {
                echo_platform::warn!("bar currency: {e}");
                (None, failed.or(Some(NOT_THERE)))
            }
        }
    }
}

/// The coins and quote currencies one crypto question needs. The bar and the converter ask
/// for the same set, so they share one request.
pub(crate) fn crypto_wanted(s: &Settings, from: &str, to: &str) -> (Vec<String>, Vec<String>) {
    let mut symbols = vec![from.to_owned(), to.to_owned(), s.crypto_coin.clone()];
    symbols.extend(s.crypto_coins.iter().cloned());
    let mut quotes = vec![to.to_owned()];
    quotes.extend(
        [from.to_owned(), s.crypto_quote.clone()]
            .into_iter()
            .filter(|q| currency::FIAT_CODES.iter().any(|f| f.eq_ignore_ascii_case(q))),
    );
    (symbols, quotes)
}

fn failed(retry_in: Option<u64>, offline: bool) -> Option<Failed> {
    retry_in.map(|secs| Failed { retry_in: Duration::from_secs(secs.max(1)), offline })
}

/// One line per request that was really made and failed. An old value is a failure too.
fn note<T>(what: &str, got: &Got<T>) -> Option<Failed> {
    if let Some(e) = &got.failed {
        echo_platform::warn!("bar {what}: {e} (showing a value {} s old)", got.age);
    }
    failed(got.retry_in, false)
}

fn refused(what: &str, failure: &Failure) -> Option<Failed> {
    if failure.asked && failure.error != HttpError::Cancelled {
        echo_platform::warn!("bar {what}: {}", failure.error);
    }
    failed(failure.retry_in, !matches!(failure.error, HttpError::Status { .. }))
}

impl Source for Remote {
    fn read(&mut self, needs: Needs, out: &mut Readings) {
        if needs.ping {
            out.ping_ms = bar_metrics::ping();
        }
        let lang = if i18n::language() == i18n::Language::Uk { "uk" } else { "en" };
        for (i, id) in ["claude", "chatgpt", "gemini"].into_iter().enumerate() {
            if !needs.quota[i] {
                continue;
            }
            let force = self.forced.fetch_and(!(1 << i), Ordering::SeqCst) & (1 << i) != 0;
            let cache = self.quotas.clone().unwrap_or_else(|| quota_sources::shared(lang));
            out.quota[i] = quota_sources::view(cache.read(id, force, &self.cancel));
        }
        if needs.rate {
            (out.rate, out.rate_failed) = self.rate();
        }
        if needs.crypto {
            let (got, failed) = self.crypto();
            (out.crypto, out.crypto_age) = got.map_or((None, None), |(c, age)| (Some(c), age));
            out.crypto_failed = failed;
        }
    }
}

struct Worker {
    tx: Option<mpsc::Sender<Needs>>,
    rx: mpsc::Receiver<(Needs, Readings)>,
    join: Option<JoinHandle<()>>,
    busy: bool,
}

impl Worker {
    fn start(name: &str, mut source: Box<dyn Source>, wake: fn()) -> std::io::Result<Worker> {
        let (tx, requests) = mpsc::channel::<Needs>();
        let (results, rx) = mpsc::channel();
        let join = std::thread::Builder::new().name(name.into()).spawn(move || {
            let mut readings = Readings::default();
            while let Ok(needs) = requests.recv() {
                source.read(needs, &mut readings);
                if results.send((needs, readings.clone())).is_err() {
                    break;
                }
                wake();
            }
        })?;
        Ok(Worker { tx: Some(tx), rx, join: Some(join), busy: false })
    }

    fn ask(&mut self, needs: Needs) {
        if needs.any() {
            self.busy = self.tx.as_ref().is_some_and(|tx| tx.send(needs).is_ok());
        }
    }

    /// Merges the replies; returns what they answered.
    fn receive(&mut self, into: &mut Readings) -> Needs {
        let mut answered = Needs::default();
        while let Ok((needs, readings)) = self.rx.try_recv() {
            self.busy = false;
            into.merge(needs, &readings);
            answered = answered.union(needs);
        }
        answered
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// The two workers (local counters; blocking reads) and their schedule. Threads start on first use.
pub struct Sources {
    workers: [Option<Worker>; 2],
    make: Box<dyn Fn(usize) -> Box<dyn Source>>,
    wake: fn(),
    schedule: Schedule,
    needs: Needs,
    cancel: CancelToken,
    forced: Arc<AtomicU8>,
    refreshing: [bool; 3],
    /// The shared cache's keys of the rate and the price, and which of them hold something newer.
    keys: [String; 2],
    fresh: [bool; 2],
}

impl Sources {
    pub fn system(dir: &Path, settings: Settings) -> Sources {
        let (provider, base, _) = rate_wanted(&settings);
        let cancel = CancelToken::new();
        let (token, dir) = (cancel.clone(), dir.to_path_buf());
        let forced = Arc::new(AtomicU8::new(0));
        let force = forced.clone();
        let make = move |i: usize| -> Box<dyn Source> {
            if i == 0 {
                return Box::new(Local::default());
            }
            let config = HttpConfig {
                connect_timeout: Duration::from_secs(3),
                idle_timeout: Duration::from_secs(5),
                total_timeout: Some(Duration::from_secs(8)),
                ..HttpConfig::default()
            };
            Box::new(Remote {
                quotas: None,
                forced: force.clone(),
                settings: settings.clone(),
                client: HttpClient::with_token(&config, token.clone()),
                cancel: token.clone(),
                feeds: shared::in_dir(&dir),
                ends: Endpoints::default(),
            })
        };
        let mut sources = Sources::new(Box::new(make), || post(Event::WorkerReady), cancel);
        sources.forced = forced;
        sources.keys = [rates::fiat_key(&provider, &base), rates::CRYPTO_KEY.into()];
        sources
    }

    fn new(make: Box<dyn Fn(usize) -> Box<dyn Source>>, wake: fn(), cancel: CancelToken) -> Sources {
        Sources {
            workers: [None, None],
            make,
            wake,
            schedule: Schedule::default(),
            needs: Needs::default(),
            cancel,
            forced: Default::default(),
            refreshing: [false; 3],
            keys: Default::default(),
            fresh: [false; 2],
        }
    }

    fn worker(&mut self, i: usize) -> Option<&mut Worker> {
        if self.workers[i].is_none() {
            let name = ["echo-bar-counters", "echo-bar-remote"][i];
            self.workers[i] = Worker::start(name, (self.make)(i), self.wake)
                .map_err(|e| echo_platform::warn!("bar readings: {e}"))
                .ok();
        }
        self.workers[i].as_mut()
    }

    /// The popup's Refresh: reads one quota now, past its cache.
    pub fn refresh(&mut self, provider: usize) {
        let mut needs = Needs::default();
        let Some(wanted) = needs.quota.get_mut(provider) else { return };
        *wanted = true;
        self.forced.fetch_or(1 << provider, Ordering::SeqCst);
        if let Some(w) = self.worker(1) {
            w.ask(needs);
            self.refreshing[provider] = w.busy;
        }
    }

    /// Somebody (the chat, a converter, the bar itself) got a new answer under `key`.
    pub fn fresh(&mut self, key: &str) {
        for (fresh, own) in self.fresh.iter_mut().zip(&self.keys) {
            *fresh |= own == key;
        }
    }

    /// The PC came back from sleep.
    pub fn woke(&mut self, now: Duration) {
        self.schedule.woke(now);
    }

    pub fn refreshing(&self) -> bool {
        self.refreshing.contains(&true)
    }

    pub fn refresh_quotas(&mut self) {
        self.schedule.reset_quotas();
    }

    pub fn abandon(mut self) {
        self.cancel.cancel();
        for slot in &mut self.workers {
            if let Some(mut worker) = slot.take() {
                worker.tx.take();
                worker.join.take();
            }
        }
    }

    /// Asks for whatever is due. Returns when to call again; `None` when nothing is wanted
    /// (hidden bar, no such widgets) or a reply will wake the loop anyway.
    pub fn tick(&mut self, needs: Needs, now: Duration) -> Option<Duration> {
        if needs != self.needs && needs.any() && self.needs.any() {
            self.schedule.gained(self.needs, needs);
        }
        self.needs = needs;
        let mut wait: Option<Duration> = None;
        for (i, part) in [needs.fast(), needs.slow()].into_iter().enumerate() {
            if !part.any() || self.workers[i].as_ref().is_some_and(|w| w.busy) {
                continue;
            }
            if i == 1 {
                // Not earlier: a reply still on its way would put the next read off again.
                let [rate, crypto] = std::mem::take(&mut self.fresh);
                self.schedule.fresh(rate, crypto);
            }
            let due = if i == 0 { self.schedule.due_fast(part, now) } else { self.schedule.due_slow(part, now) };
            if due.any() {
                if let Some(w) = self.worker(i) {
                    w.ask(due);
                }
            } else if let Some(left) = self.schedule.next_in(part, now) {
                wait = Some(wait.map_or(left, |w| w.min(left)));
            }
        }
        wait
    }

    /// Merges finished readings; true when something changed.
    pub fn receive(&mut self, into: &mut Readings, now: Duration) -> bool {
        let before = into.clone();
        let answered = self.workers.iter_mut().flatten().fold(Needs::default(), |all, w| all.union(w.receive(into)));
        self.schedule.answered(answered, into, now);
        // The bar's own answer is on screen already.
        self.fresh[0] &= !(answered.rate && into.rate_failed.is_none());
        self.fresh[1] &= !(answered.crypto && into.crypto_failed.is_none());
        // Read after the replies: a quota's bit is gone once its forced read has started.
        let pending = self.forced.load(Ordering::SeqCst);
        let mut done = false;
        for (i, got) in answered.quota.into_iter().enumerate() {
            if got && self.refreshing[i] && pending & (1 << i) == 0 {
                (self.refreshing[i], done) = (false, true);
            }
        }
        done || *into != before
    }
}

impl Drop for Sources {
    fn drop(&mut self) {
        // Unblocks HTTP reads before the workers are joined.
        self.cancel.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_brain::quota::QuotaEnv;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicI64, AtomicUsize};

    struct Fake(mpsc::Sender<Needs>);
    impl Source for Fake {
        fn read(&mut self, needs: Needs, out: &mut Readings) {
            out.cpu = Some(42.0);
            out.rate = Some(("USD".into(), 41.5, "UAH".into()));
            let _ = self.0.send(needs);
        }
    }

    #[test]
    fn asks_only_when_wanted_and_due() {
        let (tx, asked) = mpsc::channel();
        let make = move |_| Box::new(Fake(tx.clone())) as Box<dyn Source>;
        let mut s = Sources::new(Box::new(make), || {}, CancelToken::new());
        assert_eq!(s.tick(Needs::default(), Duration::ZERO), None);
        assert!(s.workers.iter().all(Option::is_none));

        let needs = Needs { cpu: true, rate: true, ..Needs::default() };
        assert_eq!(s.tick(needs, Duration::ZERO), None);
        let wait = Duration::from_secs(5);
        let mut got = [asked.recv_timeout(wait).unwrap(), asked.recv_timeout(wait).unwrap()];
        got.sort_by_key(|n| n.rate);
        assert_eq!(got, [needs.fast(), needs.slow()]);
        let mut readings = Readings::default();
        for w in s.workers.iter_mut().flatten() {
            let (n, r) = w.rx.recv_timeout(wait).unwrap();
            readings.merge(n, &r);
            w.busy = false;
        }
        assert_eq!((readings.cpu, readings.rate.is_some()), (Some(42.0), true));
        // Within the period nothing is asked, only a wake time is returned.
        assert_eq!(s.tick(needs, Duration::from_secs(1)), Some(Duration::from_secs(1)));
        assert!(asked.try_recv().is_err());
    }

    /// Replies sent and not yet taken, in the one test that uses [`turn`].
    static REPLIES: AtomicUsize = AtomicUsize::new(0);

    /// One turn of the loop: takes the reply that is on its way.
    fn turn(s: &mut Sources, readings: &mut Readings, feeds: &SharedFeeds, now: u64) {
        let started = Instant::now();
        while REPLIES.swap(0, Ordering::SeqCst) == 0 {
            assert!(started.elapsed() < Duration::from_secs(20), "no reply");
            std::thread::sleep(Duration::from_millis(5));
        }
        for key in feeds.take_fresh() {
            s.fresh(&key);
        }
        s.receive(readings, Duration::from_secs(now));
    }

    #[test]
    fn a_failed_price_comes_back_by_itself_or_from_the_chat_without_a_request() {
        let home = std::env::temp_dir().join(format!("echo-bar-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let clock = Arc::new(AtomicI64::new(1_000_000));
        let wall = clock.clone();
        let feeds = Arc::new(SharedFeeds::new(&home, Arc::new(move || wall.load(Ordering::SeqCst) as u64)));
        feeds.on_fresh(|| {});
        let (up, calls) = coingecko(false);
        // Nobody listens there: a refused connection, at once.
        let down = Endpoints { coingecko: "http://127.0.0.1:9".into(), ..Endpoints::default() };
        let ends = Arc::new(std::sync::Mutex::new(down));

        struct Switch(Remote, Arc<std::sync::Mutex<Endpoints>>, Arc<AtomicUsize>);
        impl Source for Switch {
            fn read(&mut self, needs: Needs, out: &mut Readings) {
                self.2.fetch_add(1, Ordering::SeqCst);
                self.0.ends = self.1.lock().unwrap().clone();
                self.0.read(needs, out);
            }
        }
        let reads = Arc::new(AtomicUsize::new(0));
        let (f, e, n) = (feeds.clone(), ends.clone(), reads.clone());
        let make = move |_| -> Box<dyn Source> {
            let remote = Remote {
                quotas: None,
                forced: Default::default(),
                settings: Settings::default(),
                client: HttpClient::new(&HttpConfig::default()),
                cancel: CancelToken::new(),
                feeds: f.clone(),
                ends: Endpoints::default(),
            };
            Box::new(Switch(remote, e.clone(), n.clone()))
        };
        let wake = || {
            REPLIES.fetch_add(1, Ordering::SeqCst);
        };
        let mut s = Sources::new(Box::new(make), wake, CancelToken::new());
        s.keys = ["nbu".into(), rates::CRYPTO_KEY.into()];
        let needs = Needs { crypto: true, ..Needs::default() };
        let mut out = Readings::default();
        let secs = Duration::from_secs;
        let at = |now: u64| {
            clock.store(1_000_000 + now as i64, Ordering::SeqCst);
            secs(now)
        };

        assert_eq!(s.tick(needs, at(0)), None);
        turn(&mut s, &mut out, &feeds, 0);
        assert!(out.crypto.is_none() && out.crypto_failed.is_some_and(|f| f.offline));
        assert_eq!(s.tick(needs, at(1)), Some(secs(29)));
        s.tick(needs, at(30));
        turn(&mut s, &mut out, &feeds, 30);
        assert_eq!(s.tick(needs, at(31)), Some(secs(59)));
        // Hidden: nothing is asked and nothing is waited for.
        assert_eq!(s.tick(Needs::default(), at(500)), None);
        assert_eq!(reads.load(Ordering::SeqCst), 2);

        // The network is back and the chat asks; the bar reads that answer at once.
        *ends.lock().unwrap() = up.clone();
        let (symbols, quotes) = crypto_wanted(&Settings::default(), "ETH", "USD");
        let client = HttpClient::new(&HttpConfig::default());
        rates::crypto(&feeds, &client, &up, &symbols, &quotes, false, &CancelToken::new()).unwrap();
        for key in feeds.take_fresh() {
            s.fresh(&key);
        }
        assert_eq!(s.tick(needs, at(501)), None);
        turn(&mut s, &mut out, &feeds, 501);
        assert_eq!(out.crypto.as_ref().map(|c| c.price), Some(90_000.0));
        assert_eq!((calls.load(Ordering::SeqCst), out.crypto_failed), (1, None));
        assert_eq!(s.tick(needs, at(502)), Some(secs(1799)));

        // Its own answer is not read twice, and other currencies' news are not its business.
        s.tick(needs, at(2301));
        turn(&mut s, &mut out, &feeds, 2301);
        s.fresh("exchange-EUR");
        assert_eq!((calls.load(Ordering::SeqCst), reads.load(Ordering::SeqCst)), (2, 4));
        assert_eq!(s.tick(needs, at(2302)), Some(secs(1799)));

        // Lost again: the old price stays with its age and is tried again soon.
        *ends.lock().unwrap() = Endpoints { coingecko: "http://127.0.0.1:9".into(), ..Endpoints::default() };
        s.tick(needs, at(4101));
        turn(&mut s, &mut out, &feeds, 4101);
        assert_eq!((out.crypto.as_ref().map(|c| c.price), out.crypto_age), (Some(90_000.0), Some(1800)));
        assert_eq!(s.tick(needs, at(4102)), Some(secs(29)));
        // The PC slept through a longer pause: only the network gets a moment.
        feeds.network_back();
        *ends.lock().unwrap() = up;
        s.woke(at(4105));
        assert_eq!(s.tick(needs, at(4105)), Some(echo_core::bar_faces::AFTER_WAKE));
        s.tick(needs, at(4113));
        turn(&mut s, &mut out, &feeds, 4113);
        assert_eq!((out.crypto_age, out.crypto_failed, calls.load(Ordering::SeqCst)), (None, None, 3));
        drop(s);
        let _ = std::fs::remove_dir_all(home);
    }

    /// A temp folder in the place of Claude Code's and Echo's own; nothing of the owner's is read.
    fn remote(name: &str, now: Arc<AtomicI64>) -> (Remote, PathBuf) {
        let home = std::env::temp_dir().join(format!("echo-bar-quota-{name}-{}", std::process::id()));
        let config = home.join("claude");
        std::fs::create_dir_all(&config).unwrap();
        let env = QuotaEnv {
            home_dir: home.clone(),
            now_unix: Arc::new(move || now.load(Ordering::SeqCst)),
            ..QuotaEnv::default()
        };
        let remote = Remote {
            quotas: Some(quota_sources::cache(env, Some(config), Some(home.clone()))),
            forced: Default::default(),
            settings: Settings::default(),
            client: HttpClient::new(&HttpConfig::default()),
            cancel: CancelToken::new(),
            feeds: Arc::new(SharedFeeds::new(&home, Arc::new(|| 1_000_000))),
            ends: Endpoints::default(),
        };
        (remote, home)
    }

    /// A stand-in for CoinGecko on this machine; counts the requests.
    fn coingecko(refuse: bool) -> (Endpoints, Arc<AtomicUsize>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0; 4096];
                let _ = stream.read(&mut request);
                seen.fetch_add(1, Ordering::SeqCst);
                let (status, body) = if refuse {
                    ("429 Too Many Requests\r\nRetry-After: 600", "{}")
                } else {
                    ("200 OK", r#"{"bitcoin":{"usd":90000,"uah":3700000},"ethereum":{"usd":3000,"uah":123000}}"#)
                };
                let head = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len());
                let _ = stream.write_all(format!("{head}{body}").as_bytes());
            }
        });
        (Endpoints { coingecko: base, ..Endpoints::default() }, calls)
    }

    #[test]
    fn a_refusing_coingecko_is_asked_once_however_often_the_bar_reads() {
        let (mut r, home) = remote("crypto-429", Arc::new(AtomicI64::new(1_000_000)));
        let (ends, calls) = coingecko(true);
        r.ends = ends;
        let needs = Needs { crypto: true, ..Needs::default() };
        let mut out = Readings::default();
        for _ in 0..9 {
            r.read(needs, &mut out);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(out.crypto.is_none());
        // The bar comes back when the server said, not every half a minute.
        assert_eq!(out.crypto_failed, Some(Failed { retry_in: Duration::from_secs(600), offline: false }));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_bar_and_the_converter_share_one_request_and_the_disk() {
        let (mut r, home) = remote("crypto-share", Arc::new(AtomicI64::new(1_000_000)));
        let (ends, calls) = coingecko(false);
        r.ends = ends.clone();
        let needs = Needs { crypto: true, ..Needs::default() };
        let mut out = Readings::default();
        r.read(needs, &mut out);
        let price = out.crypto.as_ref().map(|c| (c.coin.clone(), c.price));
        assert_eq!(price, Some(("BTC".into(), 90_000.0)));
        // `/crypto 2 eth usd` and a restart find the same answer.
        let restarted = SharedFeeds::new(&home, Arc::new(|| 1_000_100));
        let (symbols, quotes) = crypto_wanted(&r.settings, "ETH", "USD");
        let (_, got) = rates::crypto(&restarted, &r.client, &ends, &symbols, &quotes, false, &r.cancel).unwrap();
        assert_eq!((got.age, got.value.prices["ETH"]["usd"]), (100, 3000.0));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Refused later: the old price stays, with its age.
        let (down, refused) = coingecko(true);
        r.ends = down;
        r.feeds = Arc::new(SharedFeeds::new(&home, Arc::new(|| 1_007_200)));
        r.read(needs, &mut out);
        assert_eq!((refused.load(Ordering::SeqCst), out.crypto_age), (1, Some(7200)));
        assert_eq!(out.crypto.map(|c| c.price), Some(90_000.0));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn claude_shows_what_its_status_line_told_and_how_to_connect_it() {
        use echo_core::{claude_status, quota_view::reason};
        let now = Arc::new(AtomicI64::new(1_000_000));
        let (mut r, home) = remote("claude", now.clone());
        let mut needs = Needs::default();
        needs.quota[0] = true;
        let mut out = Readings::default();
        r.read(needs, &mut out);
        assert_eq!(reason(0, &out.quota[0]), "Not connected. Connect Claude limits in Settings > AI");

        claude_status::connect(&home.join("claude"), &home, "C:/echo-aide.exe --echo-claude-limits").unwrap();
        // The button makes the bar read again at once.
        r.forced.store(1, Ordering::SeqCst);
        r.read(needs, &mut out);
        assert!(reason(0, &out.quota[0]).contains("first answer of Claude Code in a terminal"));

        let told = br#"{"rate_limits":{"five_hour":{"used_percentage":36,"resets_at":1000200}}}"#;
        claude_status::note(&home, told, 1_000_000).unwrap();
        now.store(1_000_060, Ordering::SeqCst);
        r.read(needs, &mut out);
        assert_eq!(out.quota[0].selected("").map(|w| w.remaining), Some(64.0));
        assert_eq!(out.quota[0].updated_at, Some(1_000_000));
        now.store(1_000_200, Ordering::SeqCst);
        r.read(needs, &mut out);
        assert_eq!(out.quota[0].selected("").map(|w| w.remaining), Some(100.0));
        let _ = std::fs::remove_dir_all(home);
    }
}
