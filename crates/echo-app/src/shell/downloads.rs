//! Downloads belong to the app, not to the page that started them: closing the page leaves them
//! running and the next page picks them up. One per kind at a time.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, MutexGuard, OnceLock,
};
use std::time::{Duration, Instant};

use super::{
    fetch::{Fetch, State, Status},
    services,
};
use echo_core::{
    i18n::{tr, tr_args},
    settings::Settings,
    settings_store,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Speech,
    LocalModel,
    Voice,
    Ollama,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Speech => tr("Speech recognition"),
            Kind::LocalModel => tr("Built-in model"),
            Kind::Voice => tr("Echo voice model"),
            Kind::Ollama => tr("Ollama model"),
        }
    }
}

const KINDS: [Kind; 4] = [Kind::Speech, Kind::LocalModel, Kind::Voice, Kind::Ollama];
/// How long stopping waits for the workers; a read notices the cancel within 50 ms.
const STOP_WAIT: Duration = Duration::from_secs(3);

struct Slot {
    /// What is being fetched: asking for the same again attaches to it.
    key: String,
    fetch: Fetch,
    /// `take_finished` has told about it.
    reported: bool,
}

#[cfg(test)]
pub(crate) type SpeechStub = Box<dyn Fn(Option<Fetch>) -> Fetch + Send>;

#[derive(Default)]
pub struct Downloads {
    slots: Mutex<HashMap<Kind, Slot>>,
    /// Another copy of Echo takes over: what is still wanted is for it to fetch and to tell about.
    closed: AtomicBool,
    /// What stands in for the speech download in tests.
    #[cfg(test)]
    pub(crate) speech_stub: Mutex<Option<SpeechStub>>,
}

/// The downloads of the running app.
pub fn app() -> &'static Arc<Downloads> {
    static APP: OnceLock<Arc<Downloads>> = OnceLock::new();
    APP.get_or_init(Arc::default)
}

fn speech_key(settings: &Settings) -> String {
    format!("{}\n{}", settings.stt_engine, settings.voice_dir)
}

/// The speech download the user asked for; empty: none. Kept in the settings, so it outlives this run.
pub fn want_speech(s: &mut Settings, on: bool) {
    s.stt_download = if on { s.stt_engine.clone() } else { String::new() };
}

fn forget_speech(data: &Path) {
    if let Err(e) = settings_store::update(data, |s| want_speech(s, false)) {
        echo_platform::warn!("speech download: {e}");
    }
}

impl Downloads {
    fn slots(&self) -> MutexGuard<'_, HashMap<Kind, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The last download of this kind, running or not.
    pub fn get(&self, kind: Kind) -> Option<Fetch> {
        self.slots().get(&kind).map(|s| s.fetch.clone())
    }

    /// The running download of `key`, or a new one. Another key replaces the running one; `make`
    /// gets it, cancelled, to wait for.
    pub(crate) fn start(&self, kind: Kind, key: String, make: impl FnOnce(Option<Fetch>) -> Fetch) -> Fetch {
        let mut slots = self.slots();
        if let Some(slot) = slots.get(&kind) {
            if slot.key == key && !slot.fetch.is_cancelled() && slot.fetch.state().status.is_active() {
                return slot.fetch.clone();
            }
        }
        let previous = slots.remove(&kind).map(|slot| slot.fetch).filter(Fetch::is_running);
        if let Some(previous) = &previous {
            previous.cancel();
        }
        let fetch = make(previous);
        slots.insert(kind, Slot { key, fetch: fetch.clone(), reported: false });
        fetch
    }

    pub fn speech(&self, data: &Path, settings: &Settings) -> Fetch {
        self.start(Kind::Speech, speech_key(settings), |previous| {
            #[cfg(test)]
            if let Some(stub) = &*self.speech_stub.lock().unwrap() {
                return stub(previous);
            }
            Fetch::start(data, settings, previous)
        })
    }

    /// The download of the chosen engine into the chosen folder, if this run has had one.
    pub fn speech_state(&self, settings: &Settings) -> Option<State> {
        let slots = self.slots();
        let slot = slots.get(&Kind::Speech).filter(|slot| slot.key == speech_key(settings))?;
        Some(slot.fetch.state())
    }

    /// Makes the speech download what the settings ask for: starts or resumes a wanted one, stops one
    /// that is no longer wanted. Called when Echo starts and after every change of the settings.
    pub fn follow(&self, data: &Path, settings: &Settings) {
        if self.closed.load(Ordering::Relaxed) {
            return;
        }
        let wanted = &settings.stt_download;
        let state = self.speech_state(settings);
        if !wanted.is_empty() && *wanted == settings.stt_engine {
            match state.map(|s| s.status) {
                // A failed one waits for "Retry" or the next start.
                Some(Status::Failed(_)) => return,
                Some(status) if status.is_active() => return,
                _ if services::stt_ready(&services::voice_dir(data, settings), wanted) => {}
                _ => {
                    self.speech(data, settings);
                    return;
                }
            }
        }
        // Here already, cancelled, or another engine has been chosen since.
        if let Some(fetch) = self.get(Kind::Speech).filter(|f| f.state().status.is_active()) {
            fetch.cancel();
        }
        if !wanted.is_empty() {
            forget_speech(data);
        }
    }

    /// Why the microphone does not work yet, if that is about a download.
    pub fn speech_message(&self, settings: &Settings) -> Option<String> {
        let state = self.speech_state(settings)?;
        Some(match state.status {
            Status::Waiting => tr("The speech model is waiting for the internet").into(),
            Status::Failed(_) => tr("The speech model was not downloaded, see Settings > Voice").into(),
            Status::Downloading if state.total > 0 => {
                let percent = (state.done * 100 / state.total).min(100).to_string();
                let text = tr_args("The speech model is still downloading: {percent}%", &[("percent", &percent)]);
                match state.count {
                    0 | 1 => text,
                    count => format!("{text} ({}/{count})", state.index),
                }
            }
            status if status.is_active() => tr("The speech model is almost ready").into(),
            _ => return None,
        })
    }

    pub fn local(&self, data: &Path, settings: &Settings, gpu: bool) -> Fetch {
        let key = settings.voice_dir.clone();
        self.start(Kind::LocalModel, key, |previous| Fetch::start_local(data, settings, gpu, previous))
    }

    pub fn voice(&self, data: &Path, settings: &Settings) -> Fetch {
        let key = format!("{}\n{}", settings.tts_voice, settings.voice_dir);
        self.start(Kind::Voice, key, |previous| Fetch::start_tts(data, settings, previous))
    }

    pub fn ollama(&self, endpoint: &str, model: &str) -> Fetch {
        let key = format!("{endpoint}\n{model}");
        self.start(Kind::Ollama, key, |previous| Fetch::start_pull(endpoint, model, previous))
    }

    /// What has succeeded or finally failed since the last call.
    pub fn take_finished(&self, data: &Path) -> Vec<(Kind, Status)> {
        let mut out = Vec::new();
        if self.closed.load(Ordering::Relaxed) {
            return out;
        }
        for (kind, slot) in self.slots().iter_mut() {
            let status = slot.fetch.state().status;
            if !slot.reported && matches!(status, Status::Done | Status::Failed(_)) {
                slot.reported = true;
                out.push((*kind, status));
            }
        }
        // Before anyone looks at the settings again: a finished download is not wanted a second time.
        if out.contains(&(Kind::Speech, Status::Done)) {
            forget_speech(data);
        }
        out
    }

    /// From now on the settings start nothing and nothing is reported.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
    }

    /// Cancels these and waits for their workers to let go of the files. Part files stay.
    pub fn stop(&self, kinds: &[Kind]) {
        let stopped: Vec<Fetch> = {
            let mut slots = self.slots();
            kinds.iter().filter_map(|k| slots.remove(k)).map(|s| s.fetch).collect()
        };
        stopped.iter().for_each(Fetch::cancel);
        let until = Instant::now() + STOP_WAIT;
        while stopped.iter().any(Fetch::is_running) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Echo is quitting.
    pub fn stop_all(&self) {
        self.stop(&KINDS);
    }
}

/// The line for the pill about a finished download.
pub fn finished_text(kind: Kind, status: &Status, settings: &Settings) -> String {
    match (status, kind) {
        (Status::Done, Kind::Speech) if settings.voice_enabled => {
            tr_args("The microphone is ready: press {key}", &[("key", &settings.voice_hotkey)])
        }
        (Status::Done, _) => tr_args("{name}: downloaded", &[("name", kind.label())]),
        _ => tr_args("{name}: could not be downloaded, see Settings", &[("name", kind.label())]),
    }
}

#[cfg(test)]
#[path = "downloads_tests.rs"]
mod tests;
