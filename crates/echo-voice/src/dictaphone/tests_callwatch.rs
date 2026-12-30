use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::recorder::{Meta, Status, Timestamp};

use super::callwatch::{
    call_app_name, CallWatchConfig, CallWatchOptions, CallWatcher, MicrophoneRegistry, MicrophoneUse,
};

#[derive(Default)]
struct FakeRegistry {
    uses: Mutex<Vec<MicrophoneUse>>,
    err: Mutex<Option<String>>,
    reads: AtomicUsize,
}

impl MicrophoneRegistry for FakeRegistry {
    fn active_microphones(&self) -> Result<Vec<MicrophoneUse>, String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        if let Some(e) = self.err.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(self.uses.lock().unwrap().clone())
    }
}

struct CallWatchFixture {
    w: CallWatcher,
    r: Arc<FakeRegistry>,
    opts: Arc<Mutex<CallWatchOptions>>,
    current: Arc<Mutex<Meta>>,
    prompts: Arc<Mutex<Vec<String>>>,
    starts: Arc<Mutex<Vec<String>>>,
    stops: Arc<AtomicUsize>,
    base: Timestamp,
}

impl CallWatchFixture {
    fn new() -> Self {
        let r = Arc::new(FakeRegistry::default());
        let opts = Arc::new(Mutex::new(CallWatchOptions { enabled: true, browsers: true, auto_stop: true }));
        let current = Arc::new(Mutex::new(Meta::default()));
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let starts = Arc::new(Mutex::new(Vec::new()));
        let stops = Arc::new(AtomicUsize::new(0));

        let o2 = Arc::clone(&opts);
        let c2 = Arc::clone(&current);
        let p2 = Arc::clone(&prompts);
        let s2 = Arc::clone(&starts);
        let st2 = Arc::clone(&stops);
        let c3 = Arc::clone(&current);

        let w = CallWatcher::new(CallWatchConfig {
            registry: r.clone(),
            own_exe: r"C:\Echo\Echo.exe".into(),
            options: Arc::new(move || *o2.lock().unwrap()),
            current: Arc::new(move || c2.lock().unwrap().clone()),
            prompt: Arc::new(move |app| p2.lock().unwrap().push(app.to_string())),
            start: Arc::new(move |app| {
                s2.lock().unwrap().push(app.to_string());
                Ok(())
            }),
            stop: Arc::new(move || {
                st2.fetch_add(1, Ordering::Relaxed);
                c3.lock().unwrap().status = Status::Transcribing;
                Ok(())
            }),
            notify: None,
        });

        Self { w, r, opts, current, prompts, starts, stops, base: Timestamp::from_unix(1_700_000_000, 0) }
    }

    fn poll(&self, seconds: i64) {
        self.w.poll(Timestamp::from_unix(self.base.unix_secs() + seconds, 0)).unwrap();
    }
}

#[test]
fn call_watcher_prompt_session_and_activation() {
    let f = CallWatchFixture::new();
    *f.r.uses.lock().unwrap() =
        vec![MicrophoneUse { id: "telegram".into(), app: "C:#Apps#Telegram.exe".into(), started_at: f.base }];
    f.poll(0);
    f.poll(4);
    assert!(f.prompts.lock().unwrap().is_empty(), "prompted before five seconds");
    f.poll(5);
    f.poll(9);
    assert_eq!(*f.prompts.lock().unwrap(), vec!["Telegram"]);
    assert!(f.starts.lock().unwrap().is_empty());

    for arg in ["recorder:start:Unknown", "other"] {
        f.w.activate(arg).unwrap();
    }
    assert!(f.starts.lock().unwrap().is_empty());

    f.w.activate("recorder:start:Telegram").unwrap();
    let _ = f.w.activate("recorder:start:Telegram");
    assert_eq!(*f.starts.lock().unwrap(), vec!["Telegram"]);

    f.r.uses.lock().unwrap().clear();
    f.poll(12);
    *f.r.uses.lock().unwrap() = vec![MicrophoneUse {
        id: "telegram".into(),
        app: "Telegram.exe".into(),
        started_at: Timestamp::from_unix(f.base.unix_secs() + 13, 0),
    }];
    f.poll(18);
    assert_eq!(f.prompts.lock().unwrap().len(), 2, "new session did not prompt");

    let _ = f.w.activate("recorder:dismiss");
    let _ = f.w.activate("recorder:start:Telegram");
    assert_eq!(f.starts.lock().unwrap().len(), 1, "dismissed prompt started recording");
}

#[test]
fn call_watcher_browser_own_exe_disabled_and_recording() {
    let f = CallWatchFixture::new();
    *f.r.uses.lock().unwrap() = vec![
        MicrophoneUse { id: "own".into(), app: "C:#Echo#Echo.exe".into(), started_at: f.base },
        MicrophoneUse { id: "browser".into(), app: "C:#Apps#chrome.exe".into(), started_at: f.base },
        MicrophoneUse { id: "other".into(), app: "notepad.exe".into(), started_at: f.base },
    ];
    f.opts.lock().unwrap().enabled = false;
    f.poll(9);
    assert_eq!(f.r.reads.load(Ordering::Relaxed), 0, "read registry while disabled");

    {
        let mut o = f.opts.lock().unwrap();
        o.enabled = true;
        o.browsers = false;
    }
    f.poll(9);
    assert!(f.prompts.lock().unwrap().is_empty());

    f.opts.lock().unwrap().browsers = true;
    *f.current.lock().unwrap() = Meta { id: "manual".into(), status: Status::Recording, ..Default::default() };
    f.poll(12);
    assert!(f.prompts.lock().unwrap().is_empty(), "prompted while recording");

    *f.current.lock().unwrap() = Meta::default();
    f.poll(15);
    assert_eq!(*f.prompts.lock().unwrap(), vec!["Chrome"]);

    f.opts.lock().unwrap().enabled = false;
    let _ = f.w.activate("recorder:start:Chrome");
    assert!(f.starts.lock().unwrap().is_empty(), "stale prompt started after disabling");
}

#[test]
fn call_watcher_auto_stop_only_call_prompt() {
    for (source, want) in [("manual", 0), ("call_prompt", 1)] {
        let f = CallWatchFixture::new();
        *f.current.lock().unwrap() = Meta {
            id: "recording".into(),
            status: Status::Recording,
            source: source.into(),
            call_app: "Zoom".into(),
            ..Default::default()
        };
        *f.r.uses.lock().unwrap() =
            vec![MicrophoneUse { id: "zoom".into(), app: "Zoom.exe".into(), started_at: f.base }];
        f.poll(6);
        f.r.uses.lock().unwrap().clear();
        f.poll(9);
        f.poll(23);
        assert_eq!(f.stops.load(Ordering::Relaxed), 0, "stopped too early");
        f.poll(24);
        assert_eq!(f.stops.load(Ordering::Relaxed), want);
    }
}

#[test]
fn call_watcher_registry_failure_and_return_reset_grace() {
    let f = CallWatchFixture::new();
    *f.current.lock().unwrap() = Meta {
        id: "recording".into(),
        status: Status::Paused,
        source: "call_prompt".into(),
        call_app: "Teams".into(),
        ..Default::default()
    };
    f.poll(0);
    *f.r.err.lock().unwrap() = Some("registry unavailable".into());
    assert!(f.w.poll(Timestamp::from_unix(f.base.unix_secs() + 20, 0)).is_err());

    *f.r.err.lock().unwrap() = None;
    f.poll(23);
    assert_eq!(f.stops.load(Ordering::Relaxed), 0, "registry failure counted as call ending");

    *f.r.uses.lock().unwrap() =
        vec![MicrophoneUse { id: "teams".into(), app: "ms-teams.exe".into(), started_at: f.base }];
    f.poll(26);
    f.r.uses.lock().unwrap().clear();
    f.poll(29);
    f.poll(43);
    assert_eq!(f.stops.load(Ordering::Relaxed), 0, "microphone return did not reset grace");

    f.opts.lock().unwrap().auto_stop = false;
    f.poll(50);
    assert_eq!(f.stops.load(Ordering::Relaxed), 0, "auto-stop ignored setting");
}

#[test]
fn call_app_name_matches_known_and_ignores_own_exe() {
    for app in [
        "Telegram.exe",
        "Zoom.exe",
        "ms-teams.exe",
        "Teams.exe",
        "Discord.exe",
        "Viber.exe",
        "Skype.exe",
        "slack.exe",
        "Signal.exe",
        "5319275A.WhatsAppDesktop_cv1g1gvanyjgm",
    ] {
        assert!(!call_app_name(app, "Echo.exe", false).is_empty(), "known app ignored: {app}");
    }
    assert_eq!(call_app_name("C:#Apps#Telegram.exe", r"c:\apps\telegram.exe", true), "");
    assert!(!CallWatchOptions::default().enabled);
}
