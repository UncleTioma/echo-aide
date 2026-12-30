use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_core::i18n::tr;

use crate::recorder::{Meta, Status, Timestamp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicrophoneUse {
    pub id: String,
    pub app: String,
    pub started_at: Timestamp,
}

pub trait MicrophoneRegistry: Send + Sync {
    fn active_microphones(&self) -> Result<Vec<MicrophoneUse>, String>;
}

#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsMicrophoneRegistry;

#[cfg(windows)]
impl MicrophoneRegistry for WindowsMicrophoneRegistry {
    fn active_microphones(&self) -> Result<Vec<MicrophoneUse>, String> {
        echo_platform::callwatch::active_microphones()
            .map(|items| {
                items
                    .into_iter()
                    .map(|m| MicrophoneUse {
                        id: m.id,
                        app: m.app,
                        started_at: Timestamp::from_system_time(m.started_at),
                    })
                    .collect()
            })
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallWatchOptions {
    pub enabled: bool,
    pub browsers: bool,
    pub auto_stop: bool,
}

impl Default for CallWatchOptions {
    fn default() -> Self {
        Self { enabled: false, browsers: false, auto_stop: true }
    }
}

pub type OptionsFn = Arc<dyn Fn() -> CallWatchOptions + Send + Sync>;
pub type CurrentMetaFn = Arc<dyn Fn() -> Meta + Send + Sync>;
pub type PromptFn = Arc<dyn Fn(&str) + Send + Sync>;
pub type StartCallFn = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;
pub type StopCallFn = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;
pub type CallNotifyFn = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Clone)]
pub struct CallWatchConfig {
    pub registry: Arc<dyn MicrophoneRegistry>,
    pub own_exe: String,
    pub options: OptionsFn,
    pub current: CurrentMetaFn,
    pub prompt: PromptFn,
    pub start: StartCallFn,
    pub stop: StopCallFn,
    pub notify: Option<CallNotifyFn>,
}

#[derive(Debug, Clone)]
struct CallSession {
    start: Timestamp,
    prompted: bool,
}

#[derive(Default)]
struct WatcherState {
    pending: HashSet<String>,
    sessions: HashMap<String, CallSession>,
    missing: Option<Timestamp>,
    active_id: String,
}

pub struct CallWatcher {
    cfg: CallWatchConfig,
    state: Mutex<WatcherState>,
}

pub struct CallWatchHandle {
    stop_flag: Arc<AtomicBool>,
    signal: Arc<(Mutex<bool>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for CallWatchHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Ok(mut g) = self.signal.0.lock() {
            *g = true;
            self.signal.1.notify_all();
        }
        if let Some(h) = self.thread.take() {
            let _ = h.join();
        }
    }
}

impl CallWatcher {
    pub fn new(cfg: CallWatchConfig) -> Self {
        Self { cfg, state: Mutex::new(WatcherState::default()) }
    }

    pub fn start_background(self: &Arc<Self>) -> Result<CallWatchHandle, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let signal = Arc::new((Mutex::new(false), Condvar::new()));
        let watcher = Arc::clone(self);
        let flag_ref = Arc::clone(&stop_flag);
        let sig_ref = Arc::clone(&signal);
        let thread = std::thread::Builder::new()
            .name("echo-callwatch".into())
            .spawn(move || loop {
                let guard = sig_ref.0.lock().unwrap_or_else(|e| e.into_inner());
                if *guard || flag_ref.load(Ordering::Acquire) {
                    return;
                }
                let (guard, _) =
                    sig_ref.1.wait_timeout(guard, Duration::from_secs(3)).unwrap_or_else(|e| e.into_inner());
                if *guard || flag_ref.load(Ordering::Acquire) {
                    return;
                }
                drop(guard);
                let _ = watcher.poll(Timestamp::now());
            })
            .map_err(|e| e.to_string())?;
        Ok(CallWatchHandle { stop_flag, signal, thread: Some(thread) })
    }

    /// Leaves session state unchanged on registry failure so an unreadable registry
    /// is never mistaken for a call ending.
    pub fn poll(&self, now: Timestamp) -> Result<(), String> {
        let opts = (self.cfg.options)();
        if !opts.enabled {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.pending.clear();
            st.sessions.clear();
            st.missing = None;
            return Ok(());
        }

        let uses = match self.cfg.registry.active_microphones() {
            Ok(uses) => uses,
            Err(err) => {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.missing = None;
                return Err(err);
            }
        };

        let current = (self.cfg.current)();
        let recording = matches!(current.status, Status::Recording | Status::Paused);
        let mut to_prompt: Vec<String> = Vec::new();
        let mut should_stop = false;

        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut active = HashMap::new();
            let mut apps = HashSet::new();

            for entry in uses {
                let app = call_app_name(&entry.app, &self.cfg.own_exe, opts.browsers);
                if app.is_empty() {
                    continue;
                }
                apps.insert(app.to_string());
                let mut session = match st.sessions.get(&entry.id) {
                    Some(prev) if prev.start == entry.started_at => prev.clone(),
                    _ => CallSession { start: entry.started_at, prompted: false },
                };
                if !session.prompted && !recording && now.duration_ms_since(session.start) >= 5_000 {
                    session.prompted = true;
                    st.pending.insert(app.to_string());
                    to_prompt.push(app.to_string());
                }
                active.insert(entry.id, session);
            }

            st.sessions = active;
            st.pending.retain(|app| apps.contains(app));

            if st.active_id != current.id {
                st.active_id = current.id.clone();
                st.missing = None;
            }
            if !recording || current.source != "call_prompt" || !opts.auto_stop || apps.contains(&current.call_app) {
                st.missing = None;
            } else if let Some(missing_at) = st.missing {
                if now.duration_ms_since(missing_at) >= 15_000 {
                    should_stop = true;
                }
            } else {
                st.missing = Some(now);
            }
        }

        for app in to_prompt {
            (self.cfg.prompt)(&app);
        }

        if should_stop {
            (self.cfg.stop)()?;
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.missing = None;
            drop(st);
            if let Some(notify) = &self.cfg.notify {
                notify(tr("Call ended — recording stopped, transcribing"));
            }
        }

        Ok(())
    }

    pub fn activate(&self, args: &str) -> Result<(), String> {
        if args == "recorder:dismiss" {
            self.state.lock().unwrap_or_else(|e| e.into_inner()).pending.clear();
            return Ok(());
        }
        const PREFIX: &str = "recorder:start:";
        let Some(app) = args.strip_prefix(PREFIX) else {
            return Ok(());
        };
        if !(self.cfg.options)().enabled {
            return Ok(());
        }
        let was_pending = self.state.lock().unwrap_or_else(|e| e.into_inner()).pending.remove(app);
        if was_pending {
            return (self.cfg.start)(app);
        }
        Ok(())
    }
}

pub fn call_app_name(path: &str, own_exe: &str, browsers: bool) -> &'static str {
    let norm_path = path.replace('#', "\\").to_lowercase();
    let norm_own = own_exe.replace('#', "\\").to_lowercase();
    if norm_path == norm_own {
        return "";
    }
    let base = norm_path.rsplit('\\').next().unwrap_or(norm_path.as_str());
    match base {
        "telegram.exe" => return "Telegram",
        "zoom.exe" => return "Zoom",
        "ms-teams.exe" | "teams.exe" => return "Teams",
        "discord.exe" => return "Discord",
        "viber.exe" => return "Viber",
        "skype.exe" => return "Skype",
        "slack.exe" => return "Slack",
        "signal.exe" => return "Signal",
        _ => {}
    }
    if norm_path.starts_with("5319275a.whatsappdesktop_") {
        return "WhatsApp";
    }
    if browsers {
        return match base {
            "chrome.exe" => "Chrome",
            "msedge.exe" => "Edge",
            "firefox.exe" => "Firefox",
            "brave.exe" => "Brave",
            "opera.exe" => "Opera",
            _ => "",
        };
    }
    ""
}
