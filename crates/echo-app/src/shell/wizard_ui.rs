//! The first-run wizard window: language, AI provider, files and launch. The speech model is
//! downloaded afterwards, in the background.
//! It looks like the wizard of Echo 0.50: one centred column that is as tall as its step.

use std::path::PathBuf;
use std::sync::{mpsc::Receiver, Arc};

use super::host::Page;
use super::lucide::{self, Icon};
use super::services;
use super::settings_look::{hex, style, wrap_lines};
use super::settings_ui::Effect;
use super::subscriptions::{self, claude_chip, claude_note, plan_news, plan_ready, signed_in_as, ClaudeCliUi};
use echo_brain::{
    http::CancelToken,
    key_check::{self, CheckError, Target},
    providers::{
        anthropic::ANTHROPIC_URL,
        chatgpt::{ChatGptAuth, ChatGptStatus},
        gemini::GEMINI_URL,
    },
};
use echo_core::{
    i18n::{tr, tr_args},
    settings::{SecretStore, Settings},
    settings_form::{
        self as form, format_bytes_auto, needs_key, openai_preset_id, Context, Id, DEEPSEEK_URL, OPENAI_URL,
    },
    settings_store,
    setup_flow::{Flow, Step},
    textbox::TextBox,
};
use echo_ui::{
    ButtonKind, Color, Rect, Response, Role, Shadow, Spec, TextAlign, TextOpts, TextStyle, Theme, ThemeKind, Ui,
};
use echo_voice::stt::choice::{cli_archive, stt_models};

const WIDTH: f32 = 576.0;
const PAD: f32 = 20.0;
/// Room above the logo for its glow.
const TOP: f32 = 36.0;
/// The close button, and the strip that stays clear for it when the step scrolls.
const CLOSE: Rect = Rect::new(WIDTH - 36.0, 8.0, 28.0, 28.0);
const STRIP: f32 = 44.0;
/// Before the first picture is measured.
const FIRST_HEIGHT: f32 = 400.0;
/// Inner margin of a card and the space between cards.
const CARD_PAD: f32 = 14.0;
const GAP: f32 = 10.0;
const BUTTON_H: f32 = 36.0;
/// Blue to indigo, the same in every theme like in Echo 0.50.
const BRAND: [u32; 2] = [0x2563eb, 0x4f46e5];
const TITLE: TextStyle = style(20.0, 700);

/// Puts the running program into Windows. Behind a trait: tests and renders have no Windows to change.
pub trait Installer: Send + Sync {
    /// What the "start with Windows" box shows first.
    fn autostart(&self) -> bool;
    /// `Some`: the copy to go on from. Takes a second or two, so it runs on a worker.
    fn install(&self, autostart: bool) -> Result<Option<PathBuf>, String>;
    /// What [`Self::install`] returned earlier in this run.
    fn installed(&self) -> Option<PathBuf>;
    /// The user goes on without installing.
    fn stay(&self, autostart: bool);
}

type Installed = Result<Option<PathBuf>, String>;

/// An online check in flight; dropping it cancels the request.
struct Pending {
    rx: Receiver<Result<(), CheckError>>,
    /// The key and address it was started with.
    typed: (String, String),
    cancel: CancelToken,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn check_message(error: CheckError) -> String {
    match error {
        CheckError::BadKey => tr("The API key was not accepted").into(),
        CheckError::Status(code) => {
            tr_args("The service returned an error (HTTP {code})", &[("code", &code.to_string())])
        }
        CheckError::Offline => tr("Could not connect. Check the internet connection").into(),
        CheckError::ServerDown => tr("The server is not answering at this address").into(),
        CheckError::NoModels => tr("The server has no downloaded models").into(),
    }
}

pub struct WizardPage {
    pub settings: Settings,
    /// `None` for renders: nothing is written or downloaded.
    dir: Option<PathBuf>,
    secrets: Box<dyn SecretStore>,
    pub flow: Flow,
    nvidia: bool,
    pub key: TextBox,
    endpoint: TextBox,
    stored_key: Option<(String, bool)>,
    chatgpt: Arc<ChatGptAuth>,
    pub(super) chatgpt_status: ChatGptStatus,
    pub(super) claude_cli_status: ClaudeCliUi,
    claude_rx: Option<Receiver<ClaudeCliUi>>,
    notice: String,
    done: bool,
    /// Ask the provider on "Next"; off for renders and tests without a server.
    pub check_online: bool,
    pending: Option<Pending>,
    pub effects: Vec<Effect>,
    /// `None`: this copy is not to be installed (a trial, a developer build, a render).
    installer: Option<Arc<dyn Installer>>,
    installing: Option<Receiver<Installed>>,
    /// The last try failed; the user may go on without it.
    pub install_failed: bool,
    /// Nothing is left to download for the chosen engine.
    speech_here: bool,
    /// The installed copy that takes over when the wizard is done.
    next_exe: Option<PathBuf>,
    folder: TextBox,
    picking: Option<Receiver<Option<PathBuf>>>,
    /// The speech model to come back to when the download box is ticked again.
    engine: String,
    show_key: bool,
    /// Address and model of the picked OpenAI-compatible service.
    service: Option<(&'static str, &'static str)>,
    /// What the last picture needed, and what the screen has room for.
    height: f32,
    max_height: f32,
    scroll: f32,
    /// Where the first control of the step begins.
    header_end: f32,
}

impl WizardPage {
    pub fn new(settings: Settings, dir: Option<PathBuf>, secrets: Box<dyn SecretStore>, nvidia: bool) -> Self {
        let flow = Flow::new(&settings, nvidia);
        let chatgpt = subscriptions::auth_for(dir.as_deref());
        let chatgpt_status = chatgpt.status();
        let mut page = Self {
            settings,
            dir,
            secrets,
            flow,
            nvidia,
            key: TextBox::new(),
            endpoint: TextBox::new(),
            stored_key: None,
            chatgpt,
            chatgpt_status,
            claude_cli_status: ClaudeCliUi::NotChecked,
            claude_rx: None,
            notice: String::new(),
            done: false,
            check_online: false,
            pending: None,
            effects: Vec::new(),
            installer: None,
            installing: None,
            install_failed: false,
            speech_here: false,
            next_exe: None,
            folder: TextBox::new(),
            picking: None,
            engine: String::new(),
            show_key: false,
            service: None,
            height: FIRST_HEIGHT,
            max_height: f32::MAX,
            scroll: 0.0,
            header_end: 0.0,
        };
        page.engine = page.flow.engine.clone().unwrap_or_default();
        page.folder.insert(&page.flow.voice_dir.clone());
        page.fill_endpoint();
        if page.flow.provider == "claude_code" {
            page.refresh_claude_cli();
        }
        page
    }

    pub fn set_installer(&mut self, installer: Arc<dyn Installer>) {
        self.flow.autostart = installer.autostart();
        self.next_exe = installer.installed();
        self.installer = Some(installer);
    }

    /// Setup is complete and another copy of Echo goes on.
    pub fn leaving(&self) -> bool {
        self.flow.step == Step::Done && self.next_exe.is_some()
    }

    /// The copy to start once this one has quit; asked when the window closes.
    pub fn take_next(&mut self) -> Option<PathBuf> {
        if self.leaving() {
            self.next_exe.take()
        } else {
            None
        }
    }

    fn fill_endpoint(&mut self) {
        self.endpoint = TextBox::new();
        let settings = Settings { ai_provider: self.flow.provider.clone(), ..self.settings.clone() };
        self.endpoint.insert(&form::value(Id::Endpoint, &settings));
    }

    fn has_key(&mut self) -> bool {
        let provider = self.flow.provider.clone();
        match &self.stored_key {
            Some((p, stored)) if *p == provider => *stored,
            _ => {
                let stored = matches!(self.secrets.get(&provider), Ok(Some(v)) if !v.is_empty());
                self.stored_key = Some((provider, stored));
                stored
            }
        }
    }

    /// Writes what the steps so far have chosen.
    fn save(&mut self) -> bool {
        let flow = self.flow.clone();
        let endpoint = self.endpoint.text().to_string();
        let service = self.service;
        let apply = |s: &mut Settings| {
            flow.apply(s);
            if let Some((url, model)) = service.filter(|_| flow.provider == "openai") {
                s.openai_base_url = url.into();
                s.openai_model = model.into();
            }
            if matches!(flow.provider.as_str(), "ollama" | "lmstudio") && !endpoint.trim().is_empty() {
                form::set_value(Id::Endpoint, s, &endpoint);
            }
        };
        match &self.dir {
            Some(dir) => match settings_store::update(dir, apply) {
                Ok(saved) => {
                    self.settings = saved;
                    self.effects.push(Effect::Changed);
                    true
                }
                Err(e) => {
                    self.notice = format!("{}: {e}", tr("Could not save"));
                    false
                }
            },
            None => {
                apply(&mut self.settings);
                true
            }
        }
    }

    /// What "Next" has to ask the provider about, if anything.
    fn check_target(&mut self) -> Option<Target> {
        if !self.check_online || self.flow.step != Step::Provider {
            return None;
        }
        let provider = self.flow.provider.clone();
        let endpoint = self.endpoint.text().trim().to_string();
        let mut key = String::new();
        let base = match provider.as_str() {
            "gemini" => GEMINI_URL.to_string(),
            "claude" => ANTHROPIC_URL.to_string(),
            "openai" => self.openai_url(),
            "ollama" if endpoint.is_empty() => self.settings.ollama_endpoint.clone(),
            "lmstudio" if endpoint.is_empty() => self.settings.lmstudio_endpoint.clone(),
            "ollama" | "lmstudio" => endpoint,
            _ => return None,
        };
        if needs_key(&provider) {
            key = self.key.text().trim().to_string();
            if key.is_empty() {
                key = self.secrets.get(&provider).ok().flatten().unwrap_or_default();
            }
            // Nothing to check: the step itself asks for a key.
            if key.is_empty() {
                return None;
            }
        }
        Some(Target { provider, key, base })
    }

    fn openai_url(&self) -> String {
        match self.service {
            Some((url, _)) => url.into(),
            None if self.settings.openai_base_url.trim().is_empty() => OPENAI_URL.into(),
            None => self.settings.openai_base_url.clone(),
        }
    }

    fn typed(&self) -> (String, String) {
        (self.key.text().to_string(), self.endpoint.text().to_string())
    }

    fn next(&mut self) {
        if self.pending.is_some() || self.installing.is_some() {
            return;
        }
        self.notice.clear();
        if self.flow.step == Step::Options {
            return self.install();
        }
        let Some(target) = self.check_target() else { return self.advance() };
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = CancelToken::new();
        let token = cancel.clone();
        let started = std::thread::Builder::new().name("echo-key-check".into()).spawn(move || {
            let _ = tx.send(key_check::check(&target, token));
            echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
        });
        match started {
            Ok(_) => self.pending = Some(Pending { rx, typed: self.typed(), cancel }),
            Err(e) => self.notice = e.to_string(),
        }
    }

    /// "Start setup": Echo goes to its folder, as in Echo 0.50. The copy that goes on downloads the model.
    fn install(&mut self) {
        self.flow.voice_dir = self.folder.text().trim().to_string();
        if !self.flow.voice_dir.is_empty() && !std::path::Path::new(&self.flow.voice_dir).is_absolute() {
            self.notice = tr("Enter the full path of the folder").into();
            return;
        }
        let Some(installer) = self.installer.clone() else { return self.advance() };
        // The choices are kept even if the program is closed now.
        if !self.save() {
            return;
        }
        self.install_failed = false;
        let (tx, rx) = std::sync::mpsc::channel();
        let autostart = self.flow.autostart;
        let started = std::thread::Builder::new().name("echo-install".into()).spawn(move || {
            let _ = tx.send(installer.install(autostart));
            echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
        });
        match started {
            Ok(_) => self.installing = Some(rx),
            Err(e) => self.install_done(Err(e.to_string())),
        }
    }

    pub(super) fn install_done(&mut self, result: Installed) {
        self.installing = None;
        match result {
            Ok(next) => {
                self.next_exe = next;
                self.advance();
            }
            Err(e) => {
                self.install_failed = true;
                self.notice = tr_args(
                    "Echo could not be installed: {err}. It still works from where it is; you can try again.",
                    &[("err", e.trim_end_matches('.'))],
                );
            }
        }
    }

    /// After a failed install: Echo stays where it was started from.
    fn go_on_here(&mut self) {
        if let Some(installer) = &self.installer {
            installer.stay(self.flow.autostart);
        }
        self.notice.clear();
        self.advance();
    }

    /// Takes the answer of the check, if it has come.
    fn checked(&mut self) -> bool {
        let Some(pending) = &self.pending else { return false };
        let result = match pending.rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(CheckError::Offline),
        };
        let same = pending.typed == self.typed();
        self.pending = None;
        // An answer about something that was edited since says nothing.
        if same {
            match result {
                Ok(()) => self.advance(),
                Err(e) => self.notice = check_message(e),
            }
        }
        true
    }

    fn advance(&mut self) {
        let typed = self.key.text().trim().to_string();
        if self.flow.step == Step::Provider && needs_key(&self.flow.provider) && !typed.is_empty() {
            if let Err(e) = self.secrets.set(&self.flow.provider, &typed) {
                self.notice = format!("{}: {e}", tr("Could not save"));
                return;
            }
            self.key = TextBox::new();
            self.show_key = false;
            self.stored_key = None;
        }
        let provider_ready = if needs_key(&self.flow.provider) {
            self.has_key()
        } else if self.flow.provider == "chatgpt" {
            plan_ready(&self.chatgpt_status)
        } else if self.flow.provider == "claude_code" {
            self.claude_cli_status == ClaudeCliUi::Ready
        } else {
            true
        };
        let before = self.flow.clone();
        if let Err(message) = self.flow.next(provider_ready) {
            self.notice = tr(message).into();
            return;
        }
        if !self.save() {
            self.flow = before;
            return;
        }
        if let (Step::Done, Some(dir)) = (self.flow.step, &self.dir) {
            let voice = services::voice_dir(dir, &self.settings);
            self.speech_here = services::stt_ready(&voice, &self.settings.stt_engine);
        }
    }

    fn back(&mut self) {
        self.pending = None;
        self.notice.clear();
        self.install_failed = false;
        self.flow.back();
    }

    pub fn set_chatgpt(&mut self, auth: Arc<ChatGptAuth>) {
        self.chatgpt_status = auth.status();
        self.chatgpt = auth;
    }

    pub fn set_claude_cli_status(&mut self, status: ClaudeCliUi) {
        self.claude_cli_status = status;
    }

    fn refresh_claude_cli(&mut self) {
        if self.dir.is_none() || self.claude_cli_status == ClaudeCliUi::Checking {
            return;
        }
        if let Some(rx) = subscriptions::check_claude() {
            self.claude_cli_status = ClaudeCliUi::Checking;
            self.claude_rx = Some(rx);
        }
    }

    fn start_chatgpt_sign_in(&mut self) {
        if self.dir.is_some() && !self.chatgpt_status.signing_in && subscriptions::sign_in(&self.chatgpt) {
            self.chatgpt_status.signing_in = true;
            self.chatgpt_status.last_error.clear();
        }
    }

    fn sign_out_chatgpt(&mut self) {
        if self.dir.is_some() {
            subscriptions::sign_out(&self.chatgpt);
        }
    }

    fn language_step(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, area: Rect) -> f32 {
        let (x, w) = (area.x + CARD_PAD, area.w - 2.0 * CARD_PAD);
        let hint = Para::new(
            ui,
            tr("You can change it any time in Settings. Commands work in both English and Ukrainian."),
            w - 42.0,
            t.font_tiny,
        );
        let cards = [
            ("en", "EN", "English", tr("English interface and English voice")),
            ("uk", "UK", "Українська", tr("Ukrainian interface and Ukrainian voice")),
        ];
        let card_w = (w - GAP) / 2.0;
        let texts = cards.map(|(.., text)| Para::new(ui, text, card_w - 60.0 - 36.0, t.font_tiny));
        let card_h = 12.0 + 20.0 + texts[0].height().max(texts[1].height()) + 14.0;
        let head_h = (22.0 + hint.height()).max(32.0);
        let card = Rect::new(area.x, area.y, area.w, CARD_PAD + head_h + 14.0 + card_h + CARD_PAD);
        panel(ui, t, card);

        let badge = Rect::new(x, card.y + CARD_PAD, 32.0, 32.0);
        ui.fill(badge, t.radius_md, t.info.with_alpha(0.15));
        ui.stroke(badge, t.radius_md, 1.0, t.info.with_alpha(0.3));
        lucide::draw(ui, Icon::Globe, badge, 16.0, t.info);
        let title = Rect::new(x + 42.0, badge.y, w - 42.0, 20.0);
        said(ui, tr("Choose the interface language"), title, t.font_subtitle, t.text_strong, TextAlign::Start);
        hint.draw(ui, x + 42.0, badge.y + 22.0, t.text_dim, TextAlign::Start);

        let mut picked = None;
        let top = badge.y + head_h + 14.0;
        ui.focus_group("language", |ui| {
            for (i, (id, badge, name, _)) in cards.iter().enumerate() {
                let on = self.flow.language == *id;
                let rect = Rect::new(x + i as f32 * (card_w + GAP), top, card_w, card_h);
                let r = choice(ui, rect, name, on);
                option_box(ui, t, &r, on);
                let tag = Rect::new(rect.x + 12.0, rect.y + 13.0, 34.0, 24.0);
                let (fill, ink) = if on { (hex(BRAND[0]), WHITE) } else { (t.surface, t.text_dim) };
                ui.fill(tag, t.radius_sm, fill);
                centred(ui, badge, tag, style(12.0, 700), ink);
                let text_x = tag.right() + 12.0;
                let title = Rect::new(text_x, rect.y + 11.0, rect.right() - text_x - 36.0, 20.0);
                ui.draw_text(name, title, &t.font_subtitle, t.text_strong, TextOpts::default());
                texts[i].draw(ui, text_x, rect.y + 32.0, t.text_dim, TextAlign::Start);
                if on {
                    let dot = Rect::new(rect.right() - 30.0, rect.y + 10.0, 20.0, 20.0);
                    ui.fill(dot, 10.0, hex(BRAND[0]));
                    lucide::draw(ui, Icon::Check, dot, 12.0, WHITE);
                }
                if r.clicked {
                    picked = Some(*id);
                }
            }
        });
        if let Some(language) = picked {
            self.flow.language = language.into();
            services::apply_language(language);
        }
        card.bottom() + GAP
    }

    fn pick_provider(&mut self, id: String) {
        if id == self.flow.provider {
            return;
        }
        self.flow.provider = id;
        self.pending = None;
        self.key = TextBox::new();
        self.show_key = false;
        self.notice.clear();
        self.fill_endpoint();
        if self.flow.provider == "claude_code" && self.claude_cli_status == ClaudeCliUi::NotChecked {
            self.refresh_claude_cli();
        }
    }

    fn provider_step(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, area: Rect) -> f32 {
        const CELL_H: f32 = 30.0;
        const CELL_GAP: f32 = 6.0;
        let choices = form::choices(Id::Provider, &self.settings, &Context::default());
        let rows = choices.len().div_ceil(4) as f32;
        let (x, w) = (area.x + CARD_PAD, area.w - 2.0 * CARD_PAD);
        let grid_y = area.y + CARD_PAD + 26.0;
        let line_y = grid_y + rows * (CELL_H + CELL_GAP) + 5.0;
        let body = Rect::new(x, line_y + 11.0, w, self.provider_body_height(t));
        let card = Rect::new(area.x, area.y, area.w, body.bottom() + CARD_PAD - area.y);
        panel(ui, t, card);

        let head = Rect::new(x, area.y + CARD_PAD - 2.0, w, 18.0);
        heading(ui, t, Icon::Cpu, tr("AI Model"), head, t.info);
        let hint = tr("Can be changed any time in Settings");
        said(ui, hint, head, t.font_tiny, t.text_dim, TextAlign::End);
        let cell_w = (w - 3.0 * CELL_GAP) / 4.0;
        let mut picked = None;
        ui.focus_group("provider", |ui| {
            for (i, (id, name)) in choices.iter().enumerate() {
                let rect = Rect::new(
                    x + (i % 4) as f32 * (cell_w + CELL_GAP),
                    grid_y + (i / 4) as f32 * (CELL_H + CELL_GAP),
                    cell_w,
                    CELL_H,
                );
                if pill(ui, t, rect, name, *id == self.flow.provider) {
                    picked = Some(id.clone());
                }
            }
        });
        if let Some(id) = picked {
            self.pick_provider(id);
        }
        ui.fill(Rect::new(x, line_y, w, 1.0), 0.0, t.line);
        match self.flow.provider.as_str() {
            "chatgpt" => self.chatgpt_body(ui, t, body),
            "claude_code" => self.claude_code_body(ui, t, body),
            "ollama" | "lmstudio" => {
                let label = Rect::new(body.x, body.y, body.w, 16.0);
                said(ui, tr("Endpoint"), label, t.font_label, t.text_dim, TextAlign::Start);
                let field = Rect::new(body.x, body.y + 22.0, body.w, t.control_h);
                if ui.text_field_at(field, tr("Endpoint"), &mut self.endpoint, "").submitted {
                    self.next();
                }
                self.body_note(ui, t, body, tr("The server must already be running"));
            }
            "local" => {
                let rect = Rect { h: 18.0, ..body };
                said(ui, tr("A small model that runs on this PC"), rect, t.font_caption, t.text_dim, TextAlign::Start);
            }
            _ => self.key_body(ui, t, body),
        }
        card.bottom() + GAP
    }

    fn provider_body_height(&self, t: &Theme) -> f32 {
        let note = 22.0 + t.control_h + 8.0 + 16.0;
        match self.flow.provider.as_str() {
            "local" => 18.0,
            "openai" => note + 38.0,
            "chatgpt" if !self.chatgpt_status.last_error.is_empty() => note + 22.0,
            // Its note takes two lines.
            "claude_code" => note + 16.0,
            _ => note,
        }
    }

    /// The caption on the last line of a provider's part of the card.
    fn body_note(&self, ui: &mut Ui<'_, ()>, t: &Theme, body: Rect, text: &str) {
        let rect = Rect::new(body.x, body.bottom() - 16.0, body.w, 16.0);
        said(ui, text, rect, t.font_tiny, t.text_dim, TextAlign::Start);
    }

    fn key_body(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, body: Rect) {
        let openai = self.flow.provider == "openai";
        let url = self.openai_url();
        let preset = if openai { openai_preset_id(&url) } else { "" };
        let (name, sample, keys) = match (self.flow.provider.as_str(), preset) {
            ("gemini", _) => ("Gemini", "AIzaSy...", "https://aistudio.google.com/app/apikey"),
            ("claude", _) => ("Claude", "sk-ant-...", "https://console.anthropic.com/settings/keys"),
            (_, "openai") => ("OpenAI", "sk-...", "https://platform.openai.com/api-keys"),
            (_, "deepseek") => ("DeepSeek", "sk-...", "https://platform.deepseek.com/api_keys"),
            _ => ("", "", ""),
        };
        let mut top = body.y;
        if openai {
            let half = (body.w - 6.0) / 2.0;
            ui.focus_group("service", |ui| {
                let services = [
                    ("openai", "OpenAI", (OPENAI_URL, "gpt-4o-mini")),
                    ("deepseek", "DeepSeek", (DEEPSEEK_URL, "deepseek-chat")),
                ];
                for (i, (id, name, service)) in services.into_iter().enumerate() {
                    let rect = Rect::new(body.x + i as f32 * (half + 6.0), top, half, 28.0);
                    if pill(ui, t, rect, name, preset == id) && preset != id {
                        self.service = Some(service);
                        self.pending = None;
                        self.notice.clear();
                    }
                }
            });
            top += 38.0;
        }
        let label =
            if name.is_empty() { tr("API key").to_string() } else { tr_args("{name} API key", &[("name", name)]) };
        let head = Rect::new(body.x, top, body.w, 16.0);
        lucide::draw(ui, Icon::Key, Rect::new(head.x, head.y + 2.0, 12.0, 12.0), 12.0, t.warn);
        said(
            ui,
            &label,
            Rect { x: head.x + 18.0, w: head.w - 170.0, ..head },
            t.font_label,
            t.text_dim,
            TextAlign::Start,
        );
        if !keys.is_empty() {
            let text = if self.flow.provider == "gemini" { tr("Get a free key") } else { tr("Get API key") };
            if link(ui, t, head, text) && self.dir.is_some() && !echo_platform::quiet::quiet() {
                echo_platform::system_widgets::launch(keys);
            }
        }
        let stored = self.has_key();
        let placeholder = if stored { tr("Saved — type to replace") } else { sample };
        let field = Rect::new(body.x, top + 22.0, body.w - t.control_h - 6.0, t.control_h);
        let typed = if self.show_key {
            ui.text_field_at(field, &label, &mut self.key, placeholder)
        } else {
            ui.secret_field_at(field, &label, &mut self.key, placeholder)
        };
        if typed.submitted {
            self.next();
        }
        let (eye, name) = if self.show_key { (Icon::EyeOff, tr("Hide key")) } else { (Icon::Eye, tr("Show key")) };
        let rect = Rect::new(field.right() + 6.0, field.y, t.control_h, t.control_h);
        let r = secondary(ui, t, rect, name);
        lucide::draw(ui, eye, rect, 14.0, t.text_dim);
        self.show_key ^= r.clicked;
        self.body_note(ui, t, body, tr("Kept in Windows Credential Manager"));
    }

    fn chatgpt_body(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, body: Rect) {
        let st = self.chatgpt_status.clone();
        let line = Rect::new(body.x, body.y, body.w, 18.0);
        let btn = |x: f32, w: f32| Rect::new(x, body.y + 24.0, w, t.control_h);
        let mut note = tr("Subscription-based, no key needed");
        if st.signing_in {
            said(ui, tr("Complete sign-in in your browser…"), line, t.font_body, t.text_dim, TextAlign::Start);
            if ui.button_at(btn(body.x, 120.0), tr("Cancel"), ()).clicked {
                self.chatgpt.cancel_sign_in();
            }
        } else if plan_news(&st, &self.settings) {
            said(ui, tr("You're using your ChatGPT plan"), line, t.font_strong, t.text_strong, TextAlign::Start);
            note = tr("Requests go to your ChatGPT plan. Echo charges no separate fee.");
            if ui.button_kind_at(btn(body.x, 120.0), tr("Got it"), ButtonKind::Primary, ()).clicked {
                self.keep(|s| s.chatgpt_plan_seen = true);
            }
        } else if plan_ready(&st) {
            said(ui, &signed_in_as(&st.email), line, t.font_strong, t.ok, TextAlign::Start);
            note = tr("Questions to the AI use your ChatGPT plan");
            if ui.button_at(btn(body.x, 120.0), tr("Sign out"), ()).clicked {
                self.sign_out_chatgpt();
            }
        } else if st.signed_in && !st.plan_enabled {
            said(ui, tr("Plan usage is not enabled."), line, t.font_body, t.danger, TextAlign::Start);
            if ui.button_kind_at(btn(body.x, 220.0), tr("Enable plan usage"), ButtonKind::Primary, ()).clicked {
                self.start_chatgpt_sign_in();
            }
            if ui.button_at(btn(body.x + 228.0, 110.0), tr("Sign out"), ()).clicked {
                self.sign_out_chatgpt();
            }
        } else {
            said(ui, tr("Not signed in"), line, t.font_body, t.text_dim, TextAlign::Start);
            if ui.button_kind_at(btn(body.x, 220.0), tr("Continue with ChatGPT"), ButtonKind::Primary, ()).clicked {
                self.start_chatgpt_sign_in();
            }
        }
        let note_y = body.y + 24.0 + t.control_h + 6.0;
        said(ui, note, Rect::new(body.x, note_y, body.w, 16.0), t.font_tiny, t.text_dim, TextAlign::Start);
        if !st.last_error.is_empty() {
            let rect = Rect::new(body.x, body.bottom() - 16.0, body.w, 16.0);
            said(ui, &st.last_error, rect, t.font_tiny, t.danger, TextAlign::Start);
        }
    }

    fn claude_code_body(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, body: Rect) {
        let (_, state, ready) = claude_chip(&self.claude_cli_status);
        let line = Rect::new(body.x, body.y, body.w, 18.0);
        let ink = if ready { t.ok } else { t.text_dim };
        said(ui, state, line, if ready { t.font_strong } else { t.font_body }, ink, TextAlign::Start);
        let btn = Rect::new(body.x, body.y + 24.0, 120.0, t.control_h);
        ui.disabled(self.claude_cli_status == ClaudeCliUi::Checking, |ui| {
            if ui.button_at(btn, tr("Check"), ()).clicked {
                self.refresh_claude_cli();
            }
        });
        let note = Para::new(ui, claude_note(), body.w, t.font_tiny);
        note.draw(ui, body.x, body.y + 24.0 + t.control_h + 8.0, t.text_dim, TextAlign::Start);
    }

    fn pick_folder(&mut self) {
        if self.dir.is_none() || self.picking.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new().name("echo-model-folder".into()).spawn(move || {
            let _ = tx.send(echo_platform::save_dialog::pick_folder());
            echo_platform::uiloop::post(echo_platform::uiloop::Event::WorkerReady);
        });
        if started.is_ok() {
            self.picking = Some(rx);
        }
    }

    /// At once, not with the last step: off stays off even if the window is closed here.
    fn set_clipboard(&mut self, on: bool) {
        self.keep(|s| s.clipboard_history_enabled = on);
    }

    fn keep(&mut self, apply: impl FnOnce(&mut Settings)) {
        match &self.dir {
            Some(dir) => match settings_store::update(dir, apply) {
                Ok(saved) => {
                    self.settings = saved;
                    self.effects.push(Effect::Changed);
                }
                Err(e) => self.notice = format!("{}: {e}", tr("Could not save")),
            },
            None => apply(&mut self.settings),
        }
    }

    fn options_step(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, area: Rect) -> f32 {
        let (x, w) = (area.x + CARD_PAD, area.w - 2.0 * CARD_PAD);
        let mut y = area.y;

        let hint =
            Para::new(ui, tr("Where to keep large files. Settings and chats stay in the Echo folder."), w, t.font_tiny);
        let card = Rect::new(area.x, y, area.w, 10.0 + 20.0 + hint.height() + 8.0 + t.control_h + 12.0);
        panel(ui, t, card);
        heading(ui, t, Icon::Folder, tr("Folder for models and components"), Rect::new(x, y + 10.0, w, 18.0), t.info);
        hint.draw(ui, x, y + 30.0, t.text_dim, TextAlign::Start);
        let browse = tr("Browse…");
        let bw = ui.measure(browse, &t.font_label).x.ceil() + 28.0;
        let field = Rect::new(x, y + 38.0 + hint.height(), w - bw - 8.0, t.control_h);
        let default = match &self.dir {
            Some(dir) => dir.join("voice").to_string_lossy().into_owned(),
            None => r"C:\Users\echo\AppData\Local\EchoAide\voice".into(),
        };
        let mono = TextStyle { mono: true, ..t.font_caption };
        ui.with_field_font(mono, |ui| {
            ui.text_field_at(field, tr("Folder for models and components"), &mut self.folder, &default);
        });
        if ui.button_at(Rect::new(field.right() + 8.0, field.y, bw, t.control_h), browse, ()).clicked {
            self.pick_folder();
        }
        y = card.bottom() + GAP;

        let on = self.flow.engine.is_some();
        let text = if on {
            tr("Only the chosen model is downloaded. The voice that reads answers aloud is added in Settings.")
        } else {
            tr("Voice input stays off until a model is downloaded. It can be done later in Settings.")
        };
        let hint = Para::new(ui, text, w - 26.0, t.font_tiny);
        let card = Rect::new(area.x, y, area.w, 10.0 + 20.0 + hint.height() + 11.0);
        if check_card(ui, t, card, tr("Download speech recognition"), Some(Icon::Volume), on) {
            self.flow.engine = (!on).then(|| self.engine.clone());
        }
        hint.draw(ui, x + 26.0, y + 30.0, t.text_dim, TextAlign::Start);
        y = card.bottom() + GAP;

        if self.flow.engine.is_some() {
            y = self.speech_models(ui, t, Rect { y, ..area }) + GAP;
        }

        let hint = Para::new(ui, &super::clip::choice::about(&self.settings), w - 26.0, t.font_tiny);
        let card = Rect::new(area.x, y, area.w, 10.0 + 20.0 + hint.height() + 11.0);
        let on = self.settings.clipboard_history_enabled;
        if check_card(ui, t, card, tr("Clipboard history"), Some(Icon::Clipboard), on) {
            self.set_clipboard(!on);
        }
        hint.draw(ui, x + 26.0, y + 30.0, t.text_dim, TextAlign::Start);
        y = card.bottom() + GAP;

        if self.installer.is_some() {
            let card = Rect::new(area.x, y, area.w, 38.0);
            if check_card(ui, t, card, tr("Start Echo with Windows"), None, self.flow.autostart) {
                self.flow.autostart ^= true;
            }
            y = card.bottom() + GAP;
        } else {
            let text =
                tr("This copy will not be installed: it is a trial, a developer build or has its own data folder.");
            let note = Para::new(ui, text, w, t.font_tiny);
            note.draw(ui, x, y, t.text_dim, TextAlign::Start);
            y += note.height() + GAP;
        }
        y
    }

    fn speech_models(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, area: Rect) -> f32 {
        const ROW_H: f32 = 40.0;
        let (x, w) = (area.x + CARD_PAD, area.w - 2.0 * CARD_PAD);
        let recommended = if self.nvidia { "whisper-turbo" } else { "parakeet" };
        let slow = !self.nvidia && self.engine == "whisper-turbo";
        let models = stt_models();
        let warning = slow.then(|| {
            let text = tr("Without an NVIDIA GPU, recognition will be very slow (tens of seconds)");
            Para::new(ui, text, w, t.font_tiny)
        });
        let below = warning.as_ref().map_or(0.0, |p| p.height() + 4.0);
        let card = Rect::new(area.x, area.y, area.w, 10.0 + 24.0 + models.len() as f32 * ROW_H + below + 6.0);
        panel(ui, t, card);
        let head = Rect::new(x, area.y + 10.0, w, 18.0);
        said(ui, tr("Speech recognition model"), head, t.font_strong, t.text, TextAlign::Start);
        let mut picked = None;
        ui.focus_group("speech model", |ui| {
            for (i, m) in models.iter().enumerate() {
                let rect = Rect::new(x - 6.0, area.y + 34.0 + i as f32 * ROW_H, w + 12.0, ROW_H - 2.0);
                let on = self.engine == m.id;
                let size = format_bytes_auto(m.bytes + cli_archive(m.kind, self.nvidia).bytes);
                let name = format!("{} — {size}", tr(m.name));
                let r = choice(ui, rect, &name, on);
                if r.hovered {
                    ui.fill(rect, t.radius_sm, t.fill);
                }
                let dot = Rect::new(x, rect.y + 4.0, 14.0, 14.0);
                if on {
                    ui.fill(dot, 7.0, hex(BRAND[0]));
                    ui.fill(dot.inflate(-4.0), 3.0, WHITE);
                } else {
                    ui.stroke(dot, 7.0, 1.0, t.text_faint);
                }
                let line = Rect::new(x + 24.0, rect.y + 2.0, w - 24.0, 18.0);
                ui.draw_text(&name, line, &t.font_label, t.text, TextOpts::default());
                let mut at = Rect::new(line.x, line.bottom() - 1.0, line.w, 16.0);
                if m.id == recommended {
                    let text = tr("Recommended for your PC");
                    said(ui, text, at, t.font_tiny, t.ok, TextAlign::Start);
                    let used = ui.measure(&format!("{text}  "), &t.font_tiny).x.ceil() + 4.0;
                    at = Rect::new(at.x + used, at.y, at.w - used, at.h);
                }
                said(ui, tr(m.hint), at, t.font_tiny, t.text_dim, TextAlign::Start);
                ring(ui, t, &r, t.radius_sm);
                if r.clicked {
                    picked = Some(m.id.to_string());
                }
            }
        });
        if let Some(p) = warning {
            p.draw(ui, x, card.bottom() - 6.0 - below, t.warn, TextAlign::Start);
        }
        if let Some(engine) = picked {
            self.engine = engine.clone();
            self.flow.engine = Some(engine);
        }
        card.bottom()
    }

    fn done_step(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, area: Rect) -> f32 {
        let box_ = Rect::new(area.x + area.w / 2.0 - 32.0, area.y + 10.0, 64.0, 64.0);
        ui.shadow(box_, 16.0, &Shadow { dy: 4.0, blur: 24.0, color: t.ok.with_alpha(0.1) });
        ui.fill(box_, 16.0, base(t));
        ui.fill(box_, 16.0, t.ok.with_alpha(0.2));
        ui.stroke(box_, 16.0, 1.0, t.ok.with_alpha(0.4));
        lucide::draw(ui, Icon::Check, box_, 32.0, t.ok);
        let title = Rect::new(area.x, box_.bottom() + 14.0, area.w, 26.0);
        said(ui, tr("All set!"), title, t.font_headline, t.text_strong, TextAlign::Center);
        let key = tr_args("Press {key} to type to Echo.", &[("key", &self.settings.text_hotkey)]);
        let place = if self.next_exe.is_some() {
            tr("Echo is installed and will now start from its own folder. The file you downloaded is no longer needed.")
        } else if self.install_failed {
            tr("Echo is not installed: it goes on working from the file you started.")
        } else {
            tr("Settings can be changed at any time")
        };
        let mut y = title.bottom() + 10.0;
        let mut lines = vec![key.as_str()];
        if self.flow.engine.is_some() && !self.speech_here {
            lines.push(tr("The speech model downloads in the background: the microphone works when it is ready. The progress is in Settings > Voice."));
        }
        lines.push(place);
        for text in lines {
            let p = Para::new(ui, text, area.w - 40.0, t.font_caption);
            p.draw(ui, area.x + 20.0, y, t.text_dim, TextAlign::Center);
            y += p.height() + 8.0;
        }
        y + 8.0
    }

    /// The bottom row; returns where it ends.
    fn buttons(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, area: Rect) -> f32 {
        let step = self.flow.step;
        let row = Rect { h: BUTTON_H, ..area };
        let busy = self.pending.is_some() || self.installing.is_some();
        let mut main = row;
        if matches!(step, Step::Provider | Step::Options) {
            let text = tr("Back");
            let w = ui.measure(text, &t.font_label).x.ceil() + 54.0;
            // The program is being copied: there is no way back from that.
            ui.disabled(self.installing.is_some(), |ui| {
                if button(ui, t, Rect { w, ..row }, text, Some(Icon::ArrowLeft)) {
                    self.back();
                }
            });
            main = Rect::new(row.x + w + GAP, row.y, row.w - w - GAP, row.h);
        }
        match step {
            Step::Done => {
                let text = if self.next_exe.is_some() { tr("Start Echo") } else { tr("Finish") };
                self.done |= wide(ui, t, main, text, true);
            }
            _ => {
                let text = match step {
                    Step::Language => tr("Continue"),
                    _ if self.pending.is_some() => tr("Checking…"),
                    _ if self.installing.is_some() => tr("Installing…"),
                    Step::Options if self.install_failed => tr("Try again"),
                    Step::Options => tr("Start setup"),
                    _ => tr("Next"),
                };
                ui.disabled(busy, |ui| {
                    if wide(ui, t, main, text, !busy) {
                        self.next();
                    }
                });
                if step == Step::Options && self.install_failed {
                    let below = Rect { y: row.bottom() + 8.0, ..row };
                    if button(ui, t, below, tr("Go on without installing"), None) {
                        self.go_on_here();
                    }
                    return below.bottom();
                }
            }
        }
        row.bottom()
    }
}

impl WizardPage {
    /// Everything but the close button, moved up by the scroll offset.
    fn content(&mut self, ui: &mut Ui<'_, ()>, t: &Theme, h: f32) {
        let step = self.flow.step;
        let mut y = header(ui, t, TOP - self.scroll);
        self.header_end = y;
        let area = Rect::new(PAD, y, WIDTH - 2.0 * PAD, 0.0);
        y = match step {
            Step::Language => self.language_step(ui, t, area),
            Step::Provider => {
                let area = Rect { y: chips(ui, t, y, 0), ..area };
                self.provider_step(ui, t, area)
            }
            Step::Options => {
                let area = Rect { y: chips(ui, t, y, 1), ..area };
                self.options_step(ui, t, area)
            }
            Step::Done => self.done_step(ui, t, area),
        };
        if !self.notice.is_empty() {
            y += notice(ui, t, &self.notice, Rect { y, ..area }) + GAP;
        }
        y = self.buttons(ui, t, Rect { y: y + 2.0, ..area });
        self.height = (y + self.scroll + PAD).ceil();
        if self.height > h + 0.5 {
            // The screen is too low for the whole step.
            let thumb = h * h / self.height;
            let at = (h - thumb) * (self.scroll / (self.height - h)).min(1.0);
            ui.fill(Rect::new(WIDTH - 6.0, at + 2.0, 4.0, thumb - 4.0), 2.0, t.text_faint);
        }
        if self.flow.step != step {
            self.scroll = 0.0;
        }
    }
}

impl Page for WizardPage {
    fn title(&self) -> String {
        tr("Echo setup").into()
    }

    fn size(&self) -> (f32, f32) {
        (WIDTH, self.height.min(self.max_height))
    }

    fn set_max_height(&mut self, height: f32) {
        self.max_height = height;
    }

    fn reveal(&mut self, rect: Rect) -> bool {
        if rect == CLOSE {
            return false;
        }
        let (_, h) = self.size();
        let before = self.scroll;
        if rect.y < STRIP {
            self.scroll += rect.y - STRIP;
        } else if rect.bottom() > h - PAD {
            self.scroll += rect.bottom() - (h - PAD);
        }
        self.scroll = self.scroll.clamp(0.0, (self.height - h).max(0.0));
        self.scroll != before
    }

    fn theme(&self) -> Theme {
        services::theme_of(&self.settings)
    }

    fn frameless(&self) -> bool {
        true
    }

    fn drag_zone(&self) -> Rect {
        Rect::new(0.0, 0.0, WIDTH, self.header_end.max(STRIP))
    }

    fn view(&mut self, ui: &mut Ui<'_, ()>) {
        let t = ui.theme().clone();
        ui.set_static_carets(true);
        let (_, h) = self.size();
        self.scroll = (self.scroll + ui.input().wheel.y * 48.0).clamp(0.0, (self.height - h).max(0.0));
        ui.fill(Rect::new(0.0, 0.0, WIDTH, h), 0.0, base(&t));
        let strip = self.scroll.min(STRIP);
        ui.clip(Rect::new(0.0, strip, WIDTH, h - strip), 0.0, |ui| self.content(ui, &t, h));
        self.done |= close_button(ui, &t);
    }

    fn poll(&mut self) -> bool {
        let mut changed = self.checked();
        if let Some(rx) = &self.installing {
            use std::sync::mpsc::TryRecvError;
            let result = match rx.try_recv() {
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(tr("the installer stopped").to_string())),
                Ok(result) => Some(result),
            };
            if let Some(result) = result {
                self.install_done(result);
                changed = true;
            }
        }
        if let Some(rx) = &self.picking {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                picked => {
                    self.picking = None;
                    if let Ok(Some(folder)) = picked {
                        self.folder = TextBox::new();
                        self.folder.insert(&folder.to_string_lossy());
                    }
                    changed = true;
                }
            }
        }
        if let Some(rx) = &self.claude_rx {
            if let Ok(next) = rx.try_recv() {
                self.claude_rx = None;
                self.claude_cli_status = next;
                changed = true;
            }
        }
        let next_chatgpt = self.chatgpt.status();
        if next_chatgpt != self.chatgpt_status {
            self.chatgpt_status = next_chatgpt;
            changed = true;
        }
        changed
    }

    fn wants_close(&self) -> bool {
        self.done
    }

    fn close(&mut self) {
        self.pending = None;
        // A language picked but not confirmed does not stay.
        services::apply_language(&self.settings.language);
    }
}

// ---- parts of the picture ----

const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 1.0);

/// The page itself; cards lie on it a little sunken.
fn base(t: &Theme) -> Color {
    if t.kind == ThemeKind::Light {
        t.bg
    } else {
        t.popup_solid
    }
}

/// Text broken into lines before it is drawn, so that the card behind it can be measured.
struct Para {
    text: String,
    lines: Vec<String>,
    font: TextStyle,
    width: f32,
}

impl Para {
    fn new(ui: &mut Ui<'_, ()>, text: &str, width: f32, font: TextStyle) -> Para {
        Para { text: text.into(), lines: wrap_lines(ui, text, width, &font), font, width }
    }

    fn line_h(&self) -> f32 {
        (self.font.size * 1.45).round()
    }

    fn height(&self) -> f32 {
        self.lines.len() as f32 * self.line_h()
    }

    fn draw(&self, ui: &mut Ui<'_, ()>, x: f32, y: f32, color: Color, align: TextAlign) {
        for (i, line) in self.lines.iter().enumerate() {
            // Wrapping measured to the pixel: a hair more keeps the last letter.
            let rect = Rect::new(x, y + i as f32 * self.line_h(), self.width + 2.0, self.line_h());
            ui.draw_text(line, rect, &self.font, color, TextOpts { align, ellipsis: false });
        }
        let id = ui.make_id(&self.text);
        ui.a11y_text(id, Role::Text, &self.text, Rect::new(x, y, self.width, self.height()));
    }
}

/// One line that a screen reader reads too.
fn said(ui: &mut Ui<'_, ()>, text: &str, rect: Rect, font: TextStyle, color: Color, align: TextAlign) {
    ui.draw_text(text, rect, &font, color, TextOpts { align, ellipsis: true });
    let id = ui.make_id(text);
    ui.a11y_text(id, Role::Text, text, rect);
}

/// The caption of something that has a name of its own.
fn centred(ui: &mut Ui<'_, ()>, text: &str, rect: Rect, font: TextStyle, color: Color) {
    ui.draw_text(text, rect, &font, color, TextOpts { align: TextAlign::Center, ellipsis: true });
}

/// Left to right between two colours, in steps too small to see.
fn gradient(ui: &mut Ui<'_, ()>, rect: Rect, radius: f32, [from, to]: [Color; 2]) {
    const BANDS: usize = 48;
    ui.clip(rect, radius, |ui| {
        let mut left = rect.x;
        for i in 0..BANDS {
            let k = i as f32 / (BANDS - 1) as f32;
            let mix = |a: f32, b: f32| a + (b - a) * k;
            let color = Color::rgba(mix(from.r, to.r), mix(from.g, to.g), mix(from.b, to.b), mix(from.a, to.a));
            let right = ui.snap(rect.x + rect.w * (i + 1) as f32 / BANDS as f32);
            ui.fill(Rect::new(left, rect.y, right - left, rect.h), 0.0, color);
            left = right;
        }
    });
}

/// The logo, the welcome and one line about Echo; returns where the step begins.
fn header(ui: &mut Ui<'_, ()>, t: &Theme, y: f32) -> f32 {
    let badge = Rect::new((WIDTH - 44.0) / 2.0, y, 44.0, 44.0);
    for (dx, color) in [(-5.0, BRAND[0]), (5.0, 0x9333ea)] {
        let glow = Shadow { dy: 0.0, blur: 34.0, color: hex(color).with_alpha(0.25) };
        ui.shadow(Rect { x: badge.x + dx, ..badge }, 22.0, &glow);
    }
    gradient(ui, badge, 12.0, [hex(BRAND[0]), hex(0x6366f1)]);
    ui.stroke(badge, 12.0, 1.0, WHITE.with_alpha(0.2));
    lucide::draw(ui, Icon::Sparkles, badge, 20.0, WHITE);
    let title = Rect::new(PAD, badge.bottom() + 10.0, WIDTH - 2.0 * PAD, 28.0);
    said(ui, tr("Welcome to Echo"), title, TITLE, t.text_strong, TextAlign::Center);
    let line = Rect::new(PAD, title.bottom() + 3.0, title.w, 18.0);
    said(ui, tr("Personal AI assistant for Windows."), line, t.font_caption, t.text_dim, TextAlign::Center);
    line.bottom() + 12.0
}

fn close_button(ui: &mut Ui<'_, ()>, t: &Theme) -> bool {
    let mut spec = Spec::clickable(Role::Button, tr("Close"), ());
    spec.tooltip = Some(tr("Close").into());
    let id = ui.make_id("wizard-close");
    let r = ui.widget(id, CLOSE, spec);
    if r.hovered {
        ui.fill(CLOSE, 8.0, t.fill_hover);
    }
    lucide::draw(ui, Icon::X, CLOSE, 14.0, if r.hovered { t.text_strong } else { t.text_faint });
    ring(ui, t, &r, 8.0);
    r.clicked
}

/// "1 AI Model — 2 Files & launch"; returns where the card begins.
fn chips(ui: &mut Ui<'_, ()>, t: &Theme, y: f32, current: usize) -> f32 {
    const H: f32 = 22.0;
    let names = [tr("AI Model"), tr("Files & launch")];
    let widths = names.map(|name| ui.measure(name, &t.font_label).x.ceil() + 42.0);
    let mut x = (WIDTH - widths[0] - widths[1] - 28.0) / 2.0;
    for (i, name) in names.into_iter().enumerate() {
        let on = i == current;
        let rect = Rect::new(x, y, widths[i], H);
        ui.fill(rect, H / 2.0, if on { t.info.with_alpha(0.2) } else { t.fill_hover });
        if on {
            ui.stroke(rect, H / 2.0, 1.0, t.info.with_alpha(0.3));
        }
        let dot = Rect::new(rect.x + 10.0, rect.y + 3.0, 16.0, 16.0);
        let (fill, ink) = if on { (hex(BRAND[0]), WHITE) } else { (t.surface_hover, t.text) };
        ui.fill(dot, 8.0, fill);
        centred(ui, &(i + 1).to_string(), dot, t.font_badge, ink);
        let ink = if on { t.info } else { t.text_dim };
        said(ui, name, Rect::new(dot.right() + 6.0, rect.y, widths[i] - 36.0, H), t.font_label, ink, TextAlign::Start);
        if i == 0 {
            ui.fill(Rect::new(rect.right() + 8.0, rect.y + H / 2.0, 12.0, 1.0), 0.0, t.divider);
        }
        x = rect.right() + 28.0;
    }
    y + H + 10.0
}

fn panel(ui: &mut Ui<'_, ()>, t: &Theme, rect: Rect) {
    ui.fill(rect, t.radius_lg, t.input_bg);
    ui.stroke(rect, t.radius_lg, 1.0, t.line);
}

/// An icon and the name of a card.
fn heading(ui: &mut Ui<'_, ()>, t: &Theme, icon: Icon, text: &str, rect: Rect, color: Color) {
    lucide::draw(ui, icon, Rect::new(rect.x, rect.y + 2.0, 14.0, 14.0), 14.0, color);
    let text_w = ui.measure(text, &t.font_strong).x.ceil() + 2.0;
    let at = Rect::new(rect.x + 20.0, rect.y, text_w.min(rect.w - 20.0), rect.h);
    said(ui, text, at, t.font_strong, t.text, TextAlign::Start);
}

fn ring(ui: &mut Ui<'_, ()>, t: &Theme, r: &Response, radius: f32) {
    if r.focus_visible {
        ui.stroke(r.rect.inflate(2.0), radius + 2.0, 2.0, t.focus_ring);
    }
}

/// One of several; the caller paints it.
fn choice(ui: &mut Ui<'_, ()>, rect: Rect, name: &str, on: bool) -> Response {
    let id = ui.make_id(name);
    let mut spec = Spec::clickable(Role::Radio, name, ());
    spec.checked = Some(on);
    spec.selected = on;
    ui.widget(id, rect, spec)
}

fn option_box(ui: &mut Ui<'_, ()>, t: &Theme, r: &Response, on: bool) {
    let (fill, line) = match on {
        true => (t.info.with_alpha(0.15), t.info.with_alpha(0.5)),
        false if r.hovered => (base(t), t.border),
        false => (base(t).with_alpha(0.7), t.card_line),
    };
    ui.fill(r.rect, t.radius_lg, fill);
    ui.stroke(r.rect, t.radius_lg, 1.0, line);
    ring(ui, t, r, t.radius_lg);
}

/// A cell of the provider grid.
fn pill(ui: &mut Ui<'_, ()>, t: &Theme, rect: Rect, name: &str, on: bool) -> bool {
    let r = choice(ui, rect, name, on);
    let (fill, line, ink) = match on {
        true => (hex(BRAND[0]), t.info.with_alpha(0.6), WHITE),
        false if r.hovered => (base(t), t.border, t.text),
        false => (base(t), t.card_line, t.text_dim),
    };
    ui.fill(rect, t.radius_md, fill);
    ui.stroke(rect, t.radius_md, 1.0, line);
    centred(ui, name, rect.inflate(-2.0), style(11.0, 500), ink);
    ring(ui, t, &r, t.radius_md);
    r.clicked
}

/// A card that is one check box; the caller adds the text below its name.
fn check_card(ui: &mut Ui<'_, ()>, t: &Theme, rect: Rect, name: &str, icon: Option<Icon>, on: bool) -> bool {
    let id = ui.make_id(name);
    let mut spec = Spec::clickable(Role::CheckBox, name, ());
    spec.checked = Some(on);
    let r = ui.widget(id, rect, spec);
    panel(ui, t, rect);
    let mark = Rect::new(rect.x + CARD_PAD, rect.y + 11.0, 16.0, 16.0);
    if on {
        ui.fill(mark, 4.0, hex(BRAND[0]));
        lucide::draw(ui, Icon::Check, mark, 12.0, WHITE);
    } else {
        ui.fill(mark, 4.0, base(t));
        ui.stroke(mark, 4.0, 1.0, if r.hovered { t.text } else { t.text_faint });
    }
    let mut x = mark.right() + 10.0;
    if let Some(icon) = icon {
        lucide::draw(ui, icon, Rect::new(x, rect.y + 12.0, 14.0, 14.0), 14.0, t.icon);
        x += 20.0;
    }
    let text = Rect::new(x, rect.y + 10.0, rect.right() - x - CARD_PAD, 18.0);
    ui.draw_text(name, text, &t.font_strong, t.text, TextOpts::default());
    ring(ui, t, &r, t.radius_lg);
    r.clicked
}

/// The main button of a step, as wide as `rect`.
fn wide(ui: &mut Ui<'_, ()>, t: &Theme, rect: Rect, text: &str, arrow: bool) -> bool {
    let id = ui.make_id(text);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, text, ()));
    ui.opacity(if r.enabled { 1.0 } else { t.disabled_alpha }, |ui| {
        ui.shadow(rect, t.radius_lg, &Shadow { dy: 2.0, blur: 8.0, color: hex(BRAND[0]).with_alpha(0.25) });
        let lit = [hex(0x3b82f6), hex(0x6366f1)];
        gradient(ui, rect, t.radius_lg, if r.hovered && r.enabled && !r.pressed { lit } else { BRAND.map(hex) });
        let w = ui.measure(text, &t.font_strong).x.ceil() + 2.0;
        let icon_w = if arrow { 22.0 } else { 0.0 };
        let x = rect.x + (rect.w - w - icon_w) / 2.0;
        ui.draw_text(text, Rect::new(x, rect.y, w, rect.h), &t.font_strong, WHITE, TextOpts::default());
        if arrow {
            lucide::draw(ui, Icon::ArrowRight, Rect::new(x + w + 8.0, rect.y, 14.0, rect.h), 14.0, WHITE);
        }
    });
    ui.ripple(&r, t.radius_lg);
    ring(ui, t, &r, t.radius_lg);
    r.clicked
}

/// A quiet box that takes clicks; the caller draws what is on it.
fn secondary(ui: &mut Ui<'_, ()>, t: &Theme, rect: Rect, name: &str) -> Response {
    let id = ui.make_id(name);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, name, ()));
    let look = t.secondary.look(r.enabled, r.pressed, r.hovered, false);
    ui.fill(rect, t.radius_md, look.fill);
    ui.stroke(rect, t.radius_md, 1.0, look.border);
    ring(ui, t, &r, t.radius_md);
    r
}

fn button(ui: &mut Ui<'_, ()>, t: &Theme, rect: Rect, text: &str, icon: Option<Icon>) -> bool {
    let r = secondary(ui, t, rect, text);
    let ink = t.secondary.look(r.enabled, r.pressed, r.hovered, false).text;
    let w = ui.measure(text, &t.font_label).x.ceil() + 2.0;
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let x = rect.x + (rect.w - w - icon_w) / 2.0;
    if let Some(icon) = icon {
        lucide::draw(ui, icon, Rect::new(x, rect.y, 14.0, rect.h), 14.0, ink);
    }
    ui.draw_text(text, Rect::new(x + icon_w, rect.y, w, rect.h), &t.font_label, ink, TextOpts::default());
    r.clicked
}

/// Opens a page in the browser; at the right end of `row`.
fn link(ui: &mut Ui<'_, ()>, t: &Theme, row: Rect, text: &str) -> bool {
    let w = ui.measure(text, &t.font_tiny).x.ceil() + 2.0;
    let rect = Rect::new(row.right() - w - 16.0, row.y, w + 16.0, row.h);
    let id = ui.make_id(text);
    let r = ui.widget(id, rect, Spec::clickable(Role::Button, text, ()));
    ui.draw_text(text, Rect { w, ..rect }, &t.font_tiny, t.info, TextOpts::default());
    lucide::draw(ui, Icon::ExternalLink, Rect::new(rect.right() - 11.0, rect.y, 11.0, rect.h), 11.0, t.info);
    if r.hovered {
        ui.fill(Rect::new(rect.x, rect.bottom() - 1.0, w, 1.0), 0.0, t.info);
    }
    ring(ui, t, &r, t.radius_sm);
    r.clicked
}

/// A red box with what went wrong; returns its height.
fn notice(ui: &mut Ui<'_, ()>, t: &Theme, text: &str, at: Rect) -> f32 {
    let p = Para::new(ui, text, at.w - 48.0, t.font_caption);
    let rect = Rect { h: p.height() + 18.0, ..at };
    ui.fill(rect, t.radius_lg, t.danger.with_alpha(0.12));
    ui.stroke(rect, t.radius_lg, 1.0, t.danger.with_alpha(0.3));
    lucide::draw(ui, Icon::AlertCircle, Rect::new(rect.x + 12.0, rect.y + 10.0, 16.0, 16.0), 16.0, t.danger);
    p.draw(ui, rect.x + 38.0, rect.y + 9.0, t.danger, TextAlign::Start);
    rect.h
}
