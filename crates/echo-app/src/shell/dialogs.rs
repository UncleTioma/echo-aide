//! The settings and wizard windows of the running app, and their offline renders.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::canvas::PainterCanvas;
use super::clip::choice::ChoicePage;
use super::fetch::{Item, State, Status};
use super::host::{Host, Page};
use super::perf;
use super::popups::update::Shown;
use super::privacy::{Desk, PreviewPage};
use super::recordings::calls::{Calls, OfferPage};
use super::recordings::{EngineBackend, RecordingsPage, SummaryHub};
use super::services;
use super::settings_ui::{light_context, Autostart, Effect, SettingsPage};
use super::subscriptions::ClaudeCliUi;
use super::update_window::UpdatePage;
use super::wizard_ui::{Installer, WizardPage};
use echo_brain::providers::{
    chatgpt::{ChatGptAuth, MemoryTokenStore, TokenRecord, REQUIRED_SCOPE},
    Secret,
};
use echo_core::{
    settings::{SecretStore, Settings},
    settings_form::{Context, Section, StorageSummary},
    settings_store,
    setup_flow::Step,
};
use echo_gfx::Gfx;
use echo_platform::{
    credentials::CredentialManagerStore,
    monitors::{self, Monitor},
    uiloop::Dialog,
    warn,
};
use echo_ui::{Input, Rect, Session, Theme};
use echo_voice::dictaphone::DictaphoneService;

struct RunKey;

impl Autostart for RunKey {
    fn get(&self) -> bool {
        echo_platform::install::is_autostart_enabled()
    }
    fn set(&self, on: bool) -> Result<(), String> {
        set_autostart(on)
    }
}

pub(crate) fn set_autostart(on: bool) -> Result<(), String> {
    // An installed copy wins over the one that happens to be running.
    let exe = match echo_platform::install::installed_exe_path_from_env().filter(|p| p.is_file()) {
        Some(p) => p,
        None => std::env::current_exe().map_err(|e| e.to_string())?,
    };
    echo_platform::install::set_autostart(&exe, on).map_err(|e| e.to_string())
}

pub struct Dialogs {
    dir: PathBuf,
    wizard: Option<Host<WizardPage>>,
    recorder: Option<Arc<DictaphoneService>>,
    summaries: Arc<SummaryHub>,
    calls: Option<Calls>,
    offer: Option<Host<OfferPage>>,
    preview: Option<Host<PreviewPage>>,
    update: Option<Host<UpdatePage>>,
    clipboard: Option<Host<ChoicePage>>,
    /// The installed copy is about to take over; stays true until this one is gone.
    handed_over: bool,
    /// A window closed since [`Self::take_released`].
    released: bool,
}

/// Drops the window in `slot`; true if there was one.
fn close<P: Page>(slot: &mut Option<Host<P>>) -> bool {
    slot.take().is_some()
}

/// Off here also means that the little that was kept goes: the button says so.
fn answer_clipboard(dir: &Path, on: bool) -> bool {
    if let Err(e) = settings_store::update(dir, |s| s.clipboard_history_enabled = on) {
        warn!("clipboard history: {e}");
        return false;
    }
    if !on {
        super::clip::request_wipe();
    }
    true
}

/// The settings panel with the real credential store, registry and devices.
pub fn settings_page(dir: &Path) -> SettingsPage {
    let mut frame = perf::Frame::start("settings-open");
    let mut settings = settings_store::load(dir).0;
    let microphones = services::microphones();
    let ids: Vec<String> = microphones.iter().map(|(id, _)| id.clone()).collect();
    echo_core::voice::migrate_microphone(&mut settings, &ids);
    if let Some(f) = &mut frame {
        f.lap("microphones");
    }
    let context = light_context(dir, &settings, microphones);
    let mut page = SettingsPage::new(
        settings,
        Some(dir.to_path_buf()),
        Box::new(CredentialManagerStore),
        Box::new(RunKey),
        context,
    );
    // The folder sizes follow from a worker.
    page.refresh_context();
    if let Some(f) = &mut frame {
        f.lap("page");
    }
    page
}

pub fn open_folder(path: &Path) {
    if std::env::var_os("ECHO_TEST").is_some() {
        return;
    }
    let _ = std::fs::create_dir_all(path);
    echo_platform::system_widgets::launch(&path.to_string_lossy());
}

impl Dialogs {
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            wizard: None,
            recorder: None,
            summaries: Arc::default(),
            calls: None,
            offer: None,
            preview: None,
            update: None,
            clipboard: None,
            handed_over: false,
            released: false,
        }
    }

    /// True once after a window closed: its picture is freed and the drawing caches can go.
    pub fn take_released(&mut self) -> bool {
        std::mem::take(&mut self.released)
    }

    /// The one dictaphone service of the app, needed by the recordings panel.
    pub fn set_recorder(&mut self, recorder: Arc<DictaphoneService>) {
        self.recorder = Some(recorder);
    }

    /// Starts or stops the call watcher as the settings ask, and drops audio that is too old.
    /// `recorder` is only called when one of the two is wanted.
    pub fn sync_recorder(&mut self, settings: &Settings, recorder: impl FnOnce() -> Arc<DictaphoneService>) {
        if !settings.recorder_call_prompt {
            self.calls = None;
            self.released |= close(&mut self.offer);
        }
        match &self.calls {
            Some(calls) => calls.set_settings(settings),
            None if settings.recorder_call_prompt => self.calls = Calls::start(recorder(), settings),
            None => {}
        }
    }

    /// Setup is over and the installed copy takes over: this one must not bring up its bar any more.
    pub fn leaving(&self) -> bool {
        self.handed_over || self.wizard.as_ref().is_some_and(|host| host.page.leaving())
    }

    fn hand_over(&mut self, exe: PathBuf) {
        self.handed_over = true;
        super::downloads::app().close();
        crate::setup::go_on_from(exe);
    }

    pub fn open(&mut self, gfx: &Gfx, which: Dialog, monitor: Monitor, try_mode: bool) {
        let settings = settings_store::load(&self.dir).0;
        let result = match which {
            // Settings and recordings open inside the chat window.
            Dialog::Settings | Dialog::Recordings => Ok(()),
            // Its place depends on the bar: see `open_update`.
            Dialog::Update => Ok(()),
            Dialog::Clipboard => {
                self.released |= close(&mut self.clipboard);
                Host::new(gfx, ChoicePage::new(settings), monitor).map(|h| self.clipboard = Some(h))
            }
            Dialog::Wizard => match &self.wizard {
                Some(host) => {
                    host.focus();
                    Ok(())
                }
                None => {
                    let nvidia = echo_voice::stt::choice::has_nvidia_gpu();
                    let installer = crate::setup::installer(try_mode, settings.setup_completed);
                    let mut page =
                        WizardPage::new(settings, Some(self.dir.clone()), Box::new(CredentialManagerStore), nvidia);
                    page.check_online = true;
                    if let Some(installer) = installer {
                        page.set_installer(Arc::new(installer));
                    }
                    Host::new(gfx, page, monitor).map(|h| self.wizard = Some(h))
                }
            },
        };
        if let Err(e) = result {
            warn!("cannot open the {which:?} window: {e}");
        }
    }

    /// The update card in a window of its own.
    pub fn open_update(&mut self, gfx: &Gfx, shown: Shown, monitor: Monitor) {
        self.close_update();
        let page = UpdatePage::new(shown, settings_store::load(&self.dir).0).measured(gfx);
        match Host::new(gfx, page, monitor) {
            Ok(host) => self.update = Some(host),
            Err(e) => warn!("cannot open the update window: {e}"),
        }
    }

    pub fn close_update(&mut self) {
        self.released |= close(&mut self.update);
    }

    pub fn wizard_open(&self) -> bool {
        self.wizard.is_some()
    }

    /// The question about the clipboard history; true when the answer changed the settings.
    fn update_clipboard(&mut self, gfx: &Gfx) -> bool {
        let Some(host) = &mut self.clipboard else { return false };
        let open = host.update(gfx);
        let answer = host.page.answer.take();
        if !open {
            self.released |= close(&mut self.clipboard);
        }
        answer.is_some_and(|on| answer_clipboard(&self.dir, on))
    }

    pub fn update_open(&self) -> bool {
        self.update.is_some()
    }

    /// The recordings panel of the chat. Summaries in progress outlive it in the shared hub.
    pub fn recordings_page(&self) -> Option<RecordingsPage> {
        let service = self.recorder.as_ref()?;
        let backend =
            EngineBackend::with_summaries(service.clone(), self.dir.join("recordings"), self.summaries.clone());
        let settings = settings_store::load(&self.dir).0;
        Some(RecordingsPage::new(Box::new(backend), settings, Some(self.dir.clone())))
    }

    /// The call offer.
    fn update_recorder(&mut self, gfx: &Gfx) {
        if let Some(app) = self.calls.as_ref().and_then(|c| c.prompts.try_iter().last()) {
            if let Some(monitor) = monitors::enumerate().into_iter().find(|m| m.primary) {
                let settings = settings_store::load(&self.dir).0;
                match Host::new(gfx, OfferPage::new(&app, settings), monitor) {
                    Ok(host) => self.offer = Some(host),
                    Err(e) => warn!("call offer: {e}"),
                }
            }
        }
        if let Some(host) = &mut self.offer {
            let open = host.update(gfx);
            if let (Some(app), Some(calls)) = (host.page.accepted.take(), &self.calls) {
                calls.accept(&app);
            }
            if !open {
                self.released |= close(&mut self.offer);
            }
        }
    }

    /// The redaction preview of the oldest request waiting for one.
    fn update_preview(&mut self, gfx: &Gfx) {
        let desk = Desk::global();
        if self.preview.is_none() {
            let Some(view) = desk.current() else { return };
            let (id, settings) = (view.id, settings_store::load(&self.dir).0);
            // No window, no consent: the request is refused rather than sent unseen.
            let refuse = || desk.answer(id, super::privacy::Answer::Cancel);
            if echo_platform::quiet::quiet() {
                echo_platform::quiet::blocked("open", "privacy preview", "");
                return refuse();
            }
            let Some(monitor) = monitors::enumerate().into_iter().find(|m| m.primary) else { return refuse() };
            match Host::new(gfx, PreviewPage::new(desk.clone(), view, settings), monitor) {
                Ok(host) => self.preview = Some(host),
                Err(e) => {
                    warn!("cannot open the privacy preview: {e}");
                    return refuse();
                }
            }
        }
        if self.preview.as_mut().is_some_and(|host| !host.update(gfx)) {
            self.released |= close(&mut self.preview);
            // The next waiting request gets its window.
            echo_platform::uiloop::post(echo_platform::uiloop::Event::DialogInput);
        }
    }

    pub fn invalidate(&mut self) {
        if let Some(h) = &mut self.wizard {
            h.invalidate();
        }
        if let Some(h) = &mut self.offer {
            h.invalidate();
        }
        if let Some(h) = &mut self.preview {
            h.invalidate();
        }
        if let Some(h) = &mut self.update {
            h.invalidate();
        }
        if let Some(h) = &mut self.clipboard {
            h.invalidate();
        }
    }

    /// Runs both windows. Returns whether settings were saved.
    pub fn update(&mut self, gfx: &Gfx) -> bool {
        self.update_recorder(gfx);
        self.update_preview(gfx);
        if self.update.as_mut().is_some_and(|host| !host.update(gfx)) {
            self.close_update();
        }
        let mut effects = Vec::new();
        let mut wizard_saved = false;
        if let Some(host) = &mut self.wizard {
            let open = host.update(gfx);
            wizard_saved = host.page.effects.contains(&Effect::Changed);
            effects.append(&mut host.page.effects);
            if !open {
                let next = host.page.take_next();
                self.released |= close(&mut self.wizard);
                if let Some(exe) = next {
                    self.hand_over(exe);
                    return false;
                }
                wizard_saved = true;
            }
        }
        let mut changed = self.update_clipboard(gfx) | wizard_saved;
        for effect in effects {
            match effect {
                Effect::Changed => changed = true,
                Effect::OpenFolder(path) => open_folder(&path),
                // Only the settings have it.
                Effect::UpdateCard | Effect::ClaudeLimits => {}
            }
        }
        changed
    }

    pub fn next_wait(&self) -> Option<Duration> {
        [
            self.wizard.as_ref().and_then(Host::next_wait),
            self.offer.as_ref().and_then(Host::next_wait),
            self.update.as_ref().and_then(Host::next_wait),
            self.clipboard.as_ref().and_then(Host::next_wait),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

/// A settings page with no real keys, registry or files behind it.
#[cfg(test)]
pub(crate) fn sample_settings_page() -> SettingsPage {
    let context = Context::default();
    SettingsPage::new(Settings::default(), None, Box::new(SampleSecrets), Box::new(NoAutostart), context)
}

// ---- offline renders ----

/// Stands in for the credential store: renders never read real keys.
struct SampleSecrets;

impl SecretStore for SampleSecrets {
    fn get(&self, provider: &str) -> Result<Option<String>, String> {
        Ok((provider == "gemini").then(|| "sample".into()))
    }
    fn set(&mut self, _: &str, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn delete(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct NoAutostart;

impl Autostart for NoAutostart {
    fn get(&self) -> bool {
        true
    }
    fn set(&self, _: bool) -> Result<(), String> {
        Ok(())
    }
}

pub(super) fn png<P: Page>(page: &mut P, scale: f32) -> Result<Vec<u8>, String> {
    let theme = page.theme();
    let (w, h) = page.size();
    echo_gfx::render_png(w, h, scale, None, |p| {
        let bg = theme.popup_solid;
        p.fill_rounded_rect(echo_gfx::Rect::new(0.0, 0.0, w, h), 0.0, echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0))?;
        let mut canvas = PainterCanvas::new(p);
        Session::<()>::new().paint(
            &mut canvas,
            &theme,
            scale,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, w, h),
            |ui| page.view(ui),
        );
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())
}

/// The built-in model, Piper and the voice not installed: `models=missing|downloading|failed`.
fn sample_downloads(page: &mut SettingsPage, kind: &str) {
    page.context.local_model_ready = false;
    page.context.piper_ready = false;
    page.context.downloaded_voices.clear();
    let status = match kind {
        "downloading" => Status::Downloading,
        "failed" => Status::Failed("hash check failed".into()),
        _ => return,
    };
    let state = |item, done, total| State { item, index: 2, count: 3, done, total, status: status.clone() };
    page.context.stt_ready = false;
    page.context.stt_installed = [false, false];
    page.speech_state = Some(state(Item::Model, 268 * 1024 * 1024, 668_757_119));
    page.local_state = Some(state(Item::LlamaModel, 450 * 1024 * 1024, 1_117_320_736));
    page.tts_state = Some(state(Item::VoiceModel, 40 * 1024 * 1024, 114 * 1024 * 1024));
    page.ollama_state = Some(state(Item::OllamaModel, 1_900 * 1024 * 1024, 4_683_000_000));
}

/// Installs nothing; `true`: as if that had been done already.
struct SampleInstaller(bool);

impl Installer for SampleInstaller {
    fn autostart(&self) -> bool {
        true
    }
    fn install(&self, _autostart: bool) -> Result<Option<PathBuf>, String> {
        Ok(None)
    }
    fn installed(&self) -> Option<PathBuf> {
        self.0.then(|| "echo-aide.exe".into())
    }
    fn stay(&self, _autostart: bool) {}
}

/// A made-up subscription for the signed-in render; nothing is stored or sent.
fn sample_auth() -> std::sync::Arc<ChatGptAuth> {
    let record = TokenRecord {
        issuer: String::new(),
        subject: "sample".into(),
        email: "you@example.com".into(),
        client_id: String::new(),
        id_token: String::new(),
        access_token: Secret::new("sample"),
        refresh_token: Secret::new(""),
        token_type: String::new(),
        expires_at: 0,
        scopes: vec![REQUIRED_SCOPE.into()],
    };
    std::sync::Arc::new(ChatGptAuth::new(std::sync::Arc::new(MemoryTokenStore::with(record))))
}

/// A release to install, for pictures and tests.
pub(super) fn sample_release(long: bool) -> echo_core::update::UpdateManifest {
    let en = "- **Themes.** The bar follows the Windows theme; choose `Midnight` in Settings.\n- Faster start.\n";
    let uk = "- **Теми.** Бар змінює тему разом із Windows; оберіть `Midnight` у налаштуваннях.\n- Швидший запуск.\n";
    let (en, uk) = if long {
        let part = |n: usize, new: &str, notes: &str| format!("## {new} {n}\n\n{notes}\n");
        ((1..6).map(|n| part(n, "New", en)).collect(), (1..6).map(|n| part(n, "Нове", uk)).collect())
    } else {
        (en.to_string(), uk.to_string())
    };
    echo_core::update::UpdateManifest {
        version: "9.9.0".into(),
        size_bytes: 24_536_678,
        notes: en,
        notes_uk: Some(uk),
        ..Default::default()
    }
}

/// Puts the update thread's state where a picture or a test wants it.
pub(super) fn sample_update(kind: &str) -> Result<(), String> {
    use super::updater;
    use echo_core::update::{flow::Step, UpdateError};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut desk = updater::sample(sample_release(kind == "long"), now);
    match kind {
        "short" | "long" => {}
        "newest" => desk.answered(true, now, &Ok(None)),
        "checking" => desk.asked(),
        "offline" => {
            desk.answered(true, now, &Ok(None));
            desk.asked();
            desk.answered(true, now, &Err(UpdateError::Http(String::new())));
        }
        "downloading" | "verifying" | "waiting" | "failed" => {
            desk.install();
            match kind {
                "downloading" => _ = desk.step(Step::Downloading(42), false),
                "verifying" => _ = desk.step(Step::Verifying, false),
                "waiting" => _ = desk.step(Step::Ready, true),
                _ => desk.installed(&Err(UpdateError::Http(String::new()))),
            }
        }
        _ => return Err(format!("unknown update state '{kind}'")),
    }
    updater::with(|d| *d = desk);
    Ok(())
}

/// `--render clipboard-choice` (the offer) and `clipboard-choice-kept`.
pub fn render_clipboard(path: &Path, theme: &Theme, scale: f32, kept: bool) -> Result<(), String> {
    let theme = if theme.kind == echo_ui::ThemeKind::Light { "light" } else { "dark" };
    let mut page = ChoicePage::new(Settings {
        clipboard_history_enabled: kept,
        follow_windows_theme: false,
        theme: theme.into(),
        ..Settings::default()
    });
    // The first picture measures the text.
    png(&mut page, scale)?;
    std::fs::write(path, png(&mut page, scale)?).map_err(|e| e.to_string())
}

/// `--render settings|settings-widgets|wizard out.png [section=ai|step=options] [light|midnight] [uk] [search=text] [scale=1.5] [models=missing]`
/// `claude-limits=on|waiting|failed`: the row of Claude's limits;
/// `update=short|long|newest|checking|offline|downloading|verifying|waiting|failed`: the state in About;
/// and, for the subscription cards, `card=chatgpt|claude_code` (wizard: `provider=...`) with `signed-in`
/// (`just-enabled`: the explanation after the first sign-in).
/// Wizard: `state=failed` (install), `state=trial` (a copy that is not installed), `state=no-speech`.
pub fn render(view: &str, path: &Path, options: &[String]) -> Result<(), String> {
    let mut scale = 1.0f32;
    let mut settings = Settings {
        follow_windows_theme: false,
        shell_mode: "assistant_bar".into(),
        crypto_coin: "ETH".into(),
        stt_engine: "whisper-turbo".into(),
        ..Settings::default()
    };
    let is_settings = view == "settings" || view.starts_with("settings-");
    let (section_id, mut adv) = match view.strip_prefix("settings-") {
        Some(rest) => match rest.strip_suffix("-adv") {
            Some(s) => (Some(s), true),
            None => (Some(rest), false),
        },
        None => (None, false),
    };
    let (section_id, runtime_missing) = match section_id {
        Some("voice-runtime") => (Some("voice"), true),
        other => (other, false),
    };
    let initial_section = match section_id {
        Some(id) => Section::from_id(id).ok_or_else(|| format!("unknown settings section '{id}'"))?,
        None => Section::General,
    };
    let (mut section, mut step, mut scroll) = (initial_section, Step::Language, 0.0f32);
    let (mut models, mut update, mut limits) = ("", "", "");
    let (mut card, mut signed_in, mut just_enabled, mut state) = (None::<String>, false, false, "");
    let (mut player, mut player_picker) = ("", "");
    for option in options {
        let (key, value) = option.split_once('=').unwrap_or((option, ""));
        match key {
            "light" | "midnight" => settings.theme = key.into(),
            "card" if is_settings && matches!(value, "chatgpt" | "claude_code" | "ollama") => card = Some(value.into()),
            "state" if view == "wizard" && matches!(value, "failed" | "trial" | "no-speech") => state = value,
            "provider" if view == "wizard" && echo_core::settings_form::PROVIDERS.iter().any(|p| p.0 == value) => {
                settings.ai_provider = value.into();
            }
            "signed-in" => signed_in = true,
            "just-enabled" => (signed_in, just_enabled) = (true, true),
            "update" if is_settings => update = value,
            "claude-limits" if is_settings => limits = value,
            "player" if is_settings && matches!(value, "unset" | "echo" | "nothing" | "spotify") => player = value,
            "player-picker" if is_settings && matches!(value, "" | "list" | "other") => {
                player_picker = if value.is_empty() { "list" } else { value };
            }
            // What an exhausted limit looks like on the cards.
            "limit" if is_settings => {
                echo_brain::limits::set("gemini", Some(std::time::Duration::from_secs(42)));
                echo_brain::limits::set("chatgpt", Some(std::time::Duration::from_secs(5 * 3600)));
                echo_brain::limits::set("claude", None);
            }
            "marks" if is_settings => super::feature_marks::preview("1.0.0"),
            "uk" => settings.language = "uk".into(),
            "clipboard" if is_settings => settings.clipboard_history_enabled = true,
            "adv" if is_settings => adv = true,
            "models" if is_settings && matches!(value, "missing" | "downloading" | "failed") => models = value,
            "section" if is_settings => section = Section::from_id(value).ok_or("unknown section")?,
            "scroll" if is_settings => {
                scroll = value.parse().map_err(|_| "invalid scroll offset")?;
            }
            "step" if view == "wizard" => {
                step = Step::ALL.into_iter().find(|s| s.id() == value).ok_or("unknown step")?;
            }
            "scale" => {
                scale = value.parse().map_err(|_| "invalid render scale")?;
                if !scale.is_finite() || !(0.5..=4.0).contains(&scale) {
                    return Err("render scale must be between 0.5 and 4".into());
                }
            }
            _ => return Err(format!("unknown render option '{option}'")),
        }
    }
    services::apply_language(&settings.language);
    if !update.is_empty() {
        sample_update(update)?;
    }
    let bytes = if is_settings {
        let context = Context {
            microphones: vec![("sample".into(), "Microphone Array".into())],
            stt_ready: true,
            has_nvidia_gpu: true,
            stt_installed: [true, true],
            piper_ready: true,
            downloaded_voices: vec!["en_US-kristin-medium".into()],
            local_model_ready: true,
            voice_dir_display: r"C:\Users\echo\AppData\Local\EchoAide\voice".into(),
            storage: StorageSummary {
                models_bin_bytes: 5_315_022_080,
                recordings_bytes: 0,
                chats_settings_bytes: 31_539,
                unused_stt: Vec::new(),
            },
            ides: Vec::new(),
        };
        let mut page = SettingsPage::new(settings, None, Box::new(SampleSecrets), Box::new(NoAutostart), context);
        page.section = section;
        page.set_advanced(adv);
        page.set_runtime_forced(runtime_missing);
        page.scroll = scroll;
        page.saved = true;
        if !models.is_empty() {
            sample_downloads(&mut page, models);
        }
        page.expanded_provider = card;
        page.claude_limits.connected = matches!(limits, "on" | "waiting");
        page.claude_limits.waiting = limits == "waiting";
        if limits == "failed" {
            page.claude_limits.problem =
                echo_core::i18n::tr("Claude Code's settings.json could not be read, so nothing was changed.");
        }
        page.poll_limits();
        if signed_in {
            page.set_chatgpt(sample_auth());
            page.chatgpt_status.just_enabled = just_enabled;
            page.set_claude_cli_status(ClaudeCliUi::Ready);
        }
        match player {
            "echo" => page.settings.hub_player = echo_core::hub::PlayerChoice::Echo,
            "nothing" => page.settings.hub_player = echo_core::hub::PlayerChoice::Nothing,
            "spotify" => {
                page.settings.hub_player = echo_core::hub::PlayerChoice::App(echo_core::music_player::Player {
                    name: "Spotify".into(),
                    target: r"C:\Apps\Spotify.lnk".into(),
                    ..Default::default()
                });
            }
            _ => {}
        }
        if player == "spotify" || !player_picker.is_empty() {
            page.sample_player_picker(!player_picker.is_empty(), player_picker == "other");
        }
        let theme = services::theme_of(&page.settings);
        return super::render::render_chat_settings(path, &theme, scale, page);
    } else {
        echo_core::clip::intro::begin(&mut settings);
        let mut page = WizardPage::new(settings, None, Box::new(SampleSecrets), true);
        page.flow.step = step;
        if signed_in {
            page.set_chatgpt(sample_auth());
            page.chatgpt_status.just_enabled = just_enabled;
            page.set_claude_cli_status(ClaudeCliUi::Ready);
        }
        if state != "trial" {
            page.set_installer(Arc::new(SampleInstaller(step == Step::Done)));
        }
        if state == "no-speech" {
            page.flow.engine = None;
        }
        if state == "failed" && step == Step::Options {
            page.install_done(Err("Access is denied. (os error 5)".into()));
        }
        // The first picture measures the step.
        png(&mut page, scale)?;
        png(&mut page, scale)?
    };
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
