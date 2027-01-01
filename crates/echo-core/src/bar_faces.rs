//! Data and layout of the bar widgets with live faces: sampling schedule, formatting, sizes.

use std::time::Duration;

use crate::quota_view::Quota;
pub use crate::quota_view::IDS as QUOTA_IDS;

/// What the faces show; `None` means not known (yet).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readings {
    pub cpu: Option<f64>,
    pub ram: Option<f64>,
    pub gpu: Option<f64>,
    /// Bytes per second.
    pub down: Option<f64>,
    pub up: Option<f64>,
    pub ping_ms: Option<u32>,
    /// Claude, ChatGPT, Gemini.
    pub quota: [Quota; 3],
    /// Used and total memory, bytes.
    pub ram_bytes: Option<(u64, u64)>,
    /// Logical processors.
    pub cores: Option<usize>,
    /// Fixed drives: letter, used and total bytes.
    pub disks: Vec<(String, u64, u64)>,
    /// Currency code and its price in the second code.
    pub rate: Option<(String, f64, String)>,
    pub crypto: Option<Crypto>,
    /// Seconds since `crypto` was read, when the service could not be asked for a newer one.
    pub crypto_age: Option<u64>,
    /// Set while the last read of the rate or the price failed; an older value stays.
    pub rate_failed: Option<Failed>,
    pub crypto_failed: Option<Failed>,
}

/// A read that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failed {
    /// When it may be tried again.
    pub retry_in: Duration,
    /// Nobody answered, as opposed to an answer that did not help.
    pub offline: bool,
}

/// The coin of the ticker.
#[derive(Clone, Debug, PartialEq)]
pub struct Crypto {
    pub coin: String,
    pub price: f64,
    pub quote: String,
    /// Change over 24 hours, percent.
    pub change: f64,
}

/// Padding, gap and type sizes of the ticker (the old chip's `px-2 gap-1`, `text-sm`, `text-xs`).
pub const TICKER_PAD: f32 = 8.0;
pub const TICKER_GAP: f32 = 4.0;
pub const TICKER_SIZE: f32 = 14.0;
pub const TICKER_CHANGE_SIZE: f32 = 12.0;

/// Shift a centred `size` rect down so its baseline matches a centred `base` rect.
pub fn baseline_shift(base: f32, size: f32) -> f32 {
    // Segoe UI ascent 1.079 and descent 0.251 put a centred baseline 0.414 * size below mid.
    0.414 * (base - size)
}

/// `+0.2%`, `-12.3%`.
pub fn crypto_change(change: f64) -> String {
    format!("{}{change:.1}%", if change >= 0.0 { "+" } else { "" })
}

/// Width of `text` in the bar's font, rounded up: layout runs before anything is measured,
/// so every character is taken a little wider than Segoe UI draws it.
fn text_width(text: &str, size: f32) -> f32 {
    let em: f32 = text
        .chars()
        .map(|c| match c {
            '.' | ',' | ' ' | ':' | 'I' => 0.30,
            '-' => 0.44,
            '0'..='9' | '$' => 0.60,
            '+' => 0.72,
            'M' | 'W' => 0.98,
            '%' => 0.86,
            'A'..='Z' => 0.75,
            'a'..='z' => 0.60,
            _ => 0.75,
        })
        .sum();
    (em * size).ceil()
}

/// Width of the ticker widget: symbol, price and change with their gaps and padding.
pub fn ticker_width(c: &Crypto) -> f32 {
    text_width(&c.coin, TICKER_SIZE)
        + text_width(&crypto_price(c.price, &c.quote), TICKER_SIZE)
        + text_width(&crypto_change(c.change), TICKER_CHANGE_SIZE)
        + 2.0 * (TICKER_GAP + TICKER_PAD)
}

/// Ticker price as the old Echo wrote it: `$1,575`, `$2.40`, `41,000 CHF`.
pub fn crypto_price(price: f64, quote: &str) -> String {
    let number = if price >= 1000.0 {
        let digits = format!("{price:.0}");
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        out
    } else if price >= 1.0 {
        format!("{price:.2}")
    } else if price >= 0.01 {
        format!("{price:.4}")
    } else {
        format!("{price:.6}")
    };
    match quote {
        "USD" => format!("${number}"),
        "EUR" => format!("€{number}"),
        "UAH" => format!("₴{number}"),
        other => format!("{number} {other}"),
    }
}

/// Date under the bar clock: `Sat, Dec 26` / `сб, 26 груд.`. `weekday` 0 is Sunday.
pub fn date_label(month: u16, day: u16, weekday: u16, uk: bool) -> String {
    const EN_DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const UK_DAYS: [&str; 7] = ["нд", "пн", "вт", "ср", "чт", "пт", "сб"];
    const EN_MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const UK_MONTHS: [&str; 12] =
        ["січ.", "лют.", "бер.", "квіт.", "трав.", "черв.", "лип.", "серп.", "вер.", "жовт.", "лист.", "груд."];
    let w = usize::from(weekday % 7);
    let m = usize::from(month.clamp(1, 12) - 1);
    if uk {
        format!("{}, {day} {}", UK_DAYS[w], UK_MONTHS[m])
    } else {
        format!("{}, {} {day}", EN_DAYS[w], EN_MONTHS[m])
    }
}

/// `December 26` / `26 грудня`, the date face of the clock.
pub fn long_date(month: u16, day: u16, uk: bool) -> String {
    const EN: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const UK: [&str; 12] = [
        "січня",
        "лютого",
        "березня",
        "квітня",
        "травня",
        "червня",
        "липня",
        "серпня",
        "вересня",
        "жовтня",
        "листопада",
        "грудня",
    ];
    let m = usize::from(month.clamp(1, 12) - 1);
    if uk {
        format!("{day} {}", UK[m])
    } else {
        format!("{} {day}", EN[m])
    }
}

/// Which readings the layout asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    pub cpu: bool,
    pub ram: bool,
    pub gpu: bool,
    pub net: bool,
    pub ping: bool,
    pub quota: [bool; 3],
    pub rate: bool,
    pub crypto: bool,
    /// What only the System Load popup shows: sizes, cores, drives.
    pub detail: bool,
}

impl Needs {
    pub fn from_widgets<'a>(ids: impl Iterator<Item = &'a str>) -> Needs {
        let mut n = Needs::default();
        for id in ids {
            match id {
                "cpu" => n.cpu = true,
                "ram" => n.ram = true,
                "hardware" => (n.cpu, n.ram) = (true, true),
                "gpu" => n.gpu = true,
                "network" => n.net = true,
                "ping" => n.ping = true,
                "currency" => n.rate = true,
                "crypto" => n.crypto = true,
                // Off with its provider (echo-app, quota_sources.rs).
                "quota_gemini" => {}
                _ => {
                    if let Some(i) = QUOTA_IDS.iter().position(|q| *q == id) {
                        n.quota[i] = true;
                    }
                }
            }
        }
        n
    }

    /// The same plus what the System Load popup shows.
    pub fn with_system_load(self) -> Needs {
        Needs { cpu: true, ram: true, gpu: true, detail: true, ..self }
    }

    /// Cheap local counters.
    pub fn fast(self) -> Needs {
        Needs { cpu: self.cpu, ram: self.ram, gpu: self.gpu, net: self.net, detail: self.detail, ..Needs::default() }
    }

    /// Readings that may block: ping, quotas, rates.
    pub fn slow(self) -> Needs {
        Needs { ping: self.ping, quota: self.quota, rate: self.rate, crypto: self.crypto, ..Needs::default() }
    }

    pub fn any(self) -> bool {
        self != Needs::default()
    }

    pub fn union(self, o: Needs) -> Needs {
        Needs {
            cpu: self.cpu || o.cpu,
            ram: self.ram || o.ram,
            gpu: self.gpu || o.gpu,
            net: self.net || o.net,
            detail: self.detail || o.detail,
            ping: self.ping || o.ping,
            quota: std::array::from_fn(|i| self.quota[i] || o.quota[i]),
            rate: self.rate || o.rate,
            crypto: self.crypto || o.crypto,
        }
    }
}

impl Readings {
    /// Takes the fields `needs` names from `new`.
    pub fn merge(&mut self, needs: Needs, new: &Readings) {
        if needs.cpu {
            self.cpu = new.cpu;
        }
        if needs.ram {
            self.ram = new.ram;
        }
        if needs.gpu {
            self.gpu = new.gpu;
        }
        if needs.detail {
            (self.ram_bytes, self.cores) = (new.ram_bytes, new.cores);
            self.disks.clone_from(&new.disks);
        }
        if needs.net {
            (self.down, self.up) = (new.down, new.up);
        }
        if needs.ping {
            self.ping_ms = new.ping_ms;
        }
        for i in 0..3 {
            if needs.quota[i] {
                self.quota[i].clone_from(&new.quota[i]);
            }
        }
        if needs.rate {
            self.rate_failed = new.rate_failed;
        }
        if needs.crypto {
            self.crypto_failed = new.crypto_failed;
        }
        if needs.rate && new.rate.is_some() {
            self.rate.clone_from(&new.rate);
        }
        if needs.crypto && new.crypto.is_some() {
            self.crypto.clone_from(&new.crypto);
            self.crypto_age = new.crypto_age;
        }
    }
}

/// "12 min ago", for a reading that could not be refreshed.
pub fn age_text(secs: u64) -> String {
    let (key, n) = match secs {
        0..3600 => ("{n} min ago", (secs / 60).max(1)),
        3600..172_800 => ("{n} h ago", secs / 3600),
        _ => ("{n} days ago", secs / 86_400),
    };
    crate::i18n::tr_args(key, &[("n", &n.to_string())])
}

/// Local counters: at most once per this.
pub const HARDWARE_EVERY: Duration = Duration::from_secs(2);
pub const PING_EVERY: Duration = Duration::from_secs(5);
pub const QUOTA_EVERY: Duration = Duration::from_secs(60);
pub const RATE_EVERY: Duration = Duration::from_secs(1800);
pub const WEATHER_EVERY: Duration = Duration::from_secs(900);
/// The network needs a moment after the PC wakes.
pub const AFTER_WAKE: Duration = Duration::from_secs(8);

/// When something is read next; due at once to begin with.
#[derive(Clone, Copy, Debug, Default)]
pub struct Due {
    at: Duration,
    failing: bool,
}

impl Due {
    pub fn left(&self, now: Duration) -> Duration {
        self.at.saturating_sub(now)
    }

    /// Being read now; `every` holds unless [`Self::failed`] follows.
    pub fn asked(&mut self, now: Duration, every: Duration) {
        *self = Due { at: now + every, failing: false };
    }

    pub fn failed(&mut self, now: Duration, retry_in: Duration) {
        *self = Due { at: now + retry_in, failing: true };
    }

    pub fn failing(&self) -> bool {
        self.failing
    }

    pub fn at_once(&mut self) {
        self.at = Duration::ZERO;
    }

    /// The PC is awake again: what is due or failed waits only for the network.
    pub fn woke(&mut self, now: Duration) {
        if self.failing || self.left(now) < AFTER_WAKE {
            self.at = now + AFTER_WAKE;
        }
    }
}

const RATE: usize = 3;
const CRYPTO: usize = 4;

/// When each group is read next. Pass empty needs while the bar is hidden.
#[derive(Clone, Debug, Default)]
pub struct Schedule {
    due: [Due; 5],
}

fn group(needs: Needs, i: usize) -> Needs {
    match i {
        0 => needs.fast(),
        1 => Needs { ping: needs.ping, ..Needs::default() },
        2 => Needs { quota: needs.quota, ..Needs::default() },
        RATE => Needs { rate: needs.rate, ..Needs::default() },
        _ => Needs { crypto: needs.crypto, ..Needs::default() },
    }
}

const EVERY: [Duration; 5] = [HARDWARE_EVERY, PING_EVERY, QUOTA_EVERY, RATE_EVERY, RATE_EVERY];

impl Schedule {
    fn take(&mut self, needs: Needs, now: Duration, groups: std::ops::Range<usize>) -> Needs {
        let mut out = Needs::default();
        for i in groups {
            let g = group(needs, i);
            if !g.any() || !self.due[i].left(now).is_zero() {
                continue;
            }
            self.due[i].asked(now, EVERY[i]);
            out = out.union(g);
        }
        out
    }

    /// `readings` arrived for `answered`: a failed rate or price is asked for again when its
    /// source allows, on its own.
    pub fn answered(&mut self, answered: Needs, readings: &Readings, now: Duration) {
        for (i, asked, failed) in
            [(RATE, answered.rate, readings.rate_failed), (CRYPTO, answered.crypto, readings.crypto_failed)]
        {
            if let Some(f) = failed.filter(|_| asked) {
                self.due[i].failed(now, f.retry_in);
            }
        }
    }

    /// The shared cache holds a newer rate or price: read it now.
    pub fn fresh(&mut self, rate: bool, crypto: bool) {
        for (i, fresh) in [(RATE, rate), (CRYPTO, crypto)] {
            if fresh {
                self.due[i].at_once();
            }
        }
    }

    /// The PC is awake again.
    pub fn woke(&mut self, now: Duration) {
        self.due[2..].iter_mut().for_each(|d| d.woke(now));
    }

    /// Local counters to read now.
    pub fn due_fast(&mut self, needs: Needs, now: Duration) -> Needs {
        self.take(needs, now, 0..1)
    }

    /// Blocking readings to read now.
    pub fn due_slow(&mut self, needs: Needs, now: Duration) -> Needs {
        self.take(needs, now, 1..5)
    }

    /// Time until something is due; `None` when nothing is wanted.
    pub fn next_in(&self, needs: Needs, now: Duration) -> Option<Duration> {
        (0..5).filter(|&i| group(needs, i).any()).map(|i| self.due[i].left(now)).min()
    }

    /// Forget when anything was read.
    pub fn reset(&mut self) {
        self.due = Default::default();
    }

    pub fn reset_quotas(&mut self) {
        self.due[2].at_once();
    }

    /// What is wanted changed: the groups that gained something are read at once. Closing a
    /// popup asks nothing again, so toggling it cannot hammer a public service.
    pub fn gained(&mut self, old: Needs, new: Needs) {
        for (i, due) in self.due.iter_mut().enumerate() {
            let was = group(old, i);
            if was.union(group(new, i)) != was {
                due.at_once();
            }
        }
    }
}

pub fn format_throughput(bytes: f64) -> String {
    if bytes < 1024.0 {
        format!("{bytes:.0} B/s")
    } else if bytes < 1024.0 * 1024.0 {
        format!("{:.1} KiB/s", bytes / 1024.0)
    } else {
        format!("{:.1} MiB/s", bytes / (1024.0 * 1024.0))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Ring,
    Bars,
    Percent,
}

pub fn style(variant: &str) -> Style {
    match variant {
        "bars" => Style::Bars,
        "percent" => Style::Percent,
        _ => Style::Ring,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gauge {
    pub label: &'static str,
    /// 0..=1
    pub fraction: Option<f32>,
    pub text: String,
}

/// The readings of a hardware or network widget; `ms` is the localized unit.
pub fn gauges(id: &str, r: &Readings, ms: &str) -> Vec<Gauge> {
    let none = || "—".to_string();
    let gauge = |label, value: Option<f64>, full: f64, text: &dyn Fn(f64) -> String| Gauge {
        label,
        fraction: value.map(|v| (v / full).clamp(0.0, 1.0) as f32),
        text: value.map_or_else(none, text),
    };
    let percent = |v: f64| format!("{:.0}%", v.clamp(0.0, 100.0));
    let speed = |v: f64| format_throughput(v);
    // Network gauges are full at 100 MiB/s, ping at 200 ms.
    let full = 100.0 * 1024.0 * 1024.0;
    match id {
        "cpu" => vec![gauge("CPU", r.cpu, 100.0, &percent)],
        "ram" => vec![gauge("RAM", r.ram, 100.0, &percent)],
        "gpu" => vec![gauge("GPU", r.gpu, 100.0, &percent)],
        "hardware" => vec![gauge("CPU", r.cpu, 100.0, &percent), gauge("RAM", r.ram, 100.0, &percent)],
        "network" => vec![gauge("↓", r.down, full, &speed), gauge("↑", r.up, full, &speed)],
        "ping" => vec![gauge("ms", r.ping_ms.map(f64::from), 200.0, &|v| format!("{v:.0} {ms}"))],
        _ => Vec::new(),
    }
}

/// Width along a full bar of the faces defined here; `None` for other widgets.
pub fn width(id: &str, variant: &str) -> Option<f32> {
    let s = style(variant);
    Some(match id {
        "cpu" | "ram" | "gpu" => match s {
            Style::Ring => 38.0,
            Style::Bars => 68.0,
            Style::Percent => 76.0,
        },
        "ping" => match s {
            Style::Ring => 38.0,
            Style::Bars => 68.0,
            Style::Percent => 64.0,
        },
        "network" => match s {
            Style::Ring => 76.0,
            Style::Bars => 68.0,
            Style::Percent => 100.0,
        },
        "hardware" => match s {
            Style::Ring => 76.0,
            Style::Bars => 68.0,
            Style::Percent => 76.0,
        },
        "quota_claude" | "quota_chatgpt" | "quota_gemini" => {
            if variant == "chip" {
                80.0
            } else {
                38.0
            }
        }
        "speedtest" => {
            if variant == "details" {
                168.0
            } else {
                84.0
            }
        }
        "weather" => match variant {
            "day" => 240.0,
            "week" => 300.0,
            "details" => 172.0,
            _ => 48.0,
        },
        "currency" => 100.0,
        "crypto" => 128.0,
        _ => return None,
    })
}

/// Hour and minute hand angles in degrees clockwise from 12, from "HH:MM".
pub fn clock_hands(clock: &str) -> Option<(f32, f32)> {
    let (h, m) = clock.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    Some(((h % 12) as f32 * 30.0 + m as f32 * 0.5, m as f32 * 6.0))
}

const PASSWORD_CHARS: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789!@#$%^&*-_=+?";

/// A password from random bytes, without modulo bias; `None` if the bytes ran out.
pub fn password(random: &[u8], length: usize) -> Option<String> {
    let n = PASSWORD_CHARS.len();
    let limit = 256 / n * n;
    let out: String = random
        .iter()
        .map(|&b| usize::from(b))
        .filter(|&b| b < limit)
        .take(length)
        .map(|b| char::from(PASSWORD_CHARS[b % n]))
        .collect();
    (out.len() == length).then_some(out)
}

/// GPU load from per-process engine counters: the busiest engine of any adapter.
pub fn gpu_load<'a>(samples: impl Iterator<Item = (&'a str, f64)>) -> f64 {
    let mut engines: std::collections::BTreeMap<&str, f64> = Default::default();
    for (name, value) in samples {
        // "pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D": one engine across processes.
        let engine = name.find("luid_").map_or(name, |i| &name[i..]);
        *engines.entry(engine).or_default() += value;
    }
    engines.values().fold(0.0, |a: f64, &b| a.max(b)).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn ticker_grows_with_its_text() {
        let c = |coin: &str, price, change| Crypto { coin: coin.into(), price, quote: "USD".into(), change };
        let short = ticker_width(&c("ETH", 1575.0, 0.2));
        let long = ticker_width(&c("BTC", 104_250.0, -12.35));
        assert!(long > short + 15.0, "{short} {long}");
        assert!(long > 128.0, "the old fixed slot clipped {long}");
        assert!(short <= 140.0, "{short}");
        assert_eq!(crypto_change(0.0), "+0.0%");
        assert_eq!(crypto_change(-12.5), "-12.5%");
    }

    #[test]
    fn smaller_ticker_text_shifts_down_to_share_baseline() {
        let dy = baseline_shift(TICKER_SIZE, TICKER_CHANGE_SIZE);
        assert!((dy - 0.828).abs() < 1e-4, "{dy}");
        assert_eq!(baseline_shift(TICKER_SIZE, TICKER_SIZE), 0.0);
    }

    #[test]
    fn needs_come_from_widgets() {
        let n = Needs::from_widgets(["hardware", "quota_chatgpt", "clock"].into_iter());
        assert!(n.cpu && n.ram && n.quota[1] && !n.gpu && !n.rate);
        assert!(!Needs::from_widgets(["clock"].into_iter()).any());
    }

    #[test]
    fn nothing_is_due_without_needs() {
        let mut s = Schedule::default();
        assert!(!s.due_fast(Needs::default(), S(1)).any());
        assert!(!s.due_slow(Needs::default(), S(1)).any());
        assert_eq!(s.next_in(Needs::default(), S(1)), None);
    }

    #[test]
    fn each_group_has_its_own_period_and_stays_under_one_hertz() {
        let needs = Needs::from_widgets(["cpu", "ping", "currency"].into_iter());
        let mut s = Schedule::default();
        assert!(s.due_fast(needs, S(10)).cpu);
        let slow = s.due_slow(needs, S(10));
        assert!(slow.ping && slow.rate);
        assert!(!s.due_fast(needs, S(11)).any());
        assert!(HARDWARE_EVERY >= S(1));
        assert_eq!(s.next_in(needs, S(11)), Some(S(1)));
        assert!(s.due_fast(needs, S(12)).cpu);
        let slow = s.due_slow(needs, S(15));
        assert!(slow.ping && !slow.rate);
        s.reset();
        assert!(s.due_slow(needs, S(16)).rate);
    }

    #[test]
    fn a_failed_price_is_asked_again_when_its_source_allows_and_the_rate_keeps_its_rhythm() {
        let needs = Needs::from_widgets(["crypto", "currency"].into_iter());
        let crypto = Needs { crypto: true, ..Needs::default() };
        let failed =
            |secs| Readings { crypto_failed: Some(Failed { retry_in: S(secs), offline: true }), ..Readings::default() };
        let mut s = Schedule::default();
        assert_eq!(s.due_slow(needs, S(0)), needs);
        s.answered(needs, &failed(30), S(2));
        let mut now = 2;
        for (wait, next) in [(30, 60), (60, 120), (120, 300), (300, 300), (300, 300)] {
            assert!(!s.due_slow(needs, S(now + wait - 1)).any());
            assert_eq!(s.next_in(needs, S(now)), Some(S(wait)));
            now += wait;
            // Only the price: the rate has its own half an hour.
            assert_eq!(s.due_slow(needs, S(now)), crypto);
            s.answered(crypto, &failed(next), S(now));
        }
        now += 300;
        assert_eq!(s.due_slow(needs, S(now)), crypto);
        s.answered(crypto, &Readings::default(), S(now + 1));
        let rate = s.due_slow(needs, S(1800));
        assert!(rate.rate && !rate.crypto);
        // A success returns to the normal rhythm.
        assert!(!s.due_slow(needs, S(now + 1799)).crypto);
        assert!(s.due_slow(needs, S(now + 1800)).crypto);
    }

    #[test]
    fn after_sleep_what_failed_or_is_due_waits_for_the_network_only() {
        let needs = Needs::from_widgets(["crypto", "currency", "quota_claude"].into_iter());
        let mut s = Schedule::default();
        s.due_slow(needs, S(0));
        let refused = Some(Failed { retry_in: S(300), offline: true });
        s.answered(needs, &Readings { crypto_failed: refused, ..Default::default() }, S(1));
        s.woke(S(100));
        assert!(!s.due_slow(needs, S(107)).any());
        let due = s.due_slow(needs, S(108));
        assert!(due.crypto && due.quota[0] && !due.rate, "{due:?}");
        s.woke(S(5000));
        assert!(!s.due_slow(needs, S(5000)).any());
        assert_eq!(s.due_slow(needs, S(5008)), needs);
    }

    #[test]
    fn opening_and_closing_a_popup_does_not_ask_the_public_feeds_again() {
        let bar = Needs::from_widgets(["crypto", "currency", "ping"].into_iter());
        let open = bar.with_system_load();
        let mut s = Schedule::default();
        assert!(s.due_slow(bar, S(1)).crypto);
        for i in 0..6 {
            let (old, new) = if i % 2 == 0 { (bar, open) } else { (open, bar) };
            s.gained(old, new);
            let due = s.due_slow(new, S(2 + i));
            assert!(!due.crypto && !due.rate, "toggle {i}: {due:?}");
        }
        // The popup's own counters are still read at once, and so is a widget just added.
        s.gained(bar, open);
        assert!(s.due_fast(open, S(20)).detail);
        let more = Needs::from_widgets(["crypto", "currency", "ping", "quota_claude"].into_iter());
        s.gained(bar, more);
        let due = s.due_slow(more, S(21));
        assert!(due.quota[0] && !due.crypto);
    }

    #[test]
    fn merge_keeps_other_fields_and_last_good_rate() {
        let mut r = Readings { cpu: Some(1.0), rate: Some(("USD".into(), 41.0, "UAH".into())), ..Default::default() };
        r.merge(
            Needs { rate: true, gpu: true, ..Default::default() },
            &Readings { gpu: Some(3.0), ..Default::default() },
        );
        assert_eq!((r.cpu, r.gpu, r.rate.is_some()), (Some(1.0), Some(3.0), true));
    }

    #[test]
    fn formatting() {
        assert_eq!(format_throughput(12.0), "12 B/s");
        assert_eq!(format_throughput(2048.0), "2.0 KiB/s");
        assert_eq!(format_throughput(3.0 * 1024.0 * 1024.0), "3.0 MiB/s");
        let r = Readings { ping_ms: Some(400), ..Default::default() };
        assert_eq!(gauges("ping", &r, "ms")[0], Gauge { label: "ms", fraction: Some(1.0), text: "400 ms".into() });
        assert_eq!(gauges("cpu", &r, "ms")[0].text, "—");
        assert_eq!(gauges("hardware", &r, "ms").len(), 2);
    }

    #[test]
    fn styles_change_the_width() {
        for id in ["cpu", "ram", "gpu", "network", "ping"] {
            assert!(["ring", "percent", "bars"].iter().all(|v| width(id, v).is_some()));
        }
        assert_ne!(width("quota_claude", "ring"), width("quota_claude", "chip"));
        assert_eq!(width("clock", "digital"), None);
    }

    #[test]
    fn hands() {
        assert_eq!(clock_hands("14:30"), Some((75.0, 180.0)));
        assert_eq!(clock_hands(""), None);
    }

    #[test]
    fn password_is_unbiased_and_complete() {
        let bytes: Vec<u8> = (0..=255).collect();
        let p = password(&bytes, 16).unwrap();
        assert_eq!(p.len(), 16);
        assert_eq!(password(&[255; 8], 4), None);
    }

    #[test]
    fn gpu_takes_the_busiest_engine() {
        let s = [("pid_1_luid_a_eng_0", 30.0), ("pid_2_luid_a_eng_0", 20.0), ("pid_1_luid_a_eng_1", 40.0)];
        assert_eq!(gpu_load(s.into_iter()), 50.0);
    }

    #[test]
    fn ticker_and_date_read_like_the_old_bar() {
        assert_eq!(crypto_price(1575.2, "USD"), "$1,575");
        assert_eq!(crypto_price(1_234_567.0, "CHF"), "1,234,567 CHF");
        assert_eq!(crypto_price(2.4, "EUR"), "€2.40");
        assert_eq!(date_label(12, 26, 6, false), "Sat, Dec 26");
        assert_eq!(date_label(12, 26, 6, true), "сб, 26 груд.");
    }
}
