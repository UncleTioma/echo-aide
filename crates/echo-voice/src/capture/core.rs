//! Platform-free capture state machine: places device packets on a shared timeline, mixes
//! endpoints, synthesises silence, reopens lost devices. Time is QPC in 100 ns ticks.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::level::LevelMeter;
use crate::resample::float_to_pcm_into;

/// 30 ms at 16 kHz.
pub const CHUNK: usize = 480;
/// 100 ns ticks per 16 kHz sample.
pub const TICKS_PER_SAMPLE: u64 = 625;
pub const TICKS_PER_MS: u64 = 10_000;

/// Packets of 16 kHz mono f32 as produced by an endpoint.
#[derive(Debug, Clone, PartialEq)]
pub struct Packet {
    /// Capture time of the first sample; `None` when the device flagged its timestamp as bad.
    pub qpc: Option<u64>,
    pub samples: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointError {
    pub message: String,
    /// AUDCLNT_E_DEVICE_INVALIDATED and friends.
    pub invalidated: bool,
}

pub trait Endpoint {
    fn id(&self) -> String;
    fn name(&self) -> String;
    /// Appends everything the device has buffered.
    fn drain(&mut self, out: &mut Vec<Packet>) -> Result<(), EndpointError>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum CaptureEvent {
    /// 30 ms of 16 kHz mono (`CHUNK` samples). `start` is the sample index on the shared
    /// timeline (multiple of `CHUNK`); it jumps only after a fast-forward over a long pause.
    Chunk {
        start: u64,
        pcm: Vec<i16>,
    },
    Opened {
        name: String,
    },
    /// Opening failed; retried in the background. Emitted when the message changes.
    Failed(String),
    /// An open device was lost; silence is synthesised until it returns.
    Disconnected(String),
    Reconnected,
}

#[derive(Debug, Clone)]
pub struct CoreOptions {
    /// How long a chunk may wait for late packets before silence is synthesised for it.
    pub allowance: u64,
    /// No data for this long on an open device means it is dead (microphone only).
    pub stall: Option<u64>,
    pub retry_delay: u64,
    pub reopen_delay: u64,
    /// Smaller gaps between packet timestamp and queue end are ignored (jitter).
    pub gap_tolerance: u64,
    /// A device running this far ahead of the timeline gets its head trimmed.
    pub drift_tolerance: u64,
    /// Longest silence synthesised in one go; longer jumps (sleep/resume) fast-forward.
    pub max_gap: u64,
}

impl CoreOptions {
    pub fn microphone() -> Self {
        Self { stall: Some(1_000 * TICKS_PER_MS), ..Self::loopback() }
    }

    pub fn loopback() -> Self {
        Self {
            allowance: 100 * TICKS_PER_MS,
            stall: None,
            retry_delay: 500 * TICKS_PER_MS,
            reopen_delay: 300 * TICKS_PER_MS,
            gap_tolerance: 320,
            drift_tolerance: 4_000,
            max_gap: 16_000 * 30,
        }
    }
}

/// Next open attempt time (port of the Go `endpointRetry`).
#[derive(Debug, Default, Clone, Copy)]
pub struct EndpointRetry {
    next: u64,
}

impl EndpointRetry {
    pub fn due(&self, now: u64) -> bool {
        now >= self.next
    }

    pub fn schedule(&mut self, now: u64, delay: u64) {
        self.next = now.saturating_add(delay);
    }

    pub fn next(&self) -> u64 {
        self.next
    }
}

/// Same set of endpoints, ignoring order (a new HFP headset endpoint counts as a change).
pub fn device_sets_equal(a: &[String], b: &[String]) -> bool {
    use std::collections::BTreeSet;
    a.iter().collect::<BTreeSet<_>>() == b.iter().collect::<BTreeSet<_>>()
}

/// State shared with the UI thread.
#[derive(Debug, Default)]
pub struct SharedState {
    pub level: LevelMeter,
    pub name: Mutex<String>,
    pub error: Mutex<Option<String>>,
    /// Samples (16 kHz) released so far.
    pub emitted: AtomicU64,
    /// Samples of pure synthesised silence (no device data at all).
    pub synthesized: AtomicU64,
    pub reconnects: AtomicU64,
}

impl SharedState {
    pub fn error(&self) -> Option<String> {
        self.error.lock().map(|e| e.clone()).unwrap_or(None)
    }

    pub fn name(&self) -> String {
        self.name.lock().map(|n| n.clone()).unwrap_or_default()
    }

    pub fn synthesized_ms(&self) -> u64 {
        self.synthesized.load(Ordering::Relaxed) / 16
    }
}

struct Slot<E> {
    ep: E,
    queue: VecDeque<f32>,
}

pub struct CaptureCore<E> {
    opts: CoreOptions,
    origin: u64,
    slots: Vec<Slot<E>>,
    emitted: u64,
    retry: EndpointRetry,
    /// `None` until the first step after an open: opening itself may take over a second.
    last_data: Option<u64>,
    /// Whether the open endpoints delivered anything yet (a cold device gets a longer grace).
    delivered: bool,
    disconnected: bool,
    last_error: Option<String>,
    shared: Arc<SharedState>,
    scratch: Vec<Packet>,
    mix: Vec<f32>,
    pcm: Vec<i16>,
}

impl<E: Endpoint> CaptureCore<E> {
    /// `origin` is the QPC time of sample 0; share it between sources that must stay in sync.
    pub fn new(origin: u64, opts: CoreOptions, shared: Arc<SharedState>) -> Self {
        Self {
            opts,
            origin,
            slots: Vec::new(),
            emitted: 0,
            retry: EndpointRetry::default(),
            last_data: None,
            delivered: false,
            disconnected: false,
            last_error: None,
            shared,
            scratch: Vec::new(),
            mix: Vec::with_capacity(CHUNK),
            pcm: Vec::with_capacity(CHUNK),
        }
    }

    pub fn shared(&self) -> &Arc<SharedState> {
        &self.shared
    }

    pub fn emitted_samples(&self) -> u64 {
        self.emitted
    }

    pub fn is_open(&self) -> bool {
        !self.slots.is_empty()
    }

    pub fn endpoints(&self) -> impl Iterator<Item = &E> {
        self.slots.iter().map(|s| &s.ep)
    }

    pub fn endpoint_ids(&self) -> Vec<String> {
        self.slots.iter().map(|s| s.ep.id()).collect()
    }

    /// Drops the open endpoints and opens again on the next step (device set changed).
    pub fn reopen_now(&mut self, now: u64) {
        self.slots.clear();
        self.retry.schedule(now, 0);
    }

    /// Earliest time `step` has something to do without new device data (for the wait timeout).
    pub fn next_deadline(&self) -> u64 {
        let chunk_due = self.origin + (self.emitted + CHUNK as u64) * TICKS_PER_SAMPLE + self.opts.allowance;
        if self.slots.is_empty() {
            chunk_due.min(self.retry.next())
        } else {
            chunk_due
        }
    }

    fn set_error(&self, e: Option<String>) {
        if let Ok(mut g) = self.shared.error.lock() {
            *g = e;
        }
    }

    pub fn step<O, S>(&mut self, now: u64, open: &mut O, sink: &mut S)
    where
        O: FnMut() -> Result<Vec<E>, String>,
        S: FnMut(CaptureEvent),
    {
        let mut just_opened = false;
        if self.slots.is_empty() && self.retry.due(now) {
            match open() {
                Ok(eps) if !eps.is_empty() => {
                    let name = eps.iter().map(Endpoint::name).collect::<Vec<_>>().join(" + ");
                    self.slots = eps.into_iter().map(|ep| Slot { ep, queue: VecDeque::new() }).collect();
                    self.last_data = None;
                    self.delivered = false;
                    just_opened = true;
                    self.last_error = None;
                    self.set_error(None);
                    if let Ok(mut n) = self.shared.name.lock() {
                        n.clone_from(&name);
                    }
                    sink(CaptureEvent::Opened { name });
                    if self.disconnected {
                        self.disconnected = false;
                        self.shared.reconnects.fetch_add(1, Ordering::Relaxed);
                        sink(CaptureEvent::Reconnected);
                    }
                }
                other => {
                    let msg = match other {
                        Err(e) => e,
                        _ => "no endpoint".to_string(),
                    };
                    self.retry.schedule(now, self.opts.retry_delay);
                    self.set_error(Some(msg.clone()));
                    if self.last_error.as_deref() != Some(msg.as_str()) {
                        self.last_error = Some(msg.clone());
                        sink(CaptureEvent::Failed(msg));
                    }
                }
            }
        }

        self.pump(now, just_opened, sink);
        self.release(now, self.opts.allowance, sink);
    }

    /// Final drain before the source stops: releases every whole chunk up to `now` without
    /// waiting for late packets, so the tail of a recording is not cut off.
    pub fn flush<S: FnMut(CaptureEvent)>(&mut self, now: u64, sink: &mut S) {
        self.pump(now, true, sink);
        self.release(now, 0, sink);
    }

    fn pump<S: FnMut(CaptureEvent)>(&mut self, now: u64, just_opened: bool, sink: &mut S) {
        let mut lost: Option<String> = None;
        let mut got_data = false;
        let emitted = self.emitted;
        let (origin, opts) = (self.origin, self.opts.clone());
        for slot in &mut self.slots {
            self.scratch.clear();
            let res = slot.ep.drain(&mut self.scratch);
            for pkt in self.scratch.drain(..) {
                if pkt.samples.is_empty() {
                    continue;
                }
                got_data = true;
                Self::place(slot, pkt, emitted, origin, &opts);
            }
            if let Err(e) = res {
                lost = Some(e.message);
                break;
            }
        }
        if got_data {
            self.last_data = Some(now);
            self.delivered = true;
        } else if self.last_data.is_none() && !just_opened {
            self.last_data = Some(now);
        }
        if lost.is_none() && !self.slots.is_empty() {
            if let Some(stall) = self.opts.stall {
                let limit = if self.delivered { stall } else { stall * 3 };
                if self.last_data.is_some_and(|t| now.saturating_sub(t) > limit) {
                    lost = Some("no data from the device".to_string());
                }
            }
        }
        if let Some(msg) = lost {
            // Drop everything: a half-open set would mix a dead endpoint's silence forever.
            self.slots.clear();
            self.disconnected = true;
            self.retry.schedule(now, self.opts.reopen_delay);
            self.set_error(Some(msg.clone()));
            sink(CaptureEvent::Disconnected(msg));
        }
    }

    /// Puts a packet at its place on the timeline: silence for a gap, trimmed head for drift.
    fn place(slot: &mut Slot<E>, pkt: Packet, emitted: u64, origin: u64, opts: &CoreOptions) {
        let end = emitted + slot.queue.len() as u64;
        let mut skip = 0usize;
        if let Some(q) = pkt.qpc {
            let expected = q.saturating_sub(origin) / TICKS_PER_SAMPLE;
            if expected > end + opts.gap_tolerance {
                let gap = (expected - end).min(opts.max_gap) as usize;
                slot.queue.extend(std::iter::repeat_n(0.0, gap));
            } else if end > expected + opts.drift_tolerance {
                skip = ((end - expected) as usize).min(pkt.samples.len());
            }
        }
        slot.queue.extend(pkt.samples[skip..].iter().copied());
    }

    fn release<S: FnMut(CaptureEvent)>(&mut self, now: u64, allowance_ticks: u64, sink: &mut S) {
        // Fast-forward after a very long pause (sleep): do not flood the consumer.
        let elapsed = now.saturating_sub(self.origin) / TICKS_PER_SAMPLE;
        let allowance = allowance_ticks / TICKS_PER_SAMPLE;
        if elapsed > self.emitted + allowance + self.opts.max_gap {
            let target = (elapsed - allowance - self.opts.max_gap / 2) / CHUNK as u64 * CHUNK as u64;
            for slot in &mut self.slots {
                let drop = (target - self.emitted).min(slot.queue.len() as u64) as usize;
                slot.queue.drain(..drop);
            }
            self.emitted = target;
        }
        loop {
            let end = self.emitted + CHUNK as u64;
            let due = self.origin + end * TICKS_PER_SAMPLE + allowance_ticks;
            let data_ready = !self.slots.is_empty() && self.slots.iter().all(|s| s.queue.len() >= CHUNK);
            if !data_ready && now < due {
                break;
            }
            self.mix.clear();
            self.mix.resize(CHUNK, 0.0);
            let mut any_data = false;
            for slot in &mut self.slots {
                let n = slot.queue.len().min(CHUNK);
                any_data |= n > 0;
                for (m, v) in self.mix.iter_mut().zip(slot.queue.drain(..n)) {
                    *m += v;
                }
            }
            if !any_data {
                self.shared.synthesized.fetch_add(CHUNK as u64, Ordering::Relaxed);
            }
            float_to_pcm_into(&self.mix, &mut self.pcm);
            self.emitted = end;
            self.shared.emitted.store(end, Ordering::Relaxed);
            self.shared.level.record(&self.pcm);
            sink(CaptureEvent::Chunk { start: self.emitted - CHUNK as u64, pcm: self.pcm.clone() });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    const MS: u64 = TICKS_PER_MS;

    #[derive(Default)]
    struct Script {
        packets: VecDeque<Packet>,
        fail: Option<EndpointError>,
        closed: bool,
    }

    struct Fake {
        id: String,
        script: Rc<RefCell<Script>>,
    }

    impl Endpoint for Fake {
        fn id(&self) -> String {
            self.id.clone()
        }
        fn name(&self) -> String {
            format!("Fake {}", self.id)
        }
        fn drain(&mut self, out: &mut Vec<Packet>) -> Result<(), EndpointError> {
            let mut s = self.script.borrow_mut();
            out.extend(s.packets.drain(..));
            match s.fail.take() {
                Some(e) => Err(e),
                None => Ok(()),
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.script.borrow_mut().closed = true;
        }
    }

    fn script() -> Rc<RefCell<Script>> {
        Rc::new(RefCell::new(Script::default()))
    }

    fn pkt(qpc: Option<u64>, n: usize, v: f32) -> Packet {
        Packet { qpc, samples: vec![v; n] }
    }

    struct Rig {
        core: CaptureCore<Fake>,
        events: Vec<CaptureEvent>,
        open_calls: usize,
    }

    impl Rig {
        fn new(opts: CoreOptions) -> Self {
            Self {
                core: CaptureCore::new(0, opts, Arc::new(SharedState::default())),
                events: Vec::new(),
                open_calls: 0,
            }
        }

        /// `plan` returns the endpoints for each open call, or an error.
        fn step(&mut self, now: u64, plan: &mut dyn FnMut(usize) -> Result<Vec<Fake>, String>) {
            let calls = &mut self.open_calls;
            let events = &mut self.events;
            self.core.step(
                now,
                &mut || {
                    *calls += 1;
                    plan(*calls)
                },
                &mut |e| events.push(e),
            );
        }

        fn chunks(&self) -> Vec<&Vec<i16>> {
            self.events
                .iter()
                .filter_map(|e| if let CaptureEvent::Chunk { pcm, .. } = e { Some(pcm) } else { None })
                .collect()
        }

        fn samples(&self) -> usize {
            self.chunks().iter().map(|c| c.len()).sum()
        }
    }

    #[test]
    fn data_is_chunked_in_30ms_without_extra_latency() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::microphone());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "mic".into(), script: sc.clone() }]);
        // 10 ms packets: the third one completes a chunk, released at once.
        for i in 0..3u64 {
            s.borrow_mut().packets.push_back(pkt(Some(i * 10 * MS), 160, 0.5));
            rig.step(i * 10 * MS + MS, &mut plan);
            assert_eq!(rig.chunks().len(), usize::from(i == 2), "step {i}");
        }
        let chunk = rig.chunks()[0].clone();
        assert_eq!(chunk.len(), CHUNK);
        assert!(chunk.iter().all(|&v| v == 16383));
        assert!(rig.events.iter().any(|e| matches!(e, CaptureEvent::Opened { .. })));
    }

    #[test]
    fn odd_packet_sizes_keep_chunk_boundaries() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::microphone());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "m".into(), script: sc.clone() }]);
        let mut t = 0u64;
        let mut sent = 0usize;
        for n in [1usize, 479, 481, 7, 1000, 33, 1] {
            // timestamps consistent with the sample counts: no gaps, no drift
            s.borrow_mut().packets.push_back(pkt(Some(sent as u64 * TICKS_PER_SAMPLE), n, 0.1));
            sent += n;
            t += n as u64 * TICKS_PER_SAMPLE;
            rig.step(t, &mut plan);
        }
        assert_eq!(rig.samples(), sent / CHUNK * CHUNK);
        assert!(rig.chunks().iter().all(|c| c.len() == CHUNK));
    }

    #[test]
    fn silence_is_synthesised_on_the_wall_clock_with_allowance() {
        let mut rig = Rig::new(CoreOptions::loopback());
        let mut plan = |_| Err::<Vec<Fake>, _>("no device".to_string());
        // Every 10 ms for 2 s.
        for i in 1..=200u64 {
            rig.step(i * 10 * MS, &mut plan);
        }
        // 2000 ms - 100 ms allowance = 1900 ms -> 63 whole chunks (1890 ms).
        assert_eq!(rig.chunks().len(), 63);
        assert!(rig.chunks().iter().all(|c| c.iter().all(|&v| v == 0)));
        assert_eq!(rig.core.shared().synthesized_ms(), 63 * 30);
        // Failure reported once, retried twice a second.
        let failed = rig.events.iter().filter(|e| matches!(e, CaptureEvent::Failed(_))).count();
        assert_eq!(failed, 1);
        assert!((3..=5).contains(&rig.open_calls), "open calls {}", rig.open_calls);
    }

    #[test]
    fn real_data_after_silence_lands_at_its_timestamp() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::loopback());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "out".into(), script: sc.clone() }]);
        // 1 s of nothing, ticked every 10 ms.
        for i in 1..=100u64 {
            rig.step(i * 10 * MS, &mut plan);
        }
        let silent_chunks = rig.chunks().len();
        assert_eq!(silent_chunks, 30, "1000-100 ms = 900 ms of silence released");
        // Sound begins at t = 1 s: one packet of 30 ms, stamped 1000 ms.
        s.borrow_mut().packets.push_back(pkt(Some(1000 * MS), CHUNK, 0.5));
        rig.step(1010 * MS, &mut plan);
        let all: Vec<i16> = rig.chunks().iter().flat_map(|c| c.iter().copied()).collect();
        let first_loud = all.iter().position(|&v| v != 0).expect("sound present");
        assert_eq!(first_loud, 16_000, "sound must start at exactly 1.000 s");
    }

    #[test]
    fn two_sources_stay_in_sync() {
        // Mic delivers steadily; loopback only has a burst later. Both from the same origin.
        let (ms, ls) = (script(), script());
        let mut mic = Rig::new(CoreOptions::microphone());
        let mut lb = Rig::new(CoreOptions::loopback());
        let (m2, l2) = (ms.clone(), ls.clone());
        let mut mplan = move |_| Ok(vec![Fake { id: "mic".into(), script: m2.clone() }]);
        let mut lplan = move |_| Ok(vec![Fake { id: "out".into(), script: l2.clone() }]);
        let mut t = 0;
        for i in 0..300u64 {
            t = (i + 1) * 10 * MS;
            ms.borrow_mut().packets.push_back(pkt(Some(i * 10 * MS), 160, 0.2));
            if i == 150 {
                ls.borrow_mut().packets.push_back(pkt(Some(i * 10 * MS), 160, 0.4));
            }
            mic.step(t, &mut mplan);
            lb.step(t, &mut lplan);
        }
        let (a, b) = (mic.samples() as i64, lb.samples() as i64);
        // Mic is data-driven (no allowance), loopback waits 100 ms: at most 4 chunks apart.
        assert!((a - b).abs() <= 4 * CHUNK as i64, "mic {a} loopback {b} at t={t}");
        // Loopback burst sits at 1.5 s on its channel.
        let all: Vec<i16> = lb.chunks().iter().flat_map(|c| c.iter().copied()).collect();
        assert_eq!(all.iter().position(|&v| v != 0), Some(24_000));
    }

    #[test]
    fn device_loss_synthesises_silence_and_reconnects() {
        let first = script();
        let second = script();
        let mut rig = Rig::new(CoreOptions::microphone());
        let (f, sc) = (first.clone(), second.clone());
        let mut plan = move |call: usize| match call {
            1 => Ok(vec![Fake { id: "a".into(), script: f.clone() }]),
            2 | 3 => Err("gone".to_string()),
            _ => Ok(vec![Fake { id: "b".into(), script: sc.clone() }]),
        };
        let mut t = 0u64;
        for i in 0..400u64 {
            t = (i + 1) * 10 * MS;
            // First device works for 1 s, then reports invalidation.
            if i < 100 {
                first.borrow_mut().packets.push_back(pkt(Some(i * 10 * MS), 160, 0.3));
                if i == 99 {
                    first.borrow_mut().fail =
                        Some(EndpointError { message: "AUDCLNT_E_DEVICE_INVALIDATED".into(), invalidated: true });
                }
            } else if i >= 250 {
                second.borrow_mut().packets.push_back(pkt(Some(i * 10 * MS), 160, 0.3));
            }
            rig.step(t, &mut plan);
        }
        assert!(first.borrow().closed, "old endpoint must be released");
        assert!(rig.events.iter().any(|e| matches!(e, CaptureEvent::Disconnected(m) if m.contains("INVALIDATED"))));
        assert!(rig.events.iter().any(|e| matches!(e, CaptureEvent::Reconnected)));
        assert_eq!(rig.core.shared().reconnects.load(Ordering::Relaxed), 1);
        assert_eq!(rig.core.shared().error(), None);
        // Recording is continuous: total length follows the wall clock (4 s) within chunk + stall slack.
        let want = 64_000i64;
        let got = rig.samples() as i64;
        assert!((want - got).abs() <= 2 * CHUNK as i64 + 1600, "length {got} vs {want} at t={t}");
        // The hole is silent, and the data after the reconnect is at its place (2.5 s).
        let all: Vec<i16> = rig.chunks().iter().flat_map(|c| c.iter().copied()).collect();
        let hole = &all[17_000..39_000];
        assert!(hole.iter().all(|&v| v == 0));
        assert_eq!(all.iter().skip(39_000).position(|&v| v != 0).map(|p| p + 39_000), Some(40_000));
        assert_eq!(rig.open_calls, 4, "two refusals, then success");
    }

    #[test]
    fn stalled_microphone_is_reopened_but_loopback_is_not() {
        for (opts, expect_reopen) in [(CoreOptions::microphone(), true), (CoreOptions::loopback(), false)] {
            let s = script();
            let mut rig = Rig::new(opts);
            let sc = s.clone();
            let mut plan = move |_| Ok(vec![Fake { id: "x".into(), script: sc.clone() }]);
            s.borrow_mut().packets.push_back(pkt(Some(0), 160, 0.1));
            for i in 1..=150u64 {
                rig.step(i * 10 * MS, &mut plan);
            }
            assert_eq!(rig.open_calls > 1, expect_reopen, "open calls {}", rig.open_calls);
            assert_eq!(rig.events.iter().any(|e| matches!(e, CaptureEvent::Disconnected(_))), expect_reopen);
        }
    }

    #[test]
    fn reopen_now_switches_to_the_new_default() {
        let (a, b) = (script(), script());
        let mut rig = Rig::new(CoreOptions::loopback());
        let (a2, b2) = (a.clone(), b.clone());
        let mut plan = move |call: usize| {
            let s = if call == 1 { a2.clone() } else { b2.clone() };
            Ok(vec![Fake { id: format!("dev{call}"), script: s }])
        };
        rig.step(10 * MS, &mut plan);
        assert_eq!(rig.core.endpoint_ids(), vec!["dev1".to_string()]);
        rig.core.reopen_now(20 * MS);
        assert!(a.borrow().closed);
        rig.step(30 * MS, &mut plan);
        assert_eq!(rig.core.endpoint_ids(), vec!["dev2".to_string()]);
        assert!(!rig.events.iter().any(|e| matches!(e, CaptureEvent::Reconnected | CaptureEvent::Disconnected(_))));
    }

    #[test]
    fn two_endpoints_are_mixed_and_one_missing_does_not_block() {
        let (a, b) = (script(), script());
        let mut rig = Rig::new(CoreOptions::loopback());
        let (a2, b2) = (a.clone(), b.clone());
        let mut plan = move |_| {
            Ok(vec![Fake { id: "console".into(), script: a2.clone() }, Fake { id: "comm".into(), script: b2.clone() }])
        };
        a.borrow_mut().packets.push_back(pkt(Some(0), CHUNK, 0.25));
        b.borrow_mut().packets.push_back(pkt(Some(0), CHUNK, 0.25));
        rig.step(10 * MS, &mut plan);
        assert_eq!(rig.chunks().len(), 1);
        assert!(rig.chunks()[0].iter().all(|&v| v == 16383), "0.25 + 0.25 = 0.5");
        // Only one device plays: the chunk waits for the allowance, then is released.
        a.borrow_mut().packets.push_back(pkt(Some(30 * MS), CHUNK, 0.25));
        rig.step(40 * MS, &mut plan);
        assert_eq!(rig.chunks().len(), 1, "waiting for the second endpoint");
        rig.step(165 * MS, &mut plan);
        assert_eq!(rig.chunks().len(), 2);
        assert!(rig.chunks()[1].iter().all(|&v| v == 8191));
    }

    #[test]
    fn device_running_ahead_gets_trimmed() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::microphone());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "x".into(), script: sc.clone() }]);
        // Two seconds of audio stamped as if they were captured within one second.
        s.borrow_mut().packets.push_back(pkt(Some(0), 16_000, 0.1));
        s.borrow_mut().packets.push_back(pkt(Some(0), 16_000, 0.1));
        rig.step(MS, &mut plan);
        assert!(rig.samples() < 16_000 + 4_000 + CHUNK, "got {}", rig.samples());
    }

    #[test]
    fn missing_timestamps_just_append() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::microphone());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "x".into(), script: sc.clone() }]);
        s.borrow_mut().packets.push_back(pkt(None, CHUNK * 3, 0.1));
        rig.step(MS, &mut plan);
        assert_eq!(rig.chunks().len(), 3);
    }

    #[test]
    fn long_pause_fast_forwards_instead_of_flooding() {
        let mut rig = Rig::new(CoreOptions::loopback());
        let mut plan = |_| Err::<Vec<Fake>, _>("none".to_string());
        rig.step(10 * MS, &mut plan);
        // The machine "sleeps" for an hour.
        rig.step(3_600_000 * MS, &mut plan);
        assert!(rig.chunks().len() < 1300, "released {} chunks", rig.chunks().len());
        assert!(rig.core.emitted_samples() as i64 > 3_599 * 16_000 - 16_000 * 40);
    }

    #[test]
    fn slow_open_and_cold_start_do_not_count_as_a_stall() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::microphone());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "x".into(), script: sc.clone() }]);
        // Opened at t = 10 ms, but the call took 2 s; the first data arrives 1.5 s after that.
        rig.step(10 * MS, &mut plan);
        for i in 0..150u64 {
            rig.step(2_000 * MS + i * 10 * MS, &mut plan);
        }
        s.borrow_mut().packets.push_back(pkt(None, 160, 0.1));
        rig.step(3_510 * MS, &mut plan);
        assert_eq!(rig.open_calls, 1);
        assert!(!rig.events.iter().any(|e| matches!(e, CaptureEvent::Disconnected(_))));
    }

    #[test]
    fn flush_releases_the_tail_without_waiting() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::loopback());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "x".into(), script: sc.clone() }]);
        rig.step(100 * MS, &mut plan);
        let before = rig.samples();
        let mut tail = Vec::new();
        s.borrow_mut().packets.push_back(pkt(Some(100 * MS), 160, 0.5));
        rig.core.flush(1_000 * MS, &mut |e| tail.push(e));
        let got: usize = tail.iter().map(|e| if let CaptureEvent::Chunk { pcm, .. } = e { pcm.len() } else { 0 }).sum();
        assert_eq!(before + got, 16_000 / CHUNK * CHUNK, "everything up to 1 s is released");
    }

    #[test]
    fn retry_and_device_sets() {
        let mut r = EndpointRetry::default();
        assert!(r.due(0));
        r.schedule(10, 5);
        assert!(!r.due(14));
        assert!(r.due(15));
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(!device_sets_equal(&v(&["Headphones"]), &v(&["Headphones", "Headset"])));
        assert!(device_sets_equal(&v(&["Headphones", "Headset"]), &v(&["Headset", "Headphones"])));
    }

    #[test]
    fn level_follows_chunks() {
        let s = script();
        let mut rig = Rig::new(CoreOptions::microphone());
        let sc = s.clone();
        let mut plan = move |_| Ok(vec![Fake { id: "x".into(), script: sc.clone() }]);
        s.borrow_mut().packets.push_back(pkt(Some(0), CHUNK, 0.5));
        rig.step(MS, &mut plan);
        let l = rig.core.shared().level.get();
        assert!((l.rms - 0.5).abs() < 0.01 && (l.peak - 0.5).abs() < 0.01);
    }
}
