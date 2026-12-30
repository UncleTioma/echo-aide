//! The transfer of the speed test, against Cloudflare's public endpoints.
//!
//! They are not promised to other programs, so every answer is checked: a refusal, another answer
//! than asked for, silence or a broken connection ends the test with a reason. Bodies are thrown
//! away as they come and made up as they go. Nothing here logs addresses or answers.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use echo_core::speedtest::measure::{self, Sizes, Timeline, DOWN, FIRST_STREAMS, UP};
use echo_core::speedtest::{clean_colo, Failure, Limits, Live, Outcome, Phase};

use crate::http::{CancelToken, HttpClient, HttpConfig, HttpError};

pub const SERVER: &str = "https://speed.cloudflare.com";

const PINGS: usize = 10;
/// Fewer answers than this say nothing about the ping.
const PINGS_MIN: usize = 3;
/// How often bytes are counted, and how often the caller hears of it.
const TICK: Duration = Duration::from_millis(50);
const REPORT: Duration = Duration::from_millis(125);
/// When the number of connections is looked at.
const CHECKS_MS: [u64; 2] = [1000, 2000];
/// A phase that broke after this long still has a result.
const ENOUGH_MS: u64 = 3000;
/// The same for a refusal. Less, because the line was fine until then, as when the traffic limit ends
/// a phase; but not before the connections added after the first second have worked for another one.
const ENOUGH_REFUSED_MS: u64 = 2000;
/// Broken requests of one connection before it gives up.
const TRIES: usize = 3;
/// Smallest request near the traffic limit.
const LAST_PIECE: u64 = 100_000;
/// How long the end of a phase waits for its threads; they end by themselves.
const JOIN: Duration = Duration::from_millis(500);

#[derive(Clone, Debug)]
pub struct Options {
    /// `scheme://host[:port]`; tests put a local server here.
    pub server: String,
    pub limits: Limits,
    pub connect_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self { server: SERVER.into(), limits: Limits::default(), connect_timeout: Duration::from_secs(5) }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Blocks until the test is over. `report` hears of it about eight times a second, on this thread.
pub fn run(opts: &Options, cancel: &CancelToken, report: &dyn Fn(Live)) -> Outcome {
    let started = Instant::now();
    let mut test = Test {
        opts,
        cancel,
        report,
        ends: started + opts.limits.total,
        started,
        colo: Arc::default(),
        out: Outcome::default(),
    };
    test.out.failure = test.run().err();
    test.out.colo = lock(&test.colo).take();
    test.out
}

struct Test<'a> {
    opts: &'a Options,
    cancel: &'a CancelToken,
    report: &'a dyn Fn(Live),
    started: Instant,
    ends: Instant,
    colo: Arc<Mutex<Option<String>>>,
    out: Outcome,
}

/// What the connections of one phase share.
struct Shared {
    url: String,
    sizes: Sizes,
    upload: bool,
    began: Instant,
    /// Time is up: requests under way may end, no new ones.
    closing: AtomicBool,
    /// What the test had used before this phase.
    used_before: u64,
    /// Bytes received, or handed to the system for sending.
    moved: AtomicU64,
    /// Bytes this phase may still ask for.
    budget: Mutex<u64>,
    /// Confirmed uploads: from, to (ms), bytes.
    sent: Mutex<Vec<(u64, u64, u64)>>,
    /// Why a connection gave up; a refusal counts more than what follows from it.
    failure: Mutex<Option<Failure>>,
    colo: Arc<Mutex<Option<String>>>,
    /// Half the way there and back is not transfer time.
    ping_ms: u64,
}

struct Worker {
    client: Arc<HttpClient>,
    thread: JoinHandle<()>,
    /// Start of the request under way, ms + 1; 0 between requests.
    since: Arc<AtomicU64>,
}

impl Test<'_> {
    fn client(&self, cancel: CancelToken) -> HttpClient {
        let left = self.ends.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
        let cfg = HttpConfig {
            connect_timeout: self.opts.connect_timeout.min(left),
            idle_timeout: self.opts.limits.stall.max(Duration::from_secs(1)),
            total_timeout: Some(left),
            ..HttpConfig::default()
        };
        HttpClient::stoppable(&cfg, cancel)
    }

    fn say(&self) {
        let mut live = self.out.live;
        let total = self.opts.limits.ping + 2 * self.opts.limits.phase;
        live.part = live.part.max((self.started.elapsed().as_secs_f32() / total.as_secs_f32()).min(1.0));
        (self.report)(live);
    }

    fn run(&mut self) -> Result<(), Failure> {
        self.say();
        self.ping()?;
        let limits = self.opts.limits;
        self.out.live.phase = Phase::Download;
        self.out.live.down = Some(self.transfer(false, limits.down_bytes)?);
        self.out.live.phase = Phase::Upload;
        self.out.live.now = 0.0;
        self.out.live.up = Some(self.transfer(true, limits.up_bytes)?);
        Ok(())
    }

    /// Small requests one after another on one connection that is already open.
    fn ping(&mut self) -> Result<(), Failure> {
        let client = Arc::new(self.client(CancelToken::new()));
        let url = format!("{}/__down?bytes=0", self.opts.server);
        self.out.proxied = client.uses_proxy(&url);
        let (tx, rx) = std::sync::mpsc::channel();
        let (asking, colo) = (client.clone(), self.colo.clone());
        // On a thread of its own: a stop must not wait for a connection being made.
        spawn(move || {
            for _ in 0..=PINGS + TRIES {
                let opened = asking.connections_opened();
                let asked = Instant::now();
                let answer = ask_ping(&asking, &url, asked, &colo);
                let warm = asking.connections_opened() == opened;
                let failed = answer.is_err();
                if tx.send(answer.map(|ms| (ms, warm))).is_err() || failed {
                    return;
                }
            }
        })?;
        // The first answer may take as long as a connection does.
        let first_by = Instant::now() + self.opts.connect_timeout + self.opts.limits.stall;
        let mut ends = first_by;
        let mut times = Vec::new();
        let result = loop {
            if self.cancel.is_cancelled() {
                break Err(Failure::Stopped);
            }
            match rx.recv_timeout(TICK) {
                Ok(Ok((ms, warm))) => {
                    if self.out.live.phase == Phase::Connecting {
                        self.out.live.phase = Phase::Ping;
                        ends = Instant::now() + self.opts.limits.ping;
                    }
                    if warm {
                        times.push(ms);
                        self.out.live.ping = measure::median(&times);
                        self.out.live.jitter = measure::jitter(&times);
                    }
                    self.say();
                    if times.len() == PINGS {
                        break Ok(());
                    }
                }
                Ok(Err(e)) => break Err(e),
                // The server closes each connection: the time of a request cannot be told apart.
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if Instant::now() >= ends => {
                    break if self.out.live.phase == Phase::Connecting { Err(Failure::NoAnswer) } else { Ok(()) };
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
        };
        client.shutdown();
        if times.len() < PINGS_MIN {
            (self.out.live.ping, self.out.live.jitter) = (None, None);
        }
        result
    }

    fn worker(&self, shared: &Arc<Shared>) -> Result<Worker, Failure> {
        let client = Arc::new(self.client(CancelToken::new()));
        let since = Arc::new(AtomicU64::new(0));
        let (c, s, at) = (client.clone(), shared.clone(), since.clone());
        let thread = spawn(move || s.work(&c, &at))?;
        Ok(Worker { client, thread, since })
    }

    /// One direction; Mbit/s.
    fn transfer(&mut self, upload: bool, budget: u64) -> Result<f64, Failure> {
        let shared = Arc::new(Shared {
            url: format!("{}/{}", self.opts.server, if upload { "__up" } else { "__down" }),
            sizes: if upload { UP } else { DOWN },
            upload,
            began: Instant::now(),
            closing: AtomicBool::new(false),
            used_before: self.out.live.used,
            moved: AtomicU64::new(0),
            budget: Mutex::new(budget),
            sent: Mutex::default(),
            failure: Mutex::default(),
            colo: self.colo.clone(),
            ping_ms: self.out.live.ping.unwrap_or(0.0) as u64,
        });
        let mut workers = Vec::new();
        let result = self.watch(&shared, &mut workers);
        // Whatever the end was, nothing goes on after it.
        shared.closing.store(true, Ordering::SeqCst);
        workers.iter().for_each(|w: &Worker| w.client.shutdown());
        let until = Instant::now() + JOIN;
        while workers.iter().any(|w| !w.thread.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        result
    }

    fn watch(&mut self, shared: &Arc<Shared>, workers: &mut Vec<Worker>) -> Result<f64, Failure> {
        for _ in 0..FIRST_STREAMS {
            workers.push(self.worker(shared)?);
        }
        let limits = self.opts.limits;
        let ms = |d: Duration| d.as_millis() as u64;
        // An upload needs its grace before the end of the whole test.
        let left = self.ends.saturating_duration_since(shared.began);
        let grace = if shared.upload { limits.grace } else { Duration::ZERO };
        let phase = ms(limits.phase.min(left.saturating_sub(grace)));
        let mut line = Timeline::default();
        let (mut seen, mut seen_at) = (0, 0);
        let (mut moved, mut moved_at) = (0, 0);
        let mut checks = CHECKS_MS.iter().peekable();
        let mut said = Instant::now();
        // When the phase stopped asking for more, and until when all connections were busy.
        let mut closed: Option<(u64, u64)> = None;
        loop {
            std::thread::sleep(TICK);
            if self.cancel.is_cancelled() {
                return Err(Failure::Stopped);
            }
            let now = ms(shared.began.elapsed());
            let total = shared.moved.load(Ordering::SeqCst);
            self.out.live.used = shared.used_before + total;
            if total > moved {
                (moved, moved_at) = (total, now);
            }
            if shared.upload {
                lock(&shared.sent).drain(..).for_each(|(from, to, bytes)| line.add(from, to, bytes));
            } else {
                line.add(seen_at, now, total - seen);
                (seen, seen_at) = (total, now);
            }
            // Uploads under way are not in the line yet.
            let known = if shared.upload {
                let open = workers.iter().map(|w| w.since.load(Ordering::SeqCst)).filter(|s| *s > 0);
                open.map(|s| s - 1).min().unwrap_or(now)
            } else {
                now
            };
            let over = workers.iter().all(|w| w.thread.is_finished());
            let idle = workers.iter().any(|w| w.thread.is_finished());
            match &mut closed {
                Some((_, busy)) if !idle => *busy = now,
                Some(_) => {}
                None if over || now >= phase || idle && *lock(&shared.budget) == 0 => {
                    shared.closing.store(true, Ordering::SeqCst);
                    closed = Some((now, now));
                }
                None => {}
            }
            if let Some((since, busy)) = closed {
                if over || !shared.upload || now >= since + ms(limits.grace) {
                    let failure = lock(&shared.failure).clone();
                    let refused = matches!(failure, Some(Failure::Refused(_) | Failure::Limited(_)));
                    // A refused upload was under way for a while and counts for nothing.
                    let end = if over && !refused { busy } else { busy.min(known) };
                    let enough = if refused { ENOUGH_REFUSED_MS } else { ENOUGH_MS };
                    return match (line.speed(end), failure) {
                        // Broken near the end: what was measured until then is good.
                        (Some(speed), None) => Ok(speed),
                        (Some(speed), Some(_)) if end >= enough => Ok(speed),
                        (_, Some(failure)) => Err(failure),
                        (None, None) => Err(Failure::TooSlow),
                    };
                }
            } else if now >= moved_at + ms(limits.stall) {
                // Nothing at all may also be a connection that is not made yet.
                let why = if moved == 0 { Failure::NoAnswer } else { Failure::Stalled };
                return Err(lock(&shared.failure).clone().unwrap_or(why));
            } else if checks.next_if(|at| now >= **at).is_some() {
                let (before, recent) = (line.recent(known.saturating_sub(500), 500), line.recent(known, 500));
                for _ in workers.len()..measure::streams(workers.len(), before, recent) {
                    workers.push(self.worker(shared)?);
                }
            }
            if closed.is_none() && said.elapsed() >= REPORT {
                said = Instant::now();
                self.out.live.now = line.recent(known, 1000);
                self.say();
            }
        }
    }
}

fn spawn(work: impl FnOnce() + Send + 'static) -> Result<JoinHandle<()>, Failure> {
    std::thread::Builder::new().name("echo-speed".into()).spawn(work).map_err(|e| {
        echo_platform::warn!("speed test: cannot start a thread: {e}");
        Failure::Cut
    })
}

fn refusal(status: u16, retry_after: Option<u64>) -> Failure {
    match status {
        // More than a day is not a time to wait for.
        429 => Failure::Limited(retry_after.filter(|s| (1..=86_400).contains(s)).map(|s| s.div_ceil(60))),
        _ => Failure::Refused(status),
    }
}

fn why(e: &HttpError) -> Failure {
    match e {
        HttpError::Status { status, retry_after, .. } => refusal(*status, *retry_after),
        HttpError::Timeout => Failure::NoAnswer,
        HttpError::Cancelled => Failure::Stopped,
        HttpError::Protocol(_) => Failure::Changed,
        HttpError::Network(text) if text.contains("proxy") => Failure::Proxy,
        // Not HTTP at all: a login page of the network, another service.
        HttpError::Network(text) if text.starts_with("protocol:") || text.starts_with("http:") => Failure::Changed,
        HttpError::Network(_) => Failure::Offline,
    }
}

type Answer = ureq::http::Response<ureq::Body>;

fn header<'a>(answer: &'a Answer, name: &str) -> Option<&'a str> {
    answer.headers().get(name)?.to_str().ok()
}

/// 2xx only; also takes the data centre from the answer, and nothing else of it.
fn accept(answer: &Answer, colo: &Mutex<Option<String>>) -> Result<(), Failure> {
    let status = answer.status().as_u16();
    if (300..400).contains(&status) {
        return Err(Failure::Changed);
    }
    if !(200..300).contains(&status) {
        let wait = header(answer, "retry-after").and_then(|v| v.trim().parse().ok());
        return Err(refusal(status, wait));
    }
    let mut known = lock(colo);
    if known.is_none() {
        let ray = || header(answer, "cf-ray").and_then(|r| r.rsplit('-').next());
        *known = header(answer, "cf-meta-colo").or_else(ray).and_then(clean_colo);
    }
    Ok(())
}

/// The server's own part of the time, `Server-Timing: cfRequestDuration;dur=1.2`.
fn server_ms(answer: &Answer) -> f64 {
    let dur =
        |v: &str| v.split(';').find_map(|p| p.trim().strip_prefix("dur=")?.split(',').next()?.trim().parse().ok());
    header(answer, "server-timing").and_then(dur).filter(|v: &f64| v.is_finite() && *v >= 0.0).unwrap_or(0.0)
}

fn ask_ping(client: &HttpClient, url: &str, asked: Instant, colo: &Mutex<Option<String>>) -> Result<f64, Failure> {
    let answer = client.exchange(url, None).map_err(|e| why(&e))?;
    let took = asked.elapsed().as_secs_f64() * 1000.0;
    accept(&answer, colo)?;
    let server = server_ms(&answer);
    // Read to its end, or the connection is not used again.
    let mut body = answer.into_body().into_reader();
    match body.read(&mut [0; 64]) {
        Ok(0) => Ok(if server < took { took - server } else { took }),
        Ok(_) => Err(Failure::Changed),
        Err(e) => Err(why(&client.map_io(&e))),
    }
}

impl Shared {
    fn now(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    fn work(&self, client: &HttpClient, since: &AtomicU64) {
        let mut size = self.sizes.first;
        let mut broken = 0;
        while !self.closing.load(Ordering::SeqCst) {
            let bytes = self.take(size);
            if bytes == 0 {
                return;
            }
            let from = self.now();
            since.store(from + 1, Ordering::SeqCst);
            let done = if self.upload { self.send(client, bytes) } else { self.receive(client, bytes) };
            let took = Duration::from_millis(self.now() - from);
            match done {
                Ok(()) => {
                    if self.upload {
                        // The answer travels half of the ping; the request came half a ping late.
                        let to = self.now().saturating_sub(self.ping_ms).max(from + 1);
                        lock(&self.sent).push((from, to, bytes));
                    }
                    broken = 0;
                    size = self.sizes.next(bytes, took);
                }
                // The phase ended under it.
                Err(_) if client.cancel_token().is_cancelled() => return,
                Err(failure) => {
                    broken += 1;
                    let said_no = matches!(failure, Failure::Refused(_) | Failure::Limited(_));
                    let refused = said_no || failure == Failure::Changed;
                    if refused || broken == TRIES || self.closing.load(Ordering::SeqCst) {
                        let mut kept = lock(&self.failure);
                        if said_no && !matches!(*kept, Some(Failure::Refused(_) | Failure::Limited(_))) {
                            let way = if self.upload { "upload" } else { "download" };
                            let used = self.used_before + self.moved.load(Ordering::SeqCst);
                            echo_platform::warn!(
                                "speed test: {failure:?} to {way} {bytes} bytes, {used} bytes used by then"
                            );
                        }
                        if refused || kept.is_none() {
                            *kept = Some(failure);
                        }
                        drop(kept);
                        if refused {
                            // Asking on after a "no" would only be more of the same.
                            self.closing.store(true, Ordering::SeqCst);
                            *lock(&self.budget) = 0;
                        }
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            since.store(0, Ordering::SeqCst);
        }
    }

    /// Up to `size` bytes of what the phase may still use. Never most of the rest: the other
    /// connections would have nothing to do while this one works on, and the line would look slow.
    fn take(&self, size: u64) -> u64 {
        let mut left = lock(&self.budget);
        let share = (*left / (2 * measure::MAX_STREAMS as u64)).max(LAST_PIECE);
        let taken = size.min(share).min(*left);
        *left -= taken;
        taken
    }

    fn receive(&self, client: &HttpClient, bytes: u64) -> Result<(), Failure> {
        let answer = client.exchange(&format!("{}?bytes={bytes}", self.url), None).map_err(|e| why(&e))?;
        accept(&answer, &self.colo)?;
        let length = header(&answer, "content-length").and_then(|v| v.trim().parse::<u64>().ok());
        if length.is_some_and(|l| l != bytes) {
            return Err(Failure::Changed);
        }
        let mut body = answer.into_body().into_reader();
        let mut buf = vec![0; 64 * 1024];
        let mut got = 0;
        loop {
            match body.read(&mut buf) {
                Ok(0) if got == bytes => return Ok(()),
                Ok(0) => return Err(Failure::Changed),
                Ok(n) => {
                    got += n as u64;
                    if got > bytes {
                        return Err(Failure::Changed);
                    }
                    self.moved.fetch_add(n as u64, Ordering::SeqCst);
                }
                Err(e) => return Err(broken_body(why(&client.map_io(&e)))),
            }
        }
    }

    fn send(&self, client: &HttpClient, bytes: u64) -> Result<(), Failure> {
        let mut body = Noise { left: bytes, state: self.seed(), moved: &self.moved };
        let answer = client.exchange(&self.url, Some((bytes, &mut body))).map_err(|e| match why(&e) {
            _ if body.left < bytes => broken_body(why(&e)),
            other => other,
        })?;
        accept(&answer, &self.colo)?;
        // Short; read so that the connection is used again.
        let _ = answer.into_body().into_reader().take(4096).read_to_end(&mut Vec::new());
        Ok(())
    }

    fn seed(&self) -> u64 {
        // Never zero: the generator would stay there.
        (self.began.elapsed().as_nanos() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1
    }
}

/// An error after the first bytes is a broken connection, not a missing one.
fn broken_body(failure: Failure) -> Failure {
    match failure {
        Failure::Offline => Failure::Cut,
        Failure::NoAnswer => Failure::Stalled,
        other => other,
    }
}

/// Bytes nothing on the way can compress, made as they are sent (xorshift64).
struct Noise<'a> {
    left: u64,
    state: u64,
    moved: &'a AtomicU64,
}

impl Read for Noise<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // Small pieces: what is counted is close to what is sent.
        let n = (buf.len() as u64).min(self.left).min(16 * 1024) as usize;
        for chunk in buf[..n].chunks_mut(8) {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 7;
            self.state ^= self.state << 17;
            chunk.copy_from_slice(&self.state.to_le_bytes()[..chunk.len()]);
        }
        self.left -= n as u64;
        self.moved.fetch_add(n as u64, Ordering::SeqCst);
        Ok(n)
    }
}
