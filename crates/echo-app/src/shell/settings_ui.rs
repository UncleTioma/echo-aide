#[path = "settings_sections.rs"]
mod sections;
pub(super) use sections::{draw_group, RowSpec};
#[path = "settings_about.rs"]
mod about;
#[path = "settings_ai.rs"]
mod ai;
#[path = "settings_claude_limits.rs"]
mod claude_limits;
#[path = "clip/settings.rs"]
mod clipboard;
#[path = "settings_limits.rs"]
mod limits;
#[path = "settings_subs.rs"]
mod subs;
#[path = "settings_voice_rec.rs"]
mod voice_rec;

pub use about::{light_context, machine_context};

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{mpsc::Receiver, Arc};
use std::time::{Duration, Instant};

const RUNTIME_POLL_INTERVAL: Duration = Duration::from_secs(2);

use super::downloads::{self, Downloads, Kind};
use super::feature_marks as marks;
use super::fetch;
use super::host::Page;
use super::perf;
use super::player_picker::{self, PickerEvent, PlayerPicker, PlayerWorker};
use super::scroll_layer::ScrollSpec;
use super::settings_look::{aligned, icon, put, ring, style, style_of, wrap_lines, Look, Mark};
use super::subscriptions::{self, ClaudeCliUi};
use super::{services, updater};
use echo_brain::providers::{
    chatgpt::{ChatGptAuth, ChatGptStatus},
    ollama::OllamaProvider,
    openai::OpenAiProvider,
    Provider as _,
};
use echo_core::update::desk::Work;
use echo_core::{
    i18n::tr,
    settings::{SecretStore, Settings},
    settings_form::{self as form, Capture, Context, Id, Section, RETIRED_VOICES},
    settings_store,
    smooth_scroll::NOTCH,
    textbox::TextBox,
};
use echo_ui::{place_popup, Point, PopupRequest, Rect, Role, SelectState, Side, Spec, TextAlign, TextStyle, Theme, Ui};

fn tab_marks(section: Section) -> String {
    format!("settings:{}.", section.id())
}

pub const WIDTH: f32 = 955.0;
pub const HEIGHT: f32 = 605.0;
const NAV_W: f32 = 200.0;
const HEAD_H: f32 = 48.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Changed,
    OpenFolder(PathBuf),
    /// "What's new": the update card.
    UpdateCard,
    /// They were connected or disconnected: the bar reads them again.
    ClaudeLimits,
}

pub trait Autostart {
    fn get(&self) -> bool;
    fn set(&self, on: bool) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ServerState {
    #[default]
    NotChecked,
    Checking,
    Online,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConfirmKind {
    /// Offered when the history is switched off, and by its button.
    DeleteHistory,
    ClearModels,
    Uninstall,
}

pub struct SettingsPage {
    pub settings: Settings,
    dir: Option<PathBuf>,
    secrets: Box<dyn SecretStore>,
    autostart: Box<dyn Autostart>,
    pub context: Context,
    pub section: Section,
    texts: HashMap<Id, TextBox>,
    pub(super) provider_texts: HashMap<(&'static str, Id), TextBox>,
    selects: HashMap<Id, SelectState>,
    pub(super) capturing: Option<Id>,
    pub(super) hotkey_errors: HashMap<Id, String>,
    pub(super) expanded_provider: Option<String>,
    pub(super) show_key: HashMap<String, bool>,
    /// "Custom server" was picked: the URL alone cannot say so (an empty one reverts to the default).
    pub(super) openai_custom: bool,
    limits: limits::LimitLines,
    pub(super) ollama_status: ServerState,
    pub(super) lmstudio_status: ServerState,
    server_rx: Option<Receiver<(&'static str, bool)>>,
    pub(super) chatgpt: Arc<ChatGptAuth>,
    pub(super) chatgpt_status: ChatGptStatus,
    pub(super) claude_cli_status: ClaudeCliUi,
    claude_cli_rx: Option<Receiver<ClaudeCliUi>>,
    pub claude_limits: claude_limits::ClaudeLimits,
    /// The folder walk running on a worker.
    context_rx: Option<Receiver<Context>>,
    pub(super) adv_open: [bool; 5],
    picking_voice_dir: Option<Receiver<Option<PathBuf>>>,
    preview_rx: Option<Receiver<Result<(), String>>>,
    pub(super) previewing_voice: bool,
    pub(super) voice_notice: String,
    pub(super) storage_notice: String,
    pub(super) runtime_missing: bool,
    pub(super) runtime_forced: bool,
    runtime_checked_at: Option<Instant>,
    downloads: Arc<Downloads>,
    pub speech_state: Option<fetch::State>,
    local_fetch: Option<fetch::Fetch>,
    pub local_state: Option<fetch::State>,
    tts_fetch: Option<fetch::Fetch>,
    pub tts_state: Option<fetch::State>,
    ollama_fetch: Option<fetch::Fetch>,
    pub ollama_state: Option<fetch::State>,
    pub(super) confirm: Option<ConfirmKind>,
    pub player_picker: PlayerPicker,
    player_worker: PlayerWorker,
    pub player_icon: Option<echo_ui::ImageId>,
    sample_player_images: HashMap<echo_ui::ImageId, echo_gfx::Image>,
    pub scroll: f32,
    content_h: f32,
    view_h: f32,
    /// The body that scrolls, as last painted.
    view: Rect,
    stored_keys: HashMap<String, bool>,
    autostart_on: bool,
    notice: String,
    pub saved: bool,
    area: Rect,
    pub effects: Vec<Effect>,
}

impl SettingsPage {
    pub fn new(
        settings: Settings,
        dir: Option<PathBuf>,
        secrets: Box<dyn SecretStore>,
        autostart: Box<dyn Autostart>,
        context: Context,
    ) -> Self {
        let autostart_on = autostart.get();
        let chatgpt = subscriptions::auth_for(dir.as_deref());
        let chatgpt_status = chatgpt.status();
        let mut page = Self {
            settings,
            dir,
            secrets,
            autostart,
            context,
            section: Section::General,
            texts: HashMap::new(),
            provider_texts: HashMap::new(),
            selects: HashMap::new(),
            capturing: None,
            hotkey_errors: HashMap::new(),
            expanded_provider: None,
            show_key: HashMap::new(),
            openai_custom: false,
            limits: Default::default(),
            ollama_status: ServerState::NotChecked,
            lmstudio_status: ServerState::NotChecked,
            server_rx: None,
            chatgpt,
            chatgpt_status,
            claude_cli_status: ClaudeCliUi::NotChecked,
            claude_cli_rx: None,
            claude_limits: Default::default(),
            context_rx: None,
            adv_open: [false; 5],
            picking_voice_dir: None,
            preview_rx: None,
            previewing_voice: false,
            voice_notice: String::new(),
            storage_notice: String::new(),
            runtime_missing: false,
            runtime_forced: false,
            runtime_checked_at: None,
            downloads: downloads::app().clone(),
            speech_state: None,
            local_fetch: None,
            local_state: None,
            tts_fetch: None,
            tts_state: None,
            ollama_fetch: None,
            ollama_state: None,
            confirm: None,
            player_picker: PlayerPicker::default(),
            player_worker: PlayerWorker::new(0x8500_0000),
            player_icon: None,
            sample_player_images: HashMap::new(),
            scroll: 0.0,
            content_h: 0.0,
            view_h: 0.0,
            view: Rect::default(),
            stored_keys: HashMap::new(),
            autostart_on,
            notice: String::new(),
            saved: false,
            area: Rect::new(0.0, 0.0, WIDTH, HEIGHT),
            effects: Vec::new(),
        };
        if page.dir.is_some() {
            page.attach_downloads();
            page.claude_limits.config = echo_platform::claude_status::config_dir();
            page.look_at_claude_limits();
            page.refresh_runtime_status();
        }
        page
    }

    /// Picks up what is already downloading, or failed, since the page was last open.
    fn attach_downloads(&mut self) {
        let get = |kind| {
            let fetch = self.downloads.get(kind)?;
            let state = fetch.state();
            (state.status != fetch::Status::Done).then(|| (state.status.is_active().then_some(fetch), Some(state)))
        };
        self.speech_state = self.downloads.speech_state(&self.settings).filter(|s| s.status != fetch::Status::Done);
        (self.local_fetch, self.local_state) = get(Kind::LocalModel).unwrap_or_default();
        (self.tts_fetch, self.tts_state) = get(Kind::Voice).unwrap_or_default();
        (self.ollama_fetch, self.ollama_state) = get(Kind::Ollama).unwrap_or_default();
    }

    /// Lets tests use their own downloads instead of the app's.
    #[cfg(test)]
    pub(crate) fn use_downloads(&mut self, downloads: Arc<Downloads>) {
        self.downloads = downloads;
        self.attach_downloads();
    }

    pub fn set_advanced(&mut self, on: bool) {
        self.adv_open = [on; 5];
    }

    pub fn reload(&mut self) {
        let prev_player = self.settings.hub_player.clone();
        if let Some(dir) = &self.dir {
            self.settings = settings_store::load(dir).0;
            self.refresh_context();
        }
        if prev_player != self.settings.hub_player {
            self.player_icon = None;
            self.player_worker.clear_chosen();
        }
        self.texts.clear();
        self.provider_texts.clear();
        self.stored_keys.clear();
    }

    /// Measures the machine again on a worker; `poll` takes the answer. The newest request wins.
    pub fn refresh_context(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        let settings = self.settings.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("echo-settings-context".into()).spawn(move || {
            let started = std::time::Instant::now();
            let context = machine_context(&dir, &settings, Vec::new());
            perf::line(format_args!("settings-context worker={:.2}", perf::ms(started)));
            let _ = tx.send(context);
            echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
        });
        if spawned.is_ok() {
            self.context_rx = Some(rx);
        }
    }

    pub(super) fn change(&mut self, apply: impl FnOnce(&mut Settings)) {
        let _frame = perf::Frame::start("settings-change");
        let folders = (self.settings.voice_dir.clone(), self.settings.stt_engine.clone());
        let prev_tts = self.settings.tts_voice.clone();
        let prev_ollama = (self.settings.ollama_endpoint.clone(), self.settings.ollama_model.clone());
        let prev_player = self.settings.hub_player.clone();
        match &self.dir {
            Some(dir) => match settings_store::update(dir, apply) {
                Ok(saved) => {
                    if saved.openai_base_url != self.settings.openai_base_url {
                        echo_brain::limits::clear("openai");
                    }
                    self.settings = saved;
                    self.notice.clear();
                    self.saved = true;
                    self.effects.push(Effect::Changed);
                }
                Err(e) => self.notice = format!("{}: {e}", tr("Could not save")),
            },
            None => apply(&mut self.settings),
        }
        services::apply_language(&self.settings.language);
        if prev_tts != self.settings.tts_voice && self.tts_fetch.is_none() {
            self.tts_state = None;
            self.voice_notice.clear();
        }
        // The note about the last pull names the model and server it was for.
        if self.ollama_fetch.is_none()
            && prev_ollama != (self.settings.ollama_endpoint.clone(), self.settings.ollama_model.clone())
        {
            self.ollama_state = None;
        }
        // Only these two change what is on disk for us.
        if folders != (self.settings.voice_dir.clone(), self.settings.stt_engine.clone()) {
            if self.local_fetch.is_none() {
                self.local_state = None;
            }
            if self.tts_fetch.is_none() {
                self.tts_state = None;
            }
            self.refresh_context();
        }
        if prev_player != self.settings.hub_player {
            self.player_icon = None;
            self.player_worker.clear_chosen();
        }
        self.texts.clear();
    }

    pub(super) fn start_speech_download(&mut self) {
        self.flush();
        let Some(dir) = self.dir.clone() else { return };
        // Written down first: it goes on after a restart too.
        self.change(|s| downloads::want_speech(s, true));
        self.speech_state = Some(self.downloads.speech(&dir, &self.settings).state());
    }

    pub(super) fn cancel_speech_download(&mut self) {
        self.change(|s| downloads::want_speech(s, false));
        if let Some(fetch) = self.downloads.get(Kind::Speech) {
            fetch.cancel();
            self.speech_state = Some(fetch.state());
        }
    }

    pub(super) fn start_local_download(&mut self) {
        if self.local_fetch.as_ref().is_some_and(|f| f.state().status.is_active()) {
            return;
        }
        let Some(dir) = &self.dir else { return };
        let fetch = self.downloads.local(dir, &self.settings, self.context.has_nvidia_gpu);
        self.local_state = Some(fetch.state());
        self.local_fetch = Some(fetch);
    }

    pub(super) fn cancel_local_download(&mut self) {
        if let Some(fetch) = self.local_fetch.take() {
            fetch.cancel();
            self.local_state = Some(fetch.state());
        }
    }

    /// The chosen voice is not offered any more and is not on disk either.
    fn old_voice_missing(&self) -> bool {
        let id = &self.settings.tts_voice;
        RETIRED_VOICES.iter().any(|v| v.id == id) && !self.context.downloaded_voices.contains(id)
    }

    /// Its folder may be on a drive that is not connected now.
    fn voice_unreachable(&self) -> bool {
        self.dir.as_ref().is_some_and(|dir| services::voice_here(dir, &self.settings, &self.settings.tts_voice))
    }

    pub(super) fn start_tts_download(&mut self) {
        if self.tts_fetch.as_ref().is_some_and(|f| f.state().status.is_active()) {
            return;
        }
        if self.old_voice_missing() {
            self.change(|s| s.tts_voice = Settings::default().tts_voice);
        }
        let Some(dir) = &self.dir else { return };
        self.voice_notice.clear();
        let fetch = self.downloads.voice(dir, &self.settings);
        self.tts_state = Some(fetch.state());
        self.tts_fetch = Some(fetch);
    }

    pub(super) fn cancel_tts_download(&mut self) {
        if let Some(fetch) = self.tts_fetch.take() {
            fetch.cancel();
            self.tts_state = Some(fetch.state());
        }
    }

    pub(super) fn start_ollama_pull(&mut self) {
        // The endpoint and model may still be only typed.
        self.flush();
        if self.dir.is_none() || self.ollama_fetch.as_ref().is_some_and(|f| f.state().status.is_active()) {
            return;
        }
        let fetch = self.downloads.ollama(&self.settings.ollama_endpoint, &self.settings.ollama_model);
        self.ollama_state = Some(fetch.state());
        self.ollama_fetch = Some(fetch);
    }

    pub(super) fn cancel_ollama_pull(&mut self) {
        if let Some(fetch) = self.ollama_fetch.take() {
            fetch.cancel();
            self.ollama_state = Some(fetch.state());
        }
    }

    /// Stops the downloads whose files are about to be removed.
    pub(super) fn stop_file_downloads(&mut self) {
        self.change(|s| downloads::want_speech(s, false));
        self.downloads.stop(&[Kind::Speech, Kind::LocalModel, Kind::Voice]);
        self.speech_state = None;
        (self.local_fetch, self.local_state) = (None, None);
        (self.tts_fetch, self.tts_state) = (None, None);
    }

    pub(super) fn has_key_for(&mut self, provider: &str) -> bool {
        if let Some(&stored) = self.stored_keys.get(provider) {
            return stored;
        }
        let stored = matches!(self.secrets.get(provider), Ok(Some(v)) if !v.is_empty());
        self.stored_keys.insert(provider.to_string(), stored);
        stored
    }

    pub(super) fn save_provider_key(&mut self, provider: &'static str) {
        let Some(field) = self.provider_texts.remove(&(provider, Id::ApiKey)) else { return };
        let key = field.text().trim();
        if key.is_empty() {
            return;
        }
        match self.secrets.set(provider, key) {
            Ok(()) => {
                echo_brain::limits::clear(provider);
                self.notice.clear();
                self.saved = true;
                self.effects.push(Effect::Changed);
            }
            Err(e) => self.notice = format!("{}: {e}", tr("Could not save")),
        }
        self.stored_keys.remove(provider);
    }

    pub(super) fn delete_provider_key(&mut self, provider: &str) {
        if let Err(e) = self.secrets.delete(provider) {
            self.notice = format!("{}: {e}", tr("Could not save"));
        } else {
            echo_brain::limits::clear(provider);
            self.saved = true;
            self.effects.push(Effect::Changed);
        }
        self.stored_keys.remove(provider);
    }

    pub(super) fn openai_preset(&self) -> &'static str {
        if self.openai_custom {
            "custom"
        } else {
            form::openai_preset_id(&self.settings.openai_base_url)
        }
    }

    pub(super) fn provider_setting_value(&self, provider: &str, id: Id) -> &str {
        match (provider, id) {
            ("openai", Id::BaseUrl) => &self.settings.openai_base_url,
            ("openai", Id::Model) => &self.settings.openai_model,
            ("ollama", Id::Endpoint) => &self.settings.ollama_endpoint,
            ("ollama", Id::Model) => &self.settings.ollama_model,
            ("lmstudio", Id::Endpoint) => &self.settings.lmstudio_endpoint,
            _ => "",
        }
    }

    pub(super) fn set_provider_setting(&mut self, provider: &'static str, id: Id, val: &str) {
        let val = val.trim().to_string();
        self.change(|s| match (provider, id) {
            ("openai", Id::BaseUrl) => s.openai_base_url = val,
            ("openai", Id::Model) if !val.is_empty() => s.openai_model = val,
            ("ollama", Id::Endpoint) if !val.is_empty() => s.ollama_endpoint = val,
            ("ollama", Id::Model) if !val.is_empty() => s.ollama_model = val,
            ("lmstudio", Id::Endpoint) if !val.is_empty() => s.lmstudio_endpoint = val,
            _ => {}
        });
        self.provider_texts.remove(&(provider, id));
    }

    pub(super) fn commit_text(&mut self, id: Id) {
        let Some(text) = self.texts.get(&id).map(|t| t.text().to_string()) else { return };
        if text.trim() != form::value(id, &self.settings) {
            self.change(|s| form::set_value(id, s, &text));
        }
        self.texts.remove(&id);
    }

    pub fn flush(&mut self) {
        for provider in ["gemini", "claude", "openai"] {
            self.save_provider_key(provider);
        }
        let pkeys: Vec<(&'static str, Id)> = self.provider_texts.keys().copied().collect();
        for (provider, id) in pkeys {
            if let Some(field) = self.provider_texts.get(&(provider, id)) {
                let text = field.text().trim().to_string();
                if text != self.provider_setting_value(provider, id) {
                    self.set_provider_setting(provider, id, &text);
                }
            }
        }
        let ids: Vec<Id> = self.texts.keys().copied().collect();
        for id in ids {
            self.commit_text(id);
        }
    }

    pub fn show(&mut self, section: Section) {
        self.flush();
        self.close_player_picker();
        self.section = section;
        self.refresh_context();
        if section == Section::Voice {
            self.refresh_runtime_status();
        }
        self.scroll = 0.0;
        self.capturing = None;
        self.hotkey_errors.clear();
    }

    pub fn set_runtime_forced(&mut self, forced: bool) {
        self.runtime_forced = forced;
    }

    pub(super) fn refresh_runtime_status(&mut self) {
        if self.dir.is_none() || self.runtime_forced {
            return;
        }
        self.runtime_missing = echo_platform::vc_runtime::missing();
        self.runtime_checked_at = Some(Instant::now());
    }

    pub fn runtime_wake(&self) -> Option<Duration> {
        if self.dir.is_none() || self.runtime_forced || self.section != Section::Voice || !self.runtime_missing {
            return None;
        }
        Some(self.runtime_checked_at.map_or(Duration::ZERO, |t| RUNTIME_POLL_INTERVAL.saturating_sub(t.elapsed())))
    }

    pub fn panel<A: Clone>(&mut self, ui: &mut Ui<'_, A>, rect: Rect, noop: A) -> bool {
        let k = Look::of(ui.theme());
        self.area = rect;
        ui.set_static_carets(true);
        if self.capturing.is_some() && ui.events().iter().any(|e| matches!(e, echo_ui::Event::Click { .. })) {
            self.capturing = None;
        }
        ui.fill(rect, 12.0, k.panel);
        ui.stroke(rect, 12.0, 1.0, k.tint(0.12));
        let close = self.header(ui, &k, rect, &noop);
        let body = Rect::new(rect.x, rect.y + HEAD_H, rect.w, rect.h - HEAD_H);
        self.navigation(ui, &k, body, &noop);
        self.content(ui, &k, Rect::new(body.x + NAV_W, body.y, body.w - NAV_W - 1.0, body.h - 1.0), &noop);
        if let Some(kind) = self.confirm {
            self.confirm_modal(ui, &k, rect, kind, &noop);
        }
        if self.player_picker.open {
            let wheel = ui.input().wheel.y;
            if wheel != 0.0 {
                self.player_picker.scroll(wheel);
            }
            if let Some(ev) =
                player_picker::paint(ui, rect, &self.settings.hub_player, true, &mut self.player_picker, |_| {
                    noop.clone()
                })
            {
                self.handle_player_picker_event(ev);
            }
        }
        if close {
            marks::mark(&marks::unseen(&tab_marks(self.section)));
        }
        close
    }

    fn header<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, rect: Rect, noop: &A) -> bool {
        let head = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, HEAD_H - 1.0);
        ui.clip(head, 11.0, |ui| ui.fill(head, 0.0, k.header));
        ui.fill(Rect::new(rect.x, rect.y + HEAD_H - 1.0, rect.w, 1.0), 0.0, k.tint(0.1));
        let mid = rect.y + HEAD_H / 2.0;
        icon(ui, Mark::Gear, Point::new(rect.x + 26.0, mid), 18.0, k.indigo_soft);
        let title = tr("Settings");
        let st = style(14.0, 700);
        let tw = ui.measure(title, &st).x.ceil() + 2.0;
        put(ui, title, Rect::new(rect.x + 44.0, mid - 10.0, tw, 20.0), st, k.ink1);
        let version = format!("v{}", env!("CARGO_PKG_VERSION"));
        let mono = TextStyle { size: 11.0, weight: 400, mono: true };
        let vw = ui.measure(&version, &mono).x.ceil() + 18.0;
        let chip = Rect::new(rect.x + 44.0 + tw + 8.0, mid - 11.0, vw, 22.0);
        ui.fill(chip, 11.0, k.tint(0.05));
        ui.stroke(chip, 11.0, 1.0, k.tint(0.1));
        aligned(ui, &version, chip, mono, k.ink4, TextAlign::Center);
        let button_r = Rect::new(rect.right() - 44.0, mid - 14.0, 28.0, 28.0);
        let status = Rect::new(button_r.x - 372.0, mid - 9.0, 360.0, 18.0);
        if !self.notice.is_empty() {
            aligned(ui, &self.notice, status, style_of(12.0), k.danger, TextAlign::End);
        } else if self.saved {
            aligned(ui, tr("✓ Saved"), status, style_of(12.0), k.ink2, TextAlign::End);
        }
        let id = ui.make_id("close-settings");
        let r = ui.widget(id, button_r, Spec::clickable(Role::Button, tr("Close settings"), noop.clone()));
        if r.hovered {
            ui.fill(button_r, 8.0, k.surface2);
        }
        let c = button_r.center();
        let color = if r.hovered { k.ink1 } else { k.ink4 };
        ui.line(Point::new(c.x - 4.5, c.y - 4.5), Point::new(c.x + 4.5, c.y + 4.5), 1.5, color);
        ui.line(Point::new(c.x + 4.5, c.y - 4.5), Point::new(c.x - 4.5, c.y + 4.5), 1.5, color);
        ring(ui, &r, 8.0);
        r.clicked
    }

    fn navigation<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, body: Rect, noop: &A) {
        let nav = Rect::new(body.x + 1.0, body.y, NAV_W - 1.0, body.h - 1.0);
        ui.clip(nav, 0.0, |ui| {
            ui.fill(Rect::new(nav.x, nav.y - 12.0, nav.w + 12.0, nav.h + 12.0), 11.0, k.nav);
        });
        ui.fill(Rect::new(body.x + NAV_W - 1.0, body.y, 1.0, body.h), 0.0, k.line);
        let x = body.x + 12.0;
        let w = NAV_W - 24.0;
        let mut y = body.y + 20.0;
        for section in Section::ALL {
            let tile = Rect::new(x, y, w, 40.0);
            let selected = section == self.section;
            let id = ui.make_id(section.id());
            let mut spec = Spec::clickable(Role::ListItem, tr(section.title()), noop.clone());
            spec.selected = selected;
            let r = ui.widget(id, tile, spec);
            if selected {
                ui.fill(tile, 10.0, k.accent.with_alpha(0.15));
                ui.stroke(tile, 10.0, 1.0, k.accent.with_alpha(0.4));
                ui.fill(Rect::new(tile.x, tile.y + 12.0, 3.0, 16.0), 1.5, k.accent);
            }
            let color = if selected || r.hovered { k.ink1 } else { k.ink4 };
            let mark = match section {
                Section::General => Mark::Sliders,
                Section::Ai => Mark::Sparkles,
                Section::Voice => Mark::Mic,
                Section::Dictaphone => Mark::Record,
                Section::About => Mark::Info,
            };
            let at = Point::new(tile.x + 20.0, tile.center().y);
            icon(ui, mark, at, 16.0, if selected { k.indigo_soft } else { color });
            let weight = if selected { 500 } else { 400 };
            let label = Rect::new(tile.x + 38.0, tile.y + 10.0, w - 44.0, 20.0);
            put(ui, tr(section.title()), label, style(13.0, weight), color);
            if !marks::unseen(&tab_marks(section)).is_empty() {
                marks::dot(ui, tile.right() - 14.0, tile.center().y, marks::Tone::New);
            } else if section == Section::About && updater::has_offer() {
                marks::dot(ui, tile.right() - 14.0, tile.center().y, marks::Tone::Updated);
            }
            ring(ui, &r, 10.0);
            if r.clicked {
                // Leaving a tab and opening one both count as having seen it.
                marks::mark(&marks::unseen(&tab_marks(self.section)));
                marks::mark(&marks::unseen(&tab_marks(section)));
                self.show(section);
            }
            y += 44.0;
        }
        let bottom = body.bottom() - 20.0;
        let hint = tr("Aliases are now in chat: click the lightning button.");
        let lines = wrap_lines(ui, hint, NAV_W - 48.0, &style_of(12.0));
        let h = (lines.len().min(3) as f32) * 16.0;
        let top = bottom - h;
        icon(ui, Mark::Zap, Point::new(body.x + 20.0, top + 8.0), 16.0, k.warn);
        for (i, line) in lines.iter().take(3).enumerate() {
            put(ui, line, Rect::new(body.x + 36.0, top + i as f32 * 16.0, NAV_W - 40.0, 16.0), style_of(12.0), k.ink4);
        }
    }

    fn content<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, view: Rect, noop: &A) {
        let band = Rect::new(view.x + 28.0, view.y, (view.w - 56.0).min(720.0), view.h);
        let list_open = self.selects.values().any(|s| s.open);
        if self.confirm.is_none()
            && !list_open
            && !self.player_picker.open
            && ui.input().pointer.is_some_and(|p| view.contains(p))
        {
            self.scroll += ui.input().wheel.y * NOTCH;
        }
        if self.content_h > 0.0 {
            let max = (self.content_h - view.h).max(0.0);
            self.scroll = self.scroll.clamp(0.0, max);
        } else {
            self.scroll = self.scroll.max(0.0);
        }
        self.view_h = view.h;

        let mut popups = Vec::new();
        let mut end_y = 0.0;
        let start_y = view.y - self.scroll + 24.0;
        ui.clip(view, 0.0, |ui| {
            let mut y = start_y;
            put(ui, tr(self.section.title()), Rect::new(band.x, y, band.w, 28.0), style(20.0, 600), k.ink1);
            y += 32.0;
            let sub_lines = wrap_lines(ui, tr(self.section.subtitle()), band.w, &style_of(13.0));
            for line in &sub_lines {
                put(ui, line, Rect::new(band.x, y, band.w, 18.0), style_of(13.0), k.ink4);
                y += 18.0;
            }
            y += 20.0;
            let timed = perf::on().then(std::time::Instant::now);
            match self.section {
                Section::General => self.draw_general(ui, k, band, &mut y, &mut popups, noop),
                Section::Ai => self.draw_ai(ui, k, band, &mut y, &mut popups, noop),
                Section::Voice => self.draw_voice(ui, k, band, &mut y, &mut popups, noop),
                Section::Dictaphone => self.draw_recorder(ui, k, band, &mut y, &mut popups, noop),
                Section::About => self.draw_about(ui, k, band, &mut y, noop),
            }
            if let Some(t) = timed {
                perf::note(format_args!("section.{}={:.2}", self.section.id(), perf::ms(t)));
            }
            end_y = y;
        });
        self.content_h = (end_y - start_y + 28.0).max(0.0);
        let max = (self.content_h - view.h).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max);
        self.view = view;
        if let Some(bar) = self.still_bar() {
            ui.fill(bar, 3.0, k.tint(0.18));
        }
        for (id, request) in popups {
            self.popup(ui, id, request);
        }
    }

    /// The scroll bar of an offline picture; the window's scroll layer draws its own.
    fn still_bar(&self) -> Option<Rect> {
        let (view, max) = (self.view, self.content_h - self.view.h);
        (max > 0.0).then(|| {
            let track = view.h - 8.0;
            let h = (track * view.h / self.content_h).max(24.0);
            Rect::new(view.right() - 8.0, view.y + 4.0 + (track - h) * self.scroll / max, 6.0, h)
        })
    }

    /// The body as the scroll layer needs it, after the panel was painted.
    pub fn scroll_spec(&self, theme: &Theme) -> Option<ScrollSpec> {
        let k = Look::of(theme);
        let motion = self.settings.bar_layout.items.get("motion");
        (!self.view.is_empty()).then(|| ScrollSpec {
            viewport: self.view,
            scroll: self.scroll,
            content_h: self.content_h.max(self.view.h),
            bar: self.still_bar(),
            thumb: k.tint(0.18),
            background: k.panel,
            calm: motion.and_then(|m| m.get("calm")).and_then(|v| v.as_bool()).unwrap_or(false),
            key: self.section as u64,
        })
    }

    pub fn scroll_into_view(&mut self, rect: Rect) -> bool {
        if self.confirm.is_some() || self.player_picker.open {
            return false;
        }
        let (top, bottom) = (self.area.y + HEAD_H, self.area.y + HEAD_H + self.view_h);
        if rect.x < self.area.x + NAV_W || rect.y < self.area.y + HEAD_H - self.content_h {
            return false;
        }
        let before = self.scroll;
        if rect.y < top {
            self.scroll -= top - rect.y + 12.0;
        } else if rect.bottom() > bottom {
            self.scroll += rect.bottom() - bottom + 12.0;
        }
        self.scroll = self.scroll.clamp(0.0, (self.content_h - self.view_h).max(0.0));
        self.scroll != before
    }

    /// A question waits for its answer.
    pub fn is_asking(&self) -> bool {
        self.confirm.is_some()
    }

    pub fn escape(&mut self) -> bool {
        if self.confirm.take().is_some() {
            return true;
        }
        if self.player_picker.open {
            if !self.player_picker.escape() {
                self.close_player_picker();
            }
            return true;
        }
        let open = self.capturing.take().is_some() || self.selects.values().any(|s| s.open);
        self.selects.values_mut().for_each(SelectState::close);
        open
    }

    pub(super) fn press(&mut self, id: Id) {
        match id {
            Id::SttDownload if self.speech_state.as_ref().is_some_and(|s| s.status.is_active()) => {
                self.cancel_speech_download();
            }
            Id::SttDownload => self.start_speech_download(),
            // The card installs; here one only asks.
            Id::CheckUpdates => {
                let work = updater::status().work;
                if work != Work::Checking && !work.is_installing() {
                    updater::check();
                }
            }
            Id::OpenRecordings => {
                if let Some(dir) = &self.dir {
                    self.effects.push(Effect::OpenFolder(dir.join("recordings")));
                }
            }
            _ => {}
        }
    }

    pub fn set_chatgpt(&mut self, auth: Arc<ChatGptAuth>) {
        self.chatgpt_status = auth.status();
        self.chatgpt = auth;
    }

    pub fn set_claude_cli_status(&mut self, status: ClaudeCliUi) {
        self.claude_cli_status = status;
    }

    pub(super) fn refresh_claude_cli(&mut self) {
        if self.dir.is_none() || self.claude_cli_status == ClaudeCliUi::Checking {
            return;
        }
        if let Some(rx) = subscriptions::check_claude() {
            self.claude_cli_status = ClaudeCliUi::Checking;
            self.claude_cli_rx = Some(rx);
        }
    }

    pub(super) fn start_chatgpt_sign_in(&mut self) {
        if self.dir.is_some() && !self.chatgpt_status.signing_in && subscriptions::sign_in(&self.chatgpt) {
            self.chatgpt_status.signing_in = true;
            self.chatgpt_status.last_error.clear();
        }
    }

    pub(super) fn sign_out_chatgpt(&mut self) {
        if self.dir.is_some() {
            subscriptions::sign_out(&self.chatgpt);
        }
    }

    pub(super) fn open_url(&self, url: &str) {
        if self.dir.is_some() && std::env::var_os("ECHO_TEST").is_none() {
            echo_platform::system_widgets::launch(url);
        }
    }

    pub(super) fn check_server(&mut self, provider: &'static str) {
        self.flush();
        self.probe_server(provider);
    }

    fn probe_server(&mut self, provider: &'static str) {
        if self.dir.is_none() {
            return;
        }
        let endpoint = if provider == "ollama" {
            self.settings.ollama_endpoint.clone()
        } else {
            self.settings.lmstudio_endpoint.clone()
        };
        if provider == "ollama" {
            self.ollama_status = ServerState::Checking;
        } else {
            self.lmstudio_status = ServerState::Checking;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.server_rx = Some(rx);
        let _ = std::thread::Builder::new().name("echo-server-check".into()).spawn(move || {
            let ok = if provider == "ollama" {
                OllamaProvider::new(&endpoint).list_models().is_ok()
            } else {
                OpenAiProvider::lm_studio(&endpoint).list_models().is_ok()
            };
            let _ = tx.send((provider, ok));
            echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
        });
    }

    pub(super) fn pick_voice_folder(&mut self) {
        if self.dir.is_none() || self.picking_voice_dir.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new()
            .name("echo-voice-folder".into())
            .spawn(move || {
                let _ = tx.send(echo_platform::save_dialog::pick_folder());
                echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
            })
            .is_ok()
        {
            self.picking_voice_dir = Some(rx);
        }
    }

    fn popup<A: Clone>(&mut self, ui: &mut Ui<'_, A>, id: Id, request: PopupRequest) {
        let bounds = self.area;
        let choices = match id {
            Id::Provider => self.ai_provider_choices(),
            Id::SttEngine => voice_rec::stt_model_choices(&self.context),
            _ => form::choices(id, &self.settings, &self.context),
        };
        let labels: Vec<&str> = choices.iter().map(|c| c.1.as_str()).collect();
        let current = form::value(id, &self.settings);
        let selected = choices.iter().position(|c| c.0 == current).unwrap_or(0);
        let size = Point::new(request.size.x, request.size.y.min(bounds.h - 16.0));
        let rect = place_popup(request.anchor, size, bounds, Side::Below, 4.0);
        let Some(state) = self.selects.get_mut(&id) else { return };
        let input = ui.input();
        let outside = input.pressed(echo_ui::Button::Left) && input.pointer.is_some_and(|p| !rect.contains(p));
        ui.modal(bounds, "select backdrop");
        ui.push_id(&id);
        let chosen = ui.select_popup(rect, &labels, selected, state);
        ui.pop_id();
        if outside {
            state.close();
        }
        if let Some((value, _)) = chosen.and_then(|i| choices.get(i)) {
            let value = value.clone();
            self.flush();
            self.change(|s| form::set_value(id, s, &value));
        }
    }

    pub fn player_images(&self) -> HashMap<echo_ui::ImageId, echo_gfx::Image> {
        let mut out = self.player_worker.images().clone();
        out.extend(self.sample_player_images.iter().map(|(k, v)| (*k, v.clone())));
        out
    }

    pub(super) fn open_player_picker(&mut self) {
        self.player_worker.open(&mut self.player_picker, String::new(), self.player_icon);
    }

    fn close_player_picker(&mut self) {
        self.player_worker.close(&mut self.player_picker, self.player_icon);
    }

    pub(crate) fn sample_player_picker(&mut self, open: bool, other: bool) {
        player_picker::sample(&mut self.player_picker, &mut self.sample_player_images, 0x8500_0000, other, false);
        self.player_picker.open = open;
        if let echo_core::hub::PlayerChoice::App(p) = &self.settings.hub_player {
            self.player_icon = self.player_picker.icons.get(&p.target).copied();
        }
    }

    fn handle_player_picker_event(&mut self, ev: PickerEvent) {
        match ev {
            PickerEvent::Pick(idx) => {
                if let Some(player) = self.player_picker.picked_app(idx) {
                    let cached = self.player_picker.icons.get(&player.target).copied();
                    self.player_worker.close(&mut self.player_picker, cached.or(self.player_icon));
                    self.change(|s| s.hub_player = echo_core::hub::PlayerChoice::App(player.clone()));
                    if let Some(id) = cached {
                        self.player_icon = Some(id);
                        self.player_worker.set_chosen_asked(Some(player.target));
                    }
                }
            }
            PickerEvent::Echo => {
                self.close_player_picker();
                self.change(|s| s.hub_player = echo_core::hub::PlayerChoice::Echo);
            }
            PickerEvent::Nothing => {
                self.close_player_picker();
                self.change(|s| s.hub_player = echo_core::hub::PlayerChoice::Nothing);
            }
            PickerEvent::Unset => {
                self.close_player_picker();
                self.change(|s| s.hub_player = echo_core::hub::PlayerChoice::Unset);
            }
            PickerEvent::Other => self.player_picker.enter_other(),
            PickerEvent::Back => self.player_picker.back(),
            PickerEvent::Close => self.close_player_picker(),
        }
    }
}

impl Page for SettingsPage {
    fn title(&self) -> String {
        tr("Echo settings").into()
    }

    fn size(&self) -> (f32, f32) {
        (WIDTH, HEIGHT)
    }

    fn theme(&self) -> Theme {
        services::theme_of(&self.settings)
    }

    fn view(&mut self, ui: &mut Ui<'_, ()>) {
        self.panel(ui, Rect::new(0.0, 0.0, WIDTH, HEIGHT), ());
    }

    fn capturing(&self) -> bool {
        self.capturing.is_some()
    }

    fn key(&mut self, vk: u16, mods: u8) {
        let Some(id) = self.capturing else { return };
        match form::capture_hotkey(vk, mods) {
            Capture::Wait => {}
            Capture::Cancel => {
                self.capturing = None;
                self.hotkey_errors.remove(&id);
            }
            Capture::Set(binding) => {
                let others = [
                    (Id::TextHotkey, &self.settings.text_hotkey, "Type to Echo"),
                    (Id::VoiceHotkey, &self.settings.voice_hotkey, "Talk to Echo"),
                    (Id::ClipboardHotkey, &self.settings.clipboard_hotkey, "Open the history"),
                ];
                let taken = others.iter().find(|(o, val, _)| *o != id && form::hotkeys_conflict(&binding, val));
                if let Some(other_label) = taken.map(|(.., label)| tr(label)) {
                    let msg = tr("This shortcut is already used for \"{label}\"").replace("{label}", other_label);
                    self.hotkey_errors.insert(id, msg);
                    return;
                }
                self.capturing = None;
                self.hotkey_errors.remove(&id);
                self.change(|s| form::set_value(id, s, &binding));
            }
            Capture::Rejected(_) => {
                self.hotkey_errors.insert(id, tr("This key cannot be used").into());
            }
        }
    }

    fn blur(&mut self) {
        self.capturing = None;
        self.selects.values_mut().for_each(SelectState::close);
        self.close_player_picker();
        self.flush();
    }

    fn reveal(&mut self, rect: Rect) -> bool {
        self.scroll_into_view(rect)
    }

    fn close(&mut self) {
        self.capturing = None;
        self.close_player_picker();
        self.flush();
    }

    fn poll(&mut self) -> bool {
        let mut changed = self.poll_limits();
        if self.dir.is_some()
            && !self.runtime_forced
            && self.section == Section::Voice
            && self.runtime_checked_at.is_none_or(|t| t.elapsed() >= RUNTIME_POLL_INTERVAL)
        {
            let prev = self.runtime_missing;
            self.refresh_runtime_status();
            changed |= self.runtime_missing != prev;
        }
        if let Some(rx) = &self.context_rx {
            if let Ok(mut context) = rx.try_recv() {
                self.context_rx = None;
                context.microphones = std::mem::take(&mut self.context.microphones);
                context.ides = std::mem::take(&mut self.context.ides);
                changed = true;
                self.context = context;
                // The folder may have changed to one without the voice.
                if self.old_voice_missing() && !self.voice_unreachable() {
                    self.change(|s| s.tts_voice = Settings::default().tts_voice);
                }
            }
        }
        if let Some(rx) = &self.picking_voice_dir {
            if let Ok(picked) = rx.try_recv() {
                self.picking_voice_dir = None;
                if let Some(path) = picked {
                    let folder = path.to_string_lossy().into_owned();
                    self.change(|s| s.voice_dir = folder);
                }
                changed = true;
            }
        }
        if let Some(rx) = &self.server_rx {
            while let Ok((provider, ok)) = rx.try_recv() {
                let st = if ok { ServerState::Online } else { ServerState::Unavailable };
                if provider == "ollama" {
                    self.ollama_status = st;
                } else {
                    self.lmstudio_status = st;
                }
                changed = true;
            }
        }
        if let Some(rx) = &self.preview_rx {
            if let Ok(res) = rx.try_recv() {
                self.preview_rx = None;
                self.previewing_voice = false;
                self.voice_notice = res.err().unwrap_or_default();
                changed = true;
            }
        }
        if self.dir.is_some() {
            // Echo itself starts and stops this one, so it is looked up each time.
            let mut state = self.downloads.speech_state(&self.settings);
            if state.as_ref().is_some_and(|s| s.status == fetch::Status::Done) {
                state = None;
                if self.speech_state.is_some() {
                    self.context.stt_ready = true;
                    self.refresh_context();
                }
            }
            changed |= state != self.speech_state;
            self.speech_state = state;
        }
        if let Some(fetch) = &self.local_fetch {
            let st = fetch.state();
            if self.local_state.as_ref() != Some(&st) {
                self.local_state = Some(st.clone());
                changed = true;
            }
            if !st.status.is_active() {
                self.local_fetch = None;
                if st.status == fetch::Status::Done {
                    self.local_state = None;
                    self.context.local_model_ready = true;
                    self.refresh_context();
                    self.effects.push(Effect::Changed);
                }
                changed = true;
            }
        }
        if let Some(fetch) = &self.tts_fetch {
            let st = fetch.state();
            if self.tts_state.as_ref() != Some(&st) {
                self.tts_state = Some(st.clone());
                changed = true;
            }
            if !st.status.is_active() {
                self.tts_fetch = None;
                if st.status == fetch::Status::Done {
                    self.tts_state = None;
                    self.context.piper_ready = true;
                    let norm = echo_voice::tts::voices::normalize_voice_id(&self.settings.tts_voice).to_string();
                    if !self.context.downloaded_voices.contains(&self.settings.tts_voice) {
                        self.context.downloaded_voices.push(self.settings.tts_voice.clone());
                    }
                    if !self.context.downloaded_voices.contains(&norm) {
                        self.context.downloaded_voices.push(norm);
                    }
                    self.voice_notice.clear();
                    self.refresh_context();
                    self.effects.push(Effect::Changed);
                }
                changed = true;
            }
        }
        if let Some(fetch) = &self.ollama_fetch {
            let st = fetch.state();
            if self.ollama_state.as_ref() != Some(&st) {
                self.ollama_state = Some(st.clone());
                changed = true;
            }
            if !st.status.is_active() {
                self.ollama_fetch = None;
                if st.status == fetch::Status::Done {
                    // The server has a new model: look again.
                    self.probe_server("ollama");
                    self.effects.push(Effect::Changed);
                }
                changed = true;
            }
        }
        if let Some(rx) = &self.claude_cli_rx {
            if let Ok(next) = rx.try_recv() {
                self.claude_cli_rx = None;
                let was_ready = self.claude_cli_status == ClaudeCliUi::Ready;
                let now_ready = next == ClaudeCliUi::Ready;
                self.claude_cli_status = next;
                if was_ready != now_ready {
                    self.effects.push(Effect::Changed);
                }
                changed = true;
            }
        }
        let next_chatgpt = self.chatgpt.status();
        if next_chatgpt != self.chatgpt_status {
            let was_ready = subscriptions::plan_ready(&self.chatgpt_status);
            let now_ready = subscriptions::plan_ready(&next_chatgpt);
            self.chatgpt_status = next_chatgpt;
            if was_ready != now_ready {
                self.saved = true;
                self.effects.push(Effect::Changed);
            }
            changed = true;
        }
        let player_res = self.player_worker.poll(
            &mut self.player_picker,
            &self.settings.hub_player,
            &mut self.player_icon,
            self.dir.as_deref(),
            1.5,
            self.dir.is_some() && self.section == Section::General,
        );
        changed |= player_res.changed;
        changed
    }
}
