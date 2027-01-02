//! Background worker and secret store for the read-only iCal calendar popup.

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use echo_brain::feeds::ical::{self, Problem};
use echo_brain::http::{CancelToken, HttpClient, HttpConfig};
use echo_core::ics::{
    compose::{target_from_address, ComposeTarget},
    Calendar,
};
use echo_platform::uiloop::{post, Event};
use echo_platform::{credentials, quiet, warn};

const CREDENTIAL_NAME: &str = "calendar_ics";

pub trait CalendarSource: Send + 'static {
    fn fetch(&mut self, address: &str) -> Result<Calendar, Problem>;
}

pub trait AddressStore: Send + 'static {
    fn load(&mut self) -> Result<Option<String>, String>;
    fn save(&mut self, address: &str) -> Result<(), String>;
    fn clear(&mut self) -> Result<(), String>;
}

struct LiveSource {
    client: HttpClient,
}

impl CalendarSource for LiveSource {
    fn fetch(&mut self, address: &str) -> Result<Calendar, Problem> {
        ical::fetch(&self.client, address)
    }
}

struct LiveStore;

impl AddressStore for LiveStore {
    fn load(&mut self) -> Result<Option<String>, String> {
        if quiet::quiet() {
            return Ok(None);
        }
        credentials::read_chunked(CREDENTIAL_NAME)
            .map(|opt| opt.map(credentials::SecretString::into_string).filter(|s| !s.trim().is_empty()))
            .map_err(|e| e.to_string())
    }

    fn save(&mut self, address: &str) -> Result<(), String> {
        if quiet::quiet() {
            return Ok(());
        }
        credentials::write_chunked(CREDENTIAL_NAME, address).map_err(|e| e.to_string())
    }

    fn clear(&mut self) -> Result<(), String> {
        if quiet::quiet() {
            return Ok(());
        }
        credentials::delete_chunked(CREDENTIAL_NAME).map(|_| ()).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CalendarCmd {
    Startup { seq: u64 },
    Refresh { seq: u64 },
    Connect { seq: u64, address: String },
    Disconnect { seq: u64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum CalendarNews {
    SavedAddress { seq: u64, target: ComposeTarget },
    NoSavedAddress { seq: u64 },
    Connected { seq: u64, calendar: Calendar, target: ComposeTarget },
    ConnectFailed { seq: u64, problem: Problem },
    SaveFailed { seq: u64 },
    Refreshed { seq: u64, result: Result<Calendar, Problem> },
}

pub struct CalendarWorker {
    tx: Option<mpsc::Sender<CalendarCmd>>,
    pub rx: mpsc::Receiver<CalendarNews>,
    cancel: CancelToken,
    join: Option<JoinHandle<()>>,
}

impl CalendarWorker {
    pub fn start() -> std::io::Result<Self> {
        let cancel = CancelToken::new();
        let config = HttpConfig {
            connect_timeout: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(10),
            total_timeout: Some(Duration::from_secs(30)),
            https_only: true,
            ..HttpConfig::default()
        };
        let source = LiveSource { client: HttpClient::with_token(&config, cancel.clone()) };
        Self::start_with(cancel, || post(Event::WorkerReady), source, LiveStore)
    }

    pub fn start_with<S: CalendarSource, A: AddressStore>(
        cancel: CancelToken,
        wake: fn(),
        mut source: S,
        mut store: A,
    ) -> std::io::Result<Self> {
        let (tx, requests) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let join = std::thread::Builder::new().name("echo-calendar".into()).spawn(move || {
            let mut saved: Option<String> = None;
            while let Ok(cmd) = requests.recv() {
                match cmd {
                    CalendarCmd::Startup { seq } => match store.load() {
                        Ok(Some(addr)) => {
                            let target = target_from_address(&addr);
                            let _ = results.send(CalendarNews::SavedAddress { seq, target });
                            wake();
                            let result = source.fetch(&addr);
                            if let Err(problem) = &result {
                                log_problem(*problem);
                            }
                            saved = Some(addr);
                            let _ = results.send(CalendarNews::Refreshed { seq, result });
                            wake();
                        }
                        Ok(None) => {
                            let _ = results.send(CalendarNews::NoSavedAddress { seq });
                            wake();
                        }
                        Err(_) => {
                            warn!("calendar: cannot read saved address");
                            let _ = results.send(CalendarNews::NoSavedAddress { seq });
                            wake();
                        }
                    },
                    CalendarCmd::Refresh { seq } => {
                        if saved.is_none() {
                            match store.load() {
                                Ok(Some(addr)) => saved = Some(addr),
                                Ok(None) => {}
                                Err(_) => warn!("calendar: cannot read saved address"),
                            }
                        }
                        let result = match saved.as_deref() {
                            Some(addr) => {
                                let res = source.fetch(addr);
                                if let Err(problem) = &res {
                                    log_problem(*problem);
                                }
                                res
                            }
                            None => Err(Problem::Cancelled),
                        };
                        let _ = results.send(CalendarNews::Refreshed { seq, result });
                        wake();
                    }
                    CalendarCmd::Connect { seq, address } => match source.fetch(&address) {
                        Ok(calendar) => {
                            if store.save(&address).is_err() {
                                warn!("calendar: cannot save address");
                                let _ = results.send(CalendarNews::SaveFailed { seq });
                            } else {
                                let target = target_from_address(&address);
                                saved = Some(address);
                                let _ = results.send(CalendarNews::Connected { seq, calendar, target });
                            }
                            wake();
                        }
                        Err(problem) => {
                            log_problem(problem);
                            let _ = results.send(CalendarNews::ConnectFailed { seq, problem });
                            wake();
                        }
                    },
                    CalendarCmd::Disconnect { seq: _ } => {
                        saved = None;
                        if store.clear().is_err() {
                            warn!("calendar: cannot clear address");
                        }
                    }
                }
            }
        })?;
        Ok(Self { tx: Some(tx), rx, cancel, join: Some(join) })
    }

    pub fn startup(&self) {
        self.send(CalendarCmd::Startup { seq: 0 });
    }

    pub fn refresh(&self, seq: u64) {
        self.send(CalendarCmd::Refresh { seq });
    }

    pub fn send(&self, cmd: CalendarCmd) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(cmd);
        }
    }
}

impl Drop for CalendarWorker {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn log_problem(problem: Problem) {
    match problem {
        Problem::Offline => warn!("calendar: offline"),
        Problem::Refused => warn!("calendar: refused"),
        Problem::NotACalendar => warn!("calendar: not a calendar"),
        Problem::Cancelled => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const SAMPLE_ICS: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Team\r\nBEGIN:VEVENT\r\nDTSTART:20261230T100000Z\r\nDTEND:20261230T110000Z\r\nSUMMARY:Sync\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[derive(Clone, Default)]
    struct FakeStore {
        value: Arc<Mutex<Option<String>>>,
        fail_load: Arc<AtomicBool>,
        fail_save: Arc<AtomicBool>,
    }

    impl AddressStore for FakeStore {
        fn load(&mut self) -> Result<Option<String>, String> {
            if self.fail_load.load(Ordering::Relaxed) {
                return Err("read error".into());
            }
            Ok(self.value.lock().unwrap().clone())
        }

        fn save(&mut self, address: &str) -> Result<(), String> {
            if self.fail_save.load(Ordering::Relaxed) {
                return Err("save error".into());
            }
            *self.value.lock().unwrap() = Some(address.to_string());
            Ok(())
        }

        fn clear(&mut self) -> Result<(), String> {
            *self.value.lock().unwrap() = None;
            Ok(())
        }
    }

    struct FakeSource {
        responses: Arc<Mutex<Vec<Result<Calendar, Problem>>>>,
        seen: Arc<Mutex<Vec<String>>>,
    }

    impl CalendarSource for FakeSource {
        fn fetch(&mut self, address: &str) -> Result<Calendar, Problem> {
            self.seen.lock().unwrap().push(address.to_string());
            let mut list = self.responses.lock().unwrap();
            if list.is_empty() {
                Err(Problem::Offline)
            } else {
                list.remove(0)
            }
        }
    }

    #[test]
    fn failed_connect_does_not_overwrite_existing_saved_link() {
        let store =
            FakeStore { value: Arc::new(Mutex::new(Some("https://old.example/a.ics".into()))), ..Default::default() };
        let cal = echo_core::ics::parse(SAMPLE_ICS).unwrap();
        let source = FakeSource {
            responses: Arc::new(Mutex::new(vec![Ok(cal.clone()), Err(Problem::Refused), Ok(cal)])),
            seen: Arc::default(),
        };
        let seen = source.seen.clone();
        let worker = CalendarWorker::start_with(CancelToken::new(), || {}, source, store.clone()).unwrap();

        worker.startup();
        assert_eq!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::SavedAddress { seq: 0, target: ComposeTarget::IcsFile }
        );
        assert!(matches!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::Refreshed { seq: 0, result: Ok(_) }
        ));

        worker.send(CalendarCmd::Connect { seq: 1, address: "https://bad.example/b.ics".into() });
        assert_eq!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::ConnectFailed { seq: 1, problem: Problem::Refused }
        );
        assert_eq!(store.value.lock().unwrap().as_deref(), Some("https://old.example/a.ics"));

        worker.send(CalendarCmd::Connect {
            seq: 2,
            address: "https://calendar.google.com/calendar/ical/user%40gmail.com/private-secret/basic.ics".into(),
        });
        let connected = worker.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(
            connected,
            CalendarNews::Connected { seq: 2, target: ComposeTarget::Google { ref calendar_id }, .. }
                if calendar_id == "user@gmail.com"
        ));
        assert_eq!(
            store.value.lock().unwrap().as_deref(),
            Some("https://calendar.google.com/calendar/ical/user%40gmail.com/private-secret/basic.ics")
        );
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            &[
                "https://old.example/a.ics",
                "https://bad.example/b.ics",
                "https://calendar.google.com/calendar/ical/user%40gmail.com/private-secret/basic.ics"
            ]
        );
    }

    #[test]
    fn disconnect_clears_the_store() {
        let store =
            FakeStore { value: Arc::new(Mutex::new(Some("https://old.example/a.ics".into()))), ..Default::default() };
        let source = FakeSource { responses: Arc::default(), seen: Arc::default() };
        let worker = CalendarWorker::start_with(CancelToken::new(), || {}, source, store.clone()).unwrap();

        worker.send(CalendarCmd::Disconnect { seq: 1 });
        drop(worker);
        assert_eq!(*store.value.lock().unwrap(), None);
    }

    #[test]
    fn refresh_without_readable_address_always_answers() {
        let store = FakeStore::default();
        let source = FakeSource { responses: Arc::default(), seen: Arc::default() };
        let worker = CalendarWorker::start_with(CancelToken::new(), || {}, source, store.clone()).unwrap();

        worker.refresh(3);
        assert_eq!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::Refreshed { seq: 3, result: Err(Problem::Cancelled) }
        );

        store.fail_load.store(true, Ordering::Relaxed);
        worker.refresh(4);
        assert_eq!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::Refreshed { seq: 4, result: Err(Problem::Cancelled) }
        );
    }

    #[test]
    fn connect_when_store_cannot_save_fails_and_keeps_old_link() {
        let store =
            FakeStore { value: Arc::new(Mutex::new(Some("https://old.example/a.ics".into()))), ..Default::default() };
        let cal = echo_core::ics::parse(SAMPLE_ICS).unwrap();
        let source = FakeSource {
            responses: Arc::new(Mutex::new(vec![Ok(cal.clone()), Ok(cal.clone()), Ok(cal)])),
            seen: Arc::default(),
        };
        let seen = source.seen.clone();
        let worker = CalendarWorker::start_with(CancelToken::new(), || {}, source, store.clone()).unwrap();

        worker.startup();
        assert_eq!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::SavedAddress { seq: 0, target: ComposeTarget::IcsFile }
        );
        assert!(matches!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::Refreshed { seq: 0, result: Ok(_) }
        ));

        store.fail_save.store(true, Ordering::Relaxed);
        worker.send(CalendarCmd::Connect { seq: 1, address: "https://new.example/b.ics".into() });
        assert_eq!(worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(), CalendarNews::SaveFailed { seq: 1 });
        assert_eq!(store.value.lock().unwrap().as_deref(), Some("https://old.example/a.ics"));

        worker.refresh(0);
        assert!(matches!(
            worker.rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            CalendarNews::Refreshed { seq: 0, result: Ok(_) }
        ));
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            &["https://old.example/a.ics", "https://new.example/b.ics", "https://old.example/a.ics"]
        );
    }
}
