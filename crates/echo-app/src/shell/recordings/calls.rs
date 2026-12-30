//! Offering to record a call: the watcher, the question on screen, the answer.

use std::{
    sync::{
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use echo_core::{i18n::tr, recordings::CallOffer, settings::Settings};
use echo_platform::{
    uiloop::{self, Event},
    warn,
};
use echo_ui::{ButtonKind, Rect, TextOpts, Theme, Ui};
use echo_voice::{
    dictaphone::{
        CallWatchConfig, CallWatchHandle, CallWatchOptions, CallWatcher, DictaphoneService, MicrophoneRegistry,
    },
    recorder::{Meta, NotifyFn, StartOptions, Status},
};

use crate::shell::{host::Page, services};

/// Runs only while the offer is turned on in the settings.
pub struct Calls {
    options: Arc<Mutex<CallWatchOptions>>,
    watcher: Arc<CallWatcher>,
    notify: Option<NotifyFn>,
    pub prompts: Receiver<String>,
    _thread: CallWatchHandle,
}

pub fn options_of(s: &Settings) -> CallWatchOptions {
    CallWatchOptions {
        enabled: s.recorder_call_prompt,
        browsers: s.recorder_call_prompt_browsers,
        auto_stop: s.recorder_call_auto_stop,
    }
}

fn watcher(
    service: Arc<DictaphoneService>,
    registry: Arc<dyn MicrophoneRegistry>,
    options: Arc<Mutex<CallWatchOptions>>,
    system_audio: bool,
) -> (Arc<CallWatcher>, Receiver<String>) {
    let (tx, rx) = mpsc::channel();
    let notify = service.notifier();
    let (current, start, stop) = (service.clone(), service.clone(), service);
    let watcher = CallWatcher::new(CallWatchConfig {
        registry,
        own_exe: std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        options: Arc::new(move || *options.lock().unwrap_or_else(|e| e.into_inner())),
        current: Arc::new(move || {
            let state = current.state();
            if !matches!(state.status, Status::Recording | Status::Paused) {
                return Meta::default();
            }
            let meta = current.get(&state.id).map(|(m, _)| m).unwrap_or_default();
            Meta { id: state.id, status: state.status, ..meta }
        }),
        prompt: Arc::new(move |app| {
            let _ = tx.send(app.to_string());
            uiloop::post(Event::DialogInput);
        }),
        start: Arc::new(move |app| {
            let opts = StartOptions { system_audio, source: "call_prompt".into(), call_app: app.into() };
            start.start(opts).map(drop).map_err(|e| e.to_string())
        }),
        stop: Arc::new(move || stop.stop().map(drop).map_err(|e| e.to_string())),
        notify,
    });
    (Arc::new(watcher), rx)
}

impl Calls {
    pub fn start(service: Arc<DictaphoneService>, settings: &Settings) -> Option<Calls> {
        let options = Arc::new(Mutex::new(options_of(settings)));
        let notify = service.notifier();
        let registry = Arc::new(echo_voice::dictaphone::WindowsMicrophoneRegistry);
        let (watcher, prompts) = watcher(service, registry, options.clone(), settings.recorder_system_audio);
        let thread = watcher.start_background().map_err(|e| warn!("call watch: {e}")).ok()?;
        Some(Calls { options, watcher, notify, prompts, _thread: thread })
    }

    pub fn set_settings(&self, settings: &Settings) {
        *self.options.lock().unwrap_or_else(|e| e.into_inner()) = options_of(settings);
    }

    pub fn accept(&self, app: &str) {
        if let Err(e) = self.watcher.activate(&format!("recorder:start:{app}")) {
            warn!("call recording: {e}");
            if let Some(notify) = &self.notify {
                notify(&e);
            }
        }
    }
}

/// Another program holds the microphone for a call.
pub fn in_call() -> bool {
    let own = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let users = echo_platform::callwatch::active_microphones().unwrap_or_default();
    users.iter().any(|u| !echo_voice::dictaphone::call_app_name(&u.app, &own, true).is_empty())
}

const WIDTH: f32 = 380.0;
const HEIGHT: f32 = 140.0;

/// The question itself. It never takes the focus and leaves on its own.
pub struct OfferPage {
    offer: CallOffer,
    settings: Settings,
    opened: Instant,
    /// Set when the user said yes.
    pub accepted: Option<String>,
    closed: bool,
}

impl OfferPage {
    pub fn new(app: &str, settings: Settings) -> Self {
        let mut offer = CallOffer::default();
        offer.offer(app, Duration::ZERO);
        Self { offer, settings, opened: Instant::now(), accepted: None, closed: false }
    }
}

impl Page for OfferPage {
    fn title(&self) -> String {
        tr("Record the call?").into()
    }

    fn size(&self) -> (f32, f32) {
        (WIDTH, HEIGHT)
    }

    fn theme(&self) -> Theme {
        services::theme_of(&self.settings)
    }

    fn quiet(&self) -> bool {
        true
    }

    fn view(&mut self, ui: &mut Ui<'_, ()>) {
        let t = ui.theme().clone();
        let app = self.offer.app().unwrap_or_default().to_string();
        let question = format!("{app} {}", tr("is using the microphone."));
        let c = ui.tint(t.text);
        ui.draw_text(&question, Rect::new(16.0, 14.0, WIDTH - 32.0, 24.0), &t.font_body, c, TextOpts::default());
        let c = ui.tint(t.text_dim);
        let note = tr("Tell the others that you are recording");
        ui.draw_text(note, Rect::new(16.0, 42.0, WIDTH - 32.0, 20.0), &t.font_tiny, c, TextOpts::default());
        let row = Rect::new(16.0, HEIGHT - 48.0, WIDTH - 32.0, 32.0);
        let half = (row.w - 8.0) / 2.0;
        if ui.button_kind_at(Rect::new(row.x, row.y, half, row.h), tr("Record"), ButtonKind::Primary, ()).clicked {
            self.accepted = self.offer.accept();
            self.closed = true;
        }
        if ui.button_at(Rect::new(row.x + half + 8.0, row.y, half, row.h), tr("Not now"), ()).clicked {
            self.offer.dismiss();
            self.closed = true;
        }
    }

    fn poll(&mut self) -> bool {
        self.closed |= self.offer.expire(self.opened.elapsed());
        false
    }

    fn wake(&self) -> Option<Duration> {
        self.offer.remaining(self.opened.elapsed())
    }

    fn wants_close(&self) -> bool {
        self.closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_voice::{
        dictaphone::{DictaphoneConfig, MicrophoneUse},
        recorder::Timestamp,
    };

    struct Zoom;
    impl MicrophoneRegistry for Zoom {
        fn active_microphones(&self) -> Result<Vec<MicrophoneUse>, String> {
            Ok(vec![MicrophoneUse {
                id: "z".into(),
                app: r"C:\Zoom\bin\Zoom.exe".into(),
                started_at: Timestamp::from_unix(100, 0),
            }])
        }
    }

    #[test]
    fn a_call_is_offered_once_and_only_when_turned_on() {
        let dir = std::env::temp_dir().join(format!("echo-calls-{}", std::process::id()));
        // No capture sources are configured: nothing can touch a microphone.
        let service = Arc::new(DictaphoneService::new(DictaphoneConfig::new(&dir)));
        let settings = Settings::default();
        let options = Arc::new(Mutex::new(options_of(&settings)));
        let (watch, prompts) = watcher(service, Arc::new(Zoom), options.clone(), true);
        watch.poll(Timestamp::from_unix(110, 0)).unwrap();
        assert!(prompts.try_recv().is_err(), "off by default");
        options.lock().unwrap().enabled = true;
        watch.poll(Timestamp::from_unix(110, 0)).unwrap();
        watch.poll(Timestamp::from_unix(113, 0)).unwrap();
        assert_eq!(prompts.try_iter().collect::<Vec<_>>(), ["Zoom"]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
