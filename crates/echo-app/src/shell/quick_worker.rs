//! Runs quick panel commands off the UI thread and answers with a fresh state.
use echo_core::quick::{coalesce, Command, QuickState};
use echo_platform::quick::{Failure, QuickBackend};
use std::cell::Cell;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

pub(crate) const DEVICE_CAME_BACK: Failure = "Connected again by itself. Switch off or put it in its case";

pub struct Update {
    pub state: QuickState,
    pub error: Option<Failure>,
    /// How many commands this answer covers.
    pub seq: u64,
    /// Radios to bring back after airplane mode.
    pub airplane_prior: Option<(bool, bool)>,
}

/// Pauses of the watched Wi-Fi list: a first look when the scan is done, then new scans.
#[derive(Clone, Copy)]
pub struct Watch {
    pub settle: Duration,
    pub every: Duration,
}

const WATCH: Watch = Watch { settle: Duration::from_secs(3), every: Duration::from_secs(10) };

#[derive(Clone, Copy)]
pub struct Follow {
    pub every: Duration,
    pub during: Duration,
}

const FOLLOW: Follow = Follow { every: Duration::from_secs(2), during: Duration::from_secs(24) };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FollowOutcome {
    Keep,
    Quiet,
    CameBack,
}

struct LetGo {
    id: String,
    until: Instant,
    gone: bool,
}

impl LetGo {
    fn look(&mut self, state: &QuickState, now: Instant) -> FollowOutcome {
        let Some(device) = state.devices.iter().find(|d| d.id == self.id) else {
            return FollowOutcome::Quiet;
        };
        if !device.connected {
            self.gone = true;
            return if now >= self.until { FollowOutcome::Quiet } else { FollowOutcome::Keep };
        }
        if self.gone || now >= self.until {
            FollowOutcome::CameBack
        } else {
            FollowOutcome::Keep
        }
    }
}

struct WifiWatch {
    at: Instant,
    scan: bool,
}

struct BtFollow {
    let_go: LetGo,
    at: Instant,
}

pub struct QuickWorker {
    tx: mpsc::Sender<Command>,
    pub rx: mpsc::Receiver<Update>,
    sent: Cell<u64>,
}

impl QuickWorker {
    /// `backend` is built on the worker thread; `notify` wakes the UI after each reply.
    /// The thread sleeps until a command arrives (or the next look while watching) and ends
    /// when the worker is dropped.
    pub fn start(
        backend: impl FnOnce() -> Box<dyn QuickBackend> + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::start_with(WATCH, FOLLOW, backend, notify)
    }

    fn start_with(
        pace: Watch,
        follow_pace: Follow,
        backend: impl FnOnce() -> Box<dyn QuickBackend> + Send + 'static,
        notify: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, commands) = mpsc::channel::<Command>();
        let (replies, rx) = mpsc::channel();
        std::thread::Builder::new().name("echo-quick".into()).spawn(move || {
            let mut backend = backend();
            let mut seq = 0u64;
            let mut watch: Option<WifiWatch> = None;
            let mut follow: Option<BtFollow> = None;
            loop {
                let nearest = match (watch.as_ref().map(|w| w.at), follow.as_ref().map(|f| f.at)) {
                    (None, None) => None,
                    (Some(a), None) | (None, Some(a)) => Some(a),
                    (Some(a), Some(b)) => Some(a.min(b)),
                };
                let first = match nearest {
                    None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
                    Some(deadline) => commands.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                };
                let mut error = None;
                let mut check_follow = false;
                match first {
                    Ok(first) => {
                        let batch: Vec<Command> = std::iter::once(first).chain(commands.try_iter()).collect();
                        seq += batch.len() as u64;
                        let mut work = false;
                        for command in coalesce(batch) {
                            match &command {
                                Command::Watch(on) => {
                                    watch = on.then(|| WifiWatch { at: Instant::now() + pace.settle, scan: false });
                                    continue;
                                }
                                Command::Device { id, .. } => {
                                    if follow.as_ref().is_some_and(|f| f.let_go.id == *id) {
                                        follow = None;
                                        check_follow = false;
                                    }
                                }
                                Command::SetRadio(..) | Command::Airplane(..) => {
                                    follow = None;
                                    check_follow = false;
                                }
                                _ => {}
                            }
                            work = true;
                            match backend.apply(&command) {
                                Ok(()) => {
                                    if let Command::Device { id, connect: false } = command {
                                        let now = Instant::now();
                                        let until = now + follow_pace.during;
                                        follow = Some(BtFollow {
                                            let_go: LetGo { id, until, gone: false },
                                            at: (now + follow_pace.every).min(until),
                                        });
                                        check_follow = true;
                                    }
                                }
                                Err(failure) => error = Some(failure),
                            }
                        }
                        if !work {
                            continue;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        let now = Instant::now();
                        let watch_due = watch.as_ref().is_some_and(|w| w.at <= now);
                        let follow_due = follow.as_ref().is_some_and(|f| f.at <= now);
                        if !watch_due && !follow_due {
                            continue;
                        }
                        if watch_due {
                            if watch.as_ref().is_some_and(|w| w.scan) {
                                error = backend.apply(&Command::Refresh).err();
                            }
                            watch = Some(WifiWatch { at: Instant::now() + pace.every, scan: true });
                        }
                        check_follow = follow_due;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                let state = backend.read();
                let now = Instant::now();
                let due_follow = if check_follow || follow.as_ref().is_some_and(|f| f.at <= now) {
                    follow.take()
                } else {
                    None
                };
                if let Some(mut active) = due_follow {
                    match active.let_go.look(&state, now) {
                        FollowOutcome::Keep => {
                            active.at = (now + follow_pace.every).min(active.let_go.until);
                            follow = Some(active);
                        }
                        FollowOutcome::Quiet => {}
                        FollowOutcome::CameBack => {
                            error = error.or(Some(DEVICE_CAME_BACK));
                        }
                    }
                }
                let update = Update { state, error, seq, airplane_prior: backend.airplane_prior() };
                if replies.send(update).is_err() {
                    break;
                }
                notify();
            }
        })?;
        Ok(Self { tx, rx, sent: Cell::new(0) })
    }

    /// Returns the number of this command, to match it with [`Update::seq`].
    pub fn send(&self, command: Command) -> u64 {
        let _ = self.tx.send(command);
        self.sent.set(self.sent.get() + 1);
        self.sent.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::quick::Radio;
    use echo_core::quick_net::BtDevice;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[derive(Default)]
    struct Fake {
        state: QuickState,
        scans: u8,
        bt_reads: VecDeque<bool>,
    }
    impl QuickBackend for Fake {
        fn read(&mut self) -> QuickState {
            if let (Some(connected), Some(d)) = (self.bt_reads.pop_front(), self.state.devices.first_mut()) {
                d.connected = connected;
            }
            let mut state = self.state.clone();
            state.wifi.denied = self.scans > 0;
            state
        }
        fn apply(&mut self, command: &Command) -> Result<(), Failure> {
            match command {
                Command::Refresh => self.scans += 1,
                Command::Dark(on) => self.state.dark = Some(*on),
                Command::Connect(_) => return Err("Could not connect to the network"),
                Command::Device { id, connect } => {
                    if let Some(d) = self.state.devices.iter_mut().find(|d| d.id == *id) {
                        d.connected = *connect;
                    }
                }
                _ => {}
            }
            Ok(())
        }
    }

    const WAIT: Duration = Duration::from_secs(5);

    fn with_device(connected: bool, bt_reads: &[bool]) -> Fake {
        Fake {
            state: QuickState {
                devices: vec![BtDevice {
                    id: "hp".into(),
                    name: "Headphones".into(),
                    connected,
                    battery: None,
                    switchable: true,
                }],
                ..Default::default()
            },
            scans: 0,
            bt_reads: bt_reads.iter().copied().collect(),
        }
    }

    #[test]
    fn answers_with_state_and_failure() {
        let worker = QuickWorker::start(|| Box::<Fake>::default(), || {}).unwrap();
        assert_eq!(worker.send(Command::Dark(true)), 1);
        let first = worker.rx.recv_timeout(WAIT).unwrap();
        assert_eq!((first.state.dark, first.error, first.seq), (Some(true), None, 1));
        worker.send(Command::Connect("x".into()));
        let second = worker.rx.recv_timeout(WAIT).unwrap();
        assert_eq!(second.error, Some("Could not connect to the network"));
    }

    #[test]
    fn watching_rescans_until_it_is_switched_off() {
        let pace = Watch { settle: Duration::from_millis(5), every: Duration::from_millis(20) };
        let worker = QuickWorker::start_with(pace, FOLLOW, || Box::<Fake>::default(), || {}).unwrap();
        worker.send(Command::Watch(true));
        // The first look only reads; later ones ask for a scan.
        assert!(!worker.rx.recv_timeout(WAIT).unwrap().state.wifi.denied);
        assert!(worker.rx.recv_timeout(WAIT).unwrap().state.wifi.denied);
        worker.send(Command::Watch(false));
        std::thread::sleep(Duration::from_millis(100));
        while worker.rx.try_recv().is_ok() {}
        assert!(worker.rx.recv_timeout(Duration::from_millis(150)).is_err());
    }

    #[test]
    fn follows_device_until_it_comes_back() {
        let pace = Watch { settle: Duration::from_secs(60), every: Duration::from_secs(60) };
        let follow = Follow { every: Duration::from_millis(10), during: Duration::from_millis(500) };
        let fake = with_device(true, &[false, false, true]);
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_c = Arc::clone(&hits);
        let worker = QuickWorker::start_with(
            pace,
            follow,
            move || Box::new(fake),
            move || {
                hits_c.fetch_add(1, Ordering::SeqCst);
            },
        )
        .unwrap();
        assert_eq!(worker.send(Command::Device { id: "hp".into(), connect: false }), 1);
        let u1 = worker.rx.recv_timeout(WAIT).unwrap();
        assert_eq!((u1.error, u1.seq, u1.state.devices[0].connected, u1.state.wifi.denied), (None, 1, false, false));
        let u2 = worker.rx.recv_timeout(WAIT).unwrap();
        assert_eq!((u2.error, u2.seq, u2.state.devices[0].connected, u2.state.wifi.denied), (None, 1, false, false));
        let u3 = worker.rx.recv_timeout(WAIT).unwrap();
        assert_eq!(
            (u3.error, u3.seq, u3.state.devices[0].connected, u3.state.wifi.denied),
            (Some(DEVICE_CAME_BACK), 1, true, false)
        );
        assert!(worker.rx.recv_timeout(Duration::from_millis(100)).is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn stops_quietly_when_device_stays_disconnected() {
        let pace = Watch { settle: Duration::from_secs(60), every: Duration::from_secs(60) };
        let follow = Follow { every: Duration::from_millis(10), during: Duration::from_millis(45) };
        let fake = with_device(true, &[]);
        let worker = QuickWorker::start_with(pace, follow, move || Box::new(fake), || {}).unwrap();
        assert_eq!(worker.send(Command::Device { id: "hp".into(), connect: false }), 1);
        let mut count = 0;
        while let Ok(u) = worker.rx.recv_timeout(Duration::from_millis(150)) {
            assert_eq!((u.error, u.seq, u.state.devices[0].connected, u.state.wifi.denied), (None, 1, false, false));
            count += 1;
        }
        assert!(count >= 2);
    }

    #[test]
    fn reconnect_by_user_ends_following_without_message() {
        let pace = Watch { settle: Duration::from_secs(60), every: Duration::from_secs(60) };
        let follow = Follow { every: Duration::from_millis(15), during: Duration::from_millis(200) };
        let fake = with_device(true, &[]);
        let worker = QuickWorker::start_with(pace, follow, move || Box::new(fake), || {}).unwrap();
        assert_eq!(worker.send(Command::Device { id: "hp".into(), connect: false }), 1);
        let first = worker.rx.recv_timeout(WAIT).unwrap();
        assert_eq!(first.error, None);
        assert_eq!(worker.send(Command::Device { id: "hp".into(), connect: true }), 2);
        loop {
            let u = worker.rx.recv_timeout(WAIT).unwrap();
            assert_eq!(u.error, None);
            if u.seq == 2 {
                assert!(u.state.devices[0].connected);
                break;
            }
        }
        assert!(worker.rx.recv_timeout(Duration::from_millis(250)).is_err());
    }

    #[test]
    fn radio_change_ends_following_without_message() {
        let pace = Watch { settle: Duration::from_secs(60), every: Duration::from_secs(60) };
        let follow = Follow { every: Duration::from_millis(15), during: Duration::from_millis(200) };
        let fake = with_device(true, &[]);
        let worker = QuickWorker::start_with(pace, follow, move || Box::new(fake), || {}).unwrap();
        assert_eq!(worker.send(Command::Device { id: "hp".into(), connect: false }), 1);
        let first = worker.rx.recv_timeout(WAIT).unwrap();
        assert_eq!(first.error, None);
        assert_eq!(worker.send(Command::SetRadio(Radio::Bluetooth, false)), 2);
        loop {
            let u = worker.rx.recv_timeout(WAIT).unwrap();
            assert_eq!(u.error, None);
            if u.seq == 2 {
                break;
            }
        }
        assert!(worker.rx.recv_timeout(Duration::from_millis(250)).is_err());
    }

    #[test]
    fn let_go_decisions() {
        let state = |connected: Option<bool>| QuickState {
            devices: connected
                .map(|c| BtDevice {
                    id: "hp".into(),
                    name: "Headphones".into(),
                    connected: c,
                    battery: None,
                    switchable: true,
                })
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let t0 = Instant::now();
        let until = t0 + Duration::from_secs(24);

        let mut gone_then_back = LetGo { id: "hp".into(), until, gone: false };
        assert_eq!(gone_then_back.look(&state(Some(false)), t0), FollowOutcome::Keep);
        assert!(gone_then_back.gone);
        assert_eq!(gone_then_back.look(&state(Some(true)), t0 + Duration::from_secs(2)), FollowOutcome::CameBack);

        let mut stays_off = LetGo { id: "hp".into(), until, gone: false };
        assert_eq!(stays_off.look(&state(Some(false)), t0), FollowOutcome::Keep);
        assert_eq!(stays_off.look(&state(Some(false)), until), FollowOutcome::Quiet);

        let mut never_gone = LetGo { id: "hp".into(), until, gone: false };
        assert_eq!(never_gone.look(&state(Some(true)), t0), FollowOutcome::Keep);
        assert!(!never_gone.gone);
        assert_eq!(never_gone.look(&state(Some(true)), t0 + Duration::from_secs(2)), FollowOutcome::Keep);
        assert_eq!(never_gone.look(&state(Some(true)), until), FollowOutcome::CameBack);

        let mut removed = LetGo { id: "hp".into(), until, gone: false };
        assert_eq!(removed.look(&state(None), t0), FollowOutcome::Quiet);
    }
}
