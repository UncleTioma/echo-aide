//! The speed test against a local server that is slow, silent, refuses or breaks. No internet.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use echo_brain::http::CancelToken;
use echo_brain::speedtest::{run, Options};
use echo_core::speedtest::{Failure, Limits, Live, Outcome, Phase};

const MB: u64 = 1_000_000;
const PIECE: usize = 16 * 1024;

/// One line shared by all connections.
struct Line {
    bytes_per_sec: f64,
    free_at: Mutex<Instant>,
}

impl Line {
    fn new(mbps: f64) -> Self {
        Self { bytes_per_sec: mbps * 125_000.0, free_at: Mutex::new(Instant::now()) }
    }

    /// Waits until `bytes` have had their turn.
    fn pass(&self, bytes: usize) {
        let until = {
            let mut free = self.free_at.lock().unwrap();
            // An idle line saves nothing up, except what a late wake-up lost.
            let from = (*free).max(Instant::now() - Duration::from_millis(20));
            *free = from + Duration::from_secs_f64(bytes as f64 / self.bytes_per_sec);
            *free
        };
        let wait = until.saturating_duration_since(Instant::now());
        if wait > Duration::from_micros(500) {
            thread::sleep(wait);
        }
    }
}

/// What the server does instead of answering properly.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    Refuse(&'static str, u16),
    /// Takes requests for this path and says nothing.
    Mute(&'static str),
    /// Says nothing more after so many bytes of all bodies.
    Stall(&'static str, u64),
    /// Breaks every connection after so many bytes of all bodies.
    Cut(&'static str, u64),
    /// A page instead of the bytes asked for.
    Page,
    Redirect,
    Garbage,
    /// 429 to every request after so many bytes both ways.
    Quota(u64),
}

struct Server {
    base: String,
    down: Arc<AtomicU64>,
    up: Arc<AtomicU64>,
    open: Arc<AtomicUsize>,
    paths: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    looked: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.base.trim_start_matches("http://"));
    }
}

struct Conn {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Conn {
    /// Path and body length of the next request.
    fn head(&mut self) -> Option<(String, u64)> {
        let end = loop {
            if let Some(p) = self.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break p + 4;
            }
            let mut piece = [0; 4096];
            let n = self.stream.read(&mut piece).ok().filter(|n| *n > 0)?;
            self.buf.extend_from_slice(&piece[..n]);
        };
        let head = String::from_utf8_lossy(&self.buf[..end]).to_ascii_lowercase();
        self.buf.drain(..end);
        let length = head.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok());
        Some((head.split_whitespace().nth(1)?.to_string(), length.unwrap_or(0)))
    }

    fn answer(&mut self, status: &str, length: u64, more: &str) -> Option<()> {
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n{more}\r\n");
        self.stream.write_all(head.as_bytes()).ok()
    }
}

/// `mbps` each way, `delay` before each answer.
fn serve(mbps: f64, delay: Duration, fault: Fault) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server {
        base: format!("http://{}", listener.local_addr().unwrap()),
        down: Arc::default(),
        up: Arc::default(),
        open: Arc::default(),
        paths: Arc::default(),
        stop: Arc::default(),
        looked: Arc::default(),
    };
    let lines = Arc::new((Line::new(mbps), Line::new(mbps)));
    let (down, up, open) = (server.down.clone(), server.up.clone(), server.open.clone());
    let (paths, stop, looked) = (server.paths.clone(), server.stop.clone(), server.looked.clone());
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            stream.set_nodelay(true).unwrap();
            let (lines, down, up, open, paths) = (lines.clone(), down.clone(), up.clone(), open.clone(), paths.clone());
            let looked = looked.clone();
            thread::spawn(move || {
                open.fetch_add(1, Ordering::SeqCst);
                let mut conn = Conn { stream, buf: Vec::new() };
                while let Some((path, length)) = conn.head() {
                    paths.lock().unwrap().push(path.clone());
                    if one(&mut conn, &path, length, &lines, (&down, &up), delay, (fault, &looked)).is_none() {
                        break;
                    }
                }
                let _ = conn.stream.shutdown(Shutdown::Both);
                open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    server
}

/// Holds the connection without a word until the test looks whether the other side has left.
fn hold(conn: &mut Conn, looked: &AtomicBool) -> Option<()> {
    conn.stream.set_read_timeout(Some(Duration::from_millis(100))).ok()?;
    let until = Instant::now() + Duration::from_secs(20);
    let mut rest = [0; PIECE];
    while Instant::now() < until {
        // What was sent before the end stands in front of the end.
        let got = if looked.load(Ordering::SeqCst) { conn.stream.read(&mut rest) } else { conn.stream.peek(&mut rest) };
        match got {
            Ok(0) => break,
            Err(e) if !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
            Ok(_) if looked.load(Ordering::SeqCst) => {}
            _ => thread::sleep(Duration::from_millis(20)),
        }
    }
    None
}

fn refuse(conn: &mut Conn, status: u16, more: &str) -> Option<()> {
    conn.answer(&format!("{status} No"), 2, &format!("Connection: close\r\n{more}"))?;
    conn.stream.write_all(b"no").ok()?;
    // Whatever is still coming is read, or the answer would be lost with the connection.
    let _ = conn.stream.shutdown(Shutdown::Write);
    let _ = std::io::copy(&mut conn.stream, &mut std::io::sink());
    None
}

fn one(
    conn: &mut Conn,
    path: &str,
    length: u64,
    lines: &(Line, Line),
    (down, up): (&AtomicU64, &AtomicU64),
    delay: Duration,
    (fault, looked): (Fault, &AtomicBool),
) -> Option<()> {
    let bytes: u64 = path.split_once("bytes=").and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
    let ping = path == "/__down?bytes=0";
    let hits = |p: &str| if p == "ping" { ping } else { !ping && path.starts_with(p) };
    match fault {
        // As the real server does.
        _ if bytes.max(length) >= 10 * MB => return refuse(conn, 403, ""),
        Fault::Refuse(p, status) if hits(p) => return refuse(conn, status, ""),
        Fault::Quota(most) if down.load(Ordering::SeqCst) + up.load(Ordering::SeqCst) >= most => {
            return refuse(conn, 429, "Retry-After: 3600\r\n");
        }
        Fault::Mute(p) if hits(p) => return hold(conn, looked),
        Fault::Page => {
            conn.answer("200 OK", 5, "")?;
            return conn.stream.write_all(b"<html").ok();
        }
        Fault::Redirect => return conn.answer("302 Found", 0, "Location: http://127.0.0.1:1/\r\n"),
        Fault::Garbage => {
            conn.stream.write_all(b"\x00\x01 what?\r\n\r\n").ok()?;
            return None;
        }
        _ => {}
    }
    let after = |total: u64| match fault {
        Fault::Stall(p, n) if hits(p) && total >= n => Some(true),
        Fault::Cut(p, n) if hits(p) && total >= n => Some(false),
        _ => None,
    };
    if path.starts_with("/__up") {
        let mut left = length - conn.buf.len() as u64;
        conn.buf.clear();
        let mut piece = [0; PIECE];
        while left > 0 {
            let want = (left as usize).min(PIECE);
            let n = conn.stream.read(&mut piece[..want]).ok().filter(|n| *n > 0)?;
            left -= n as u64;
            lines.1.pass(n);
            match after(up.fetch_add(n as u64, Ordering::SeqCst)) {
                Some(true) => return hold(conn, looked),
                Some(false) => return None,
                None => {}
            }
        }
        thread::sleep(delay);
        return conn.answer("200 OK", 0, "cf-ray: 8a1b2c3d4e5f-KBP\r\n");
    }
    thread::sleep(delay);
    conn.answer("200 OK", bytes, "cf-ray: 8a1b2c3d4e5f-KBP\r\ncf-meta-ip: 203.0.113.7\r\n")?;
    let piece = [7; PIECE];
    let mut left = bytes;
    while left > 0 {
        let n = (left as usize).min(PIECE);
        lines.0.pass(n);
        conn.stream.write_all(&piece[..n]).ok()?;
        left -= n as u64;
        match after(down.fetch_add(n as u64, Ordering::SeqCst)) {
            Some(true) => return hold(conn, looked),
            Some(false) => return None,
            None => {}
        }
    }
    Some(())
}

fn quick(server: &Server) -> Options {
    Options {
        server: server.base.clone(),
        limits: Limits {
            phase: Duration::from_millis(2500),
            grace: Duration::from_millis(1500),
            ping: Duration::from_secs(2),
            total: Duration::from_secs(12),
            stall: Duration::from_millis(1200),
            down_bytes: 100 * MB,
            up_bytes: 100 * MB,
        },
        connect_timeout: Duration::from_secs(2),
    }
}

fn test(opts: &Options) -> Outcome {
    run(opts, &CancelToken::new(), &|_| {})
}

fn near(got: Option<f64>, want: f64, within: f64) {
    let got = got.expect("a speed");
    assert!((got / want - 1.0).abs() < within, "{got} instead of {want}");
}

/// The tests here measure time, so they take turns.
fn turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

#[test]
fn a_complete_test_measures_the_line() {
    let _turn = turn();
    let server = serve(40.0, Duration::from_millis(15), Fault::None);
    let seen = Mutex::new(Vec::<Live>::new());
    let out = run(&quick(&server), &CancelToken::new(), &|live| seen.lock().unwrap().push(live));
    assert_eq!(out.failure, None);
    near(out.live.down, 40.0, 0.15);
    near(out.live.up, 40.0, 0.15);
    let ping = out.live.ping.unwrap();
    assert!((14.0..40.0).contains(&ping), "{ping}");
    assert!(out.live.jitter.is_some());
    assert_eq!((out.colo.as_deref(), out.proxied), (Some("KBP"), false));
    let real = server.down.load(Ordering::SeqCst) + server.up.load(Ordering::SeqCst);
    assert!(out.live.used.abs_diff(real) < 3 * MB, "{} of {real}", out.live.used);

    let seen = seen.into_inner().unwrap();
    for phase in [Phase::Connecting, Phase::Ping, Phase::Download, Phase::Upload] {
        assert!(seen.iter().any(|l| l.phase == phase), "{phase:?}");
    }
    let transfer = seen.iter().filter(|l| l.phase >= Phase::Download).count();
    assert!((15..=70).contains(&transfer), "5 to 10 reports a second, not {transfer} in all");
    assert!(seen.iter().all(|l| l.now.is_finite() && (0.0..=1.0).contains(&l.part)));
    assert!(seen.windows(2).all(|w| w[0].part <= w[1].part && w[0].used <= w[1].used));
}

#[test]
fn the_traffic_limit_ends_a_phase_early() {
    let _turn = turn();
    let server = serve(200.0, Duration::from_millis(2), Fault::None);
    let mut opts = quick(&server);
    (opts.limits.down_bytes, opts.limits.up_bytes) = (20 * MB, 15 * MB);
    let started = Instant::now();
    let out = test(&opts);
    assert_eq!(out.failure, None);
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    assert!(server.down.load(Ordering::SeqCst) <= 20 * MB && server.up.load(Ordering::SeqCst) <= 15 * MB);
    near(out.live.down, 200.0, 0.25);
    near(out.live.up, 200.0, 0.25);
}

#[test]
fn a_refusal_ends_the_test_at_once() {
    let _turn = turn();
    for (path, status) in [("ping", 403), ("/__down", 429), ("/__up", 403), ("/__up", 503)] {
        let server = serve(100.0, Duration::ZERO, Fault::Refuse(path, status));
        let started = Instant::now();
        let out = test(&quick(&server));
        let want = if status == 429 { Failure::Limited(None) } else { Failure::Refused(status) };
        assert_eq!(out.failure, Some(want), "{path}");
        assert_eq!(out.live.up, None, "{path}");
        assert_eq!(out.live.down.is_some(), path == "/__up", "{path}");
        assert!(started.elapsed() < Duration::from_secs(5), "{path}: {:?}", started.elapsed());
        // It is not asked again and again.
        let asked =
            server.paths.lock().unwrap().iter().filter(|p| **p != "/__down?bytes=0" && p.starts_with(path)).count();
        assert!(asked <= 8, "{path}: {asked}");
    }
}

/// On a fast line the requests grow, but never to a size the server refuses.
#[test]
fn a_fast_line_is_measured_with_requests_the_server_takes() {
    let _turn = turn();
    let server = serve(600.0, Duration::from_millis(5), Fault::None);
    let mut opts = quick(&server);
    let real = Limits::default();
    (opts.limits.down_bytes, opts.limits.up_bytes) = (real.down_bytes, real.up_bytes);
    let out = test(&opts);
    assert_eq!(out.failure, None);
    near(out.live.down, 600.0, 0.25);
    near(out.live.up, 600.0, 0.25);
}

/// At 100 Mbit/s: 12.5 MB a second. `down` ends the download by its own limit.
fn with_quota(quota: u64, down: u64) -> (Outcome, usize) {
    let server = serve(100.0, Duration::from_millis(2), Fault::Quota(quota));
    let mut opts = quick(&server);
    opts.limits.phase = Duration::from_millis(3500);
    opts.limits.down_bytes = down;
    let out = test(&opts);
    let asked = server.paths.lock().unwrap().iter().filter(|p| *p == "/__up").count();
    (out, asked)
}

#[test]
fn an_early_limit_leaves_no_number() {
    let _turn = turn();
    let (out, up) = with_quota(5 * MB, 100 * MB);
    assert_eq!(out.failure, Some(Failure::Limited(Some(60))));
    assert!(out.live.ping.is_some());
    assert_eq!((out.live.down, out.live.up, up), (None, None, 0));
}

#[test]
fn a_late_limit_keeps_the_download_and_the_upload_is_asked_once() {
    let _turn = turn();
    let (out, up) = with_quota(32 * MB, 100 * MB);
    assert_eq!(out.failure, Some(Failure::Limited(Some(60))));
    near(out.live.down, 100.0, 0.15);
    assert_eq!(out.live.up, None);
    assert!((1..=4).contains(&up), "one request a connection, not {up}");
}

#[test]
fn a_limit_in_the_upload_keeps_what_was_measured() {
    let _turn = turn();
    let (early, _) = with_quota(20 * MB, 15 * MB);
    assert_eq!((early.failure, early.live.up), (Some(Failure::Limited(Some(60))), None));
    near(early.live.down, 100.0, 0.2);
    let (late, _) = with_quota(49 * MB, 15 * MB);
    assert_eq!(late.failure, None);
    near(late.live.down, 100.0, 0.2);
    near(late.live.up, 100.0, 0.2);
}

#[test]
fn another_answer_than_asked_for_is_not_a_result() {
    let _turn = turn();
    for fault in [Fault::Page, Fault::Redirect, Fault::Garbage] {
        let server = serve(100.0, Duration::ZERO, fault);
        let out = test(&quick(&server));
        assert_eq!(out.failure, Some(Failure::Changed), "{fault:?}");
        assert_eq!((out.live.ping, out.live.down), (None, None));
    }
}

#[test]
fn silence_ends_with_a_reason_and_never_hangs() {
    let _turn = turn();
    for (fault, want) in [
        (Fault::Mute("ping"), Failure::NoAnswer),
        (Fault::Mute("/__down"), Failure::NoAnswer),
        (Fault::Mute("/__up"), Failure::Stalled),
        (Fault::Stall("/__down", 2 * MB), Failure::Stalled),
        (Fault::Stall("/__up", 2 * MB), Failure::Stalled),
    ] {
        let server = serve(100.0, Duration::ZERO, fault);
        let started = Instant::now();
        let out = test(&quick(&server));
        assert_eq!(out.failure, Some(want), "{fault:?}");
        assert!(started.elapsed() < Duration::from_secs(8), "{fault:?}: {:?}", started.elapsed());
        all_closed(&server, Duration::from_secs(1));
    }
}

#[test]
fn a_broken_connection_is_told() {
    let _turn = turn();
    for path in ["/__down", "/__up"] {
        let server = serve(100.0, Duration::ZERO, Fault::Cut(path, 3 * MB));
        let out = test(&quick(&server));
        assert_eq!(out.failure, Some(Failure::Cut), "{path}");
        assert_eq!(out.live.up, None);
    }
}

#[test]
fn no_server_is_offline() {
    let _turn = turn();
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let opts = Options { server: format!("http://127.0.0.1:{port}"), ..Options::default() };
    let started = Instant::now();
    assert_eq!(test(&opts).failure, Some(Failure::Offline));
    assert!(started.elapsed() < Duration::from_secs(7), "{:?}", started.elapsed());
}

fn all_closed(server: &Server, within: Duration) {
    server.looked.store(true, Ordering::SeqCst);
    let until = Instant::now() + within;
    while server.open.load(Ordering::SeqCst) > 0 && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(server.open.load(Ordering::SeqCst), 0, "connections left open");
}

/// In every phase, also with a connection that takes nothing any more.
#[test]
fn a_stop_closes_every_connection_at_once() {
    let _turn = turn();
    for (at, fault) in [
        (Phase::Connecting, Fault::Mute("ping")),
        (Phase::Download, Fault::None),
        (Phase::Download, Fault::Mute("/__down")),
        (Phase::Upload, Fault::None),
        (Phase::Upload, Fault::Stall("/__up", MB)),
    ] {
        let server = serve(30.0, Duration::from_millis(5), fault);
        let mut opts = quick(&server);
        opts.limits.stall = Duration::from_secs(10);
        let (cancel, (tx, rx)) = (CancelToken::new(), mpsc::channel());
        let token = cancel.clone();
        let running = thread::spawn(move || {
            run(&opts, &token, &|live| {
                let _ = tx.send(live.phase);
            })
        });
        while rx.recv_timeout(Duration::from_secs(10)).expect("the phase") != at {}
        thread::sleep(Duration::from_millis(700));
        let stopped = Instant::now();
        cancel.cancel();
        let out = running.join().unwrap();
        assert_eq!(out.failure, Some(Failure::Stopped), "{at:?} {fault:?}");
        assert!(stopped.elapsed() < Duration::from_millis(700), "{at:?} {fault:?}: {:?}", stopped.elapsed());
        all_closed(&server, Duration::from_millis(500));
    }
}

/// The downloads at 1 and 5 Mbit/s are only as good as the way there: a program that inspects plain
/// HTTP (an antivirus) may hold the first 100 KB of each answer back.
/// `cargo test -p echo-brain --release --test speedtest_mock -- --ignored --nocapture`
#[test]
#[ignore = "two minutes; prints how exact the test is at different speeds"]
fn accuracy_table() {
    for (mbps, delay) in [(1.0, 20), (5.0, 20), (25.0, 20), (100.0, 10), (300.0, 10), (1000.0, 5), (2500.0, 5)] {
        let server = serve(mbps, Duration::from_millis(delay), Fault::None);
        let started = Instant::now();
        let out = test(&Options { server: server.base.clone(), ..Options::default() });
        let off = |v: Option<f64>| v.map_or(f64::NAN, |v| (v / mbps - 1.0) * 100.0);
        println!(
            "{mbps:>6} Mbit/s: down {:>8.2} ({:+.1}%)  up {:>8.2} ({:+.1}%)  ping {:.1}/{delay} ms  {:.0} MB  {:.1} s  {:?}",
            out.live.down.unwrap_or(f64::NAN),
            off(out.live.down),
            out.live.up.unwrap_or(f64::NAN),
            off(out.live.up),
            out.live.ping.unwrap_or(f64::NAN),
            out.live.used as f64 / 1e6,
            started.elapsed().as_secs_f64(),
            out.failure,
        );
    }
}
