use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use super::super::host::Page;
use super::super::settings_ui::{Effect, SettingsPage, HEIGHT, WIDTH};
use super::super::wizard_ui::{Installer, WizardPage};
use super::{answer_clipboard, ChoicePage, NoAutostart, Path};
use echo_brain::providers::chatgpt::ChatGptStatus;
use echo_core::{
    keys::{MOD_ALT, MOD_CTRL, MOD_SHIFT},
    settings::{SecretStore, Settings},
    settings_form::{Context, Section},
    settings_store,
    setup_flow::Step,
};
use echo_ui::{Button, DrawOp, Input, Key, KeyPress, RecordingCanvas, Rect, Session};

#[derive(Clone, Default)]
struct Keys(Rc<RefCell<BTreeMap<String, String>>>);

impl SecretStore for Keys {
    fn get(&self, provider: &str) -> Result<Option<String>, String> {
        Ok(self.0.borrow().get(provider).cloned())
    }
    fn set(&mut self, provider: &str, value: &str) -> Result<(), String> {
        self.0.borrow_mut().insert(provider.into(), value.into());
        Ok(())
    }
    fn delete(&mut self, provider: &str) -> Result<(), String> {
        self.0.borrow_mut().remove(provider);
        Ok(())
    }
}

struct Driver<P: Page> {
    page: P,
    session: Session<()>,
    ops: Vec<DrawOp>,
    time: u64,
}

impl<P: Page> Driver<P> {
    fn new(page: P) -> Self {
        let mut d = Self { page, session: Session::new(), ops: Vec::new(), time: 0 };
        d.frame(Input::default());
        d
    }

    fn frame(&mut self, mut input: Input) {
        self.time += 20;
        input.time_ms = self.time;
        let (w, h) = self.page.size();
        let theme = self.page.theme();
        let mut canvas = RecordingCanvas::new();
        let page = &mut self.page;
        self.session.run(&mut canvas, &theme, 1.0, &input, Rect::new(0.0, 0.0, w, h), |ui| page.view(ui));
        self.ops = canvas.ops;
    }

    fn settle(&mut self) {
        self.frame(Input::default());
        self.frame(Input::default());
    }

    fn click(&mut self, name: &str) {
        let find = |d: &Self| {
            let hit = d.session.frame().hits.iter().rev().find(|h| h.name == name);
            hit.unwrap_or_else(|| panic!("no widget '{name}'")).rect
        };
        let mut rect = find(self);
        if self.page.reveal(rect) {
            self.settle();
            rect = find(self);
        }
        let at = rect.center();
        self.frame(Input::at(at));
        self.frame(Input::at(at).press(Button::Left));
        self.frame(Input::at(at).release(Button::Left));
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        self.frame(Input::default().with_text(text));
        self.settle();
    }

    fn press(&mut self, key: Key) {
        self.frame(Input::default().with_key(KeyPress::plain(key)));
        self.settle();
    }

    fn shown(&self) -> String {
        let drawn: String = self
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let spoken: String = self
            .session
            .frame()
            .a11y_nodes
            .iter()
            .map(|n| format!("{} {}\n", n.name, n.value.clone().unwrap_or_default()))
            .collect();
        drawn + &spoken
    }
}

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("echo-dialogs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn settings_page(dir: &Path, keys: &Keys) -> Driver<SettingsPage> {
    let page = SettingsPage::new(
        Settings::default(),
        Some(dir.to_path_buf()),
        Box::new(keys.clone()),
        Box::new(NoAutostart),
        Context::default(),
    );
    Driver::new(page)
}

#[test]
fn window_fits_the_declared_size() {
    let dir = temp("size");
    let d = settings_page(&dir, &Keys::default());
    assert_eq!(d.page.size(), (WIDTH, HEIGHT));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn claude_limits_are_connected_and_disconnected_by_the_button_alone() {
    let dir = temp("claude-limits");
    let config = dir.join("claude");
    std::fs::create_dir_all(&config).unwrap();
    let before = r#"{ "model": "x", "statusLine": { "type": "command", "command": "mine" } }"#;
    std::fs::write(config.join("settings.json"), before).unwrap();
    let mut d = settings_page(&dir, &Keys::default());
    assert!(d.page.claude_limits.config.is_none(), "a test never sees the real one");
    d.page.show_claude_limits();
    d.page.claude_limits.config = Some(config.clone());
    d.settle();
    let settings = || std::fs::read_to_string(config.join("settings.json")).unwrap();
    assert_eq!(settings(), before);

    // The first "Connect" from the top belongs to a provider's card.
    let hits = |d: &Driver<SettingsPage>, name| d.session.frame().hits.iter().filter(|h| h.name == name).count();
    let others = hits(&d, "Connect");
    d.page.switch_claude_limits();
    d.settle();
    assert!(settings().contains("--echo-claude-limits") && settings().contains(r#""model": "x""#), "{}", settings());
    assert!(d.shown().contains("first answer of Claude Code in a terminal"));
    assert!(d.page.effects.contains(&Effect::ClaudeLimits));
    assert!(hits(&d, "Connect") < others);

    d.click("Disconnect");
    assert_eq!(settings(), before);
    assert!(!d.page.claude_limits.connected);

    std::fs::write(config.join("settings.json"), "{ broken").unwrap();
    d.page.switch_claude_limits();
    d.settle();
    assert_eq!(settings(), "{ broken");
    assert!(d.shown().contains("nothing was changed"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_plan_is_explained_once_after_the_sign_in_that_turned_it_on() {
    let dir = temp("plan-news");
    let mut d = settings_page(&dir, &Keys::default());
    d.page.section = Section::Ai;
    d.page.expanded_provider = Some("chatgpt".into());
    let title = "You're using your ChatGPT plan";
    let ready = ChatGptStatus { signed_in: true, plan_enabled: true, ..Default::default() };
    d.page.chatgpt_status = ready.clone();
    d.settle();
    assert!(!d.shown().contains(title), "signed in before");
    d.page.chatgpt_status = ChatGptStatus { just_enabled: true, ..ready.clone() };
    d.settle();
    assert!(d.shown().contains(title));
    d.click("Got it");
    assert!(settings_store::load(&dir).0.chatgpt_plan_seen);
    d.page.chatgpt_status = ChatGptStatus { just_enabled: true, ..ready };
    d.settle();
    assert!(!d.shown().contains(title));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn general_section_saves_theme_language_hotkeys_and_currency() {
    let dir = temp("general");
    let mut d = settings_page(&dir, &Keys::default());

    d.click("Light");
    let s = settings_store::load(&dir).0;
    assert_eq!(s.theme, "light");
    assert!(!s.follow_windows_theme);

    d.click("Dark");
    assert_eq!(settings_store::load(&dir).0.theme, "dark");

    assert!(!d.shown().contains("Bar behaviour"));
    d.click("Assistant + Bar");
    assert_eq!(settings_store::load(&dir).0.shell_mode, "assistant_bar");
    d.click("Auto-hide");
    assert_eq!(settings_store::load(&dir).0.bar_layout.mode, "autohide");
    d.click("Reserve space");
    assert_eq!(settings_store::load(&dir).0.bar_layout.mode, "reserve");
    d.click("Assistant only");
    assert_eq!(settings_store::load(&dir).0.shell_mode, "assistant");
    assert!(!d.shown().contains("Bar behaviour"));

    d.click("Type to Echo");
    assert!(d.page.capturing());
    d.page.key(0x20, MOD_CTRL);
    d.settle();
    assert!(d.page.capturing());
    assert!(d.shown().contains("already used"));

    d.page.key(0x4B, MOD_ALT | MOD_SHIFT);
    d.settle();
    assert!(!d.page.capturing());
    assert_eq!(settings_store::load(&dir).0.text_hotkey, "Alt+Shift+K");

    d.click("Type to Echo");
    d.page.key(0x1B, 0);
    d.settle();
    assert!(!d.page.capturing());
    assert_eq!(settings_store::load(&dir).0.text_hotkey, "Alt+Shift+K");

    d.click("Currency provider");
    d.click("PrivatBank");
    assert_eq!(settings_store::load(&dir).0.currency_provider, "privat");

    d.click("Base currency");
    d.click("EUR — Euro");
    assert_eq!(settings_store::load(&dir).0.currency_base, "EUR");

    d.click("Cryptocurrency");
    d.click("SOL — Solana");
    assert_eq!(settings_store::load(&dir).0.crypto_coin, "SOL");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ai_section_saves_keys_provider_and_advanced() {
    let dir = temp("ai");
    let keys = Keys::default();
    let mut d = settings_page(&dir, &keys);
    d.click("AI");

    d.click("Work offline");
    let s = settings_store::load(&dir).0;
    assert!(!s.enable_offline_fallback && !s.local_model_enabled);

    d.click("Default response service");
    d.click("Ollama · qwen2.5:7b");
    assert_eq!(settings_store::load(&dir).0.ai_provider, "ollama");

    d.click("Connect Gemini");
    d.click("Google API key");
    d.type_text("top-secret-123");
    assert!(!d.shown().contains("top-secret"), "typed key is visible");
    d.click("Connect");
    assert_eq!(keys.0.borrow().get("gemini").map(String::as_str), Some("top-secret-123"));
    assert!(!d.shown().contains("top-secret"));
    let file = std::fs::read_to_string(dir.join(settings_store::SETTINGS_FILE)).unwrap_or_default();
    assert!(!file.contains("top-secret"));

    d.click("Disconnect");
    assert!(keys.0.borrow().is_empty());

    d.click("Connect OpenAI & compatible");
    d.click("Custom server");
    d.click("Model name");
    d.press(Key::End);
    d.type_text("-x");
    d.click("Voice");
    assert_eq!(d.page.section, Section::Voice);
    assert!(settings_store::load(&dir).0.openai_model.ends_with("-x"));

    d.click("AI");
    d.click("Advanced");
    d.click("Chat history context");
    d.click("100");
    assert_eq!(settings_store::load(&dir).0.chat_history_limit, 100);
    d.click("Run built-in model without GPU");
    assert!(settings_store::load(&dir).0.local_model_allow_cpu);

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn voice_recorder_and_about_sections_work() {
    let dir = temp("sections");
    let mut d = settings_page(&dir, &Keys::default());

    d.click("Voice");
    d.click("Accurate");
    assert_eq!(settings_store::load(&dir).0.stt_engine, "whisper-turbo");
    d.click("Always");
    assert_eq!(settings_store::load(&dir).0.speak_replies, "always");
    d.click("Advanced");
    d.click("Maximum characters");
    d.press(Key::Home);
    for _ in 0..4 {
        d.press(Key::Delete);
    }
    d.type_text("64");
    d.press(Key::Enter);
    assert_eq!(settings_store::load(&dir).0.speak_short_max_chars, 64);
    d.click("Open chat when Echo replies");
    assert!(!settings_store::load(&dir).0.open_chat_on_reply);

    d.click("Recorder");
    d.click("Record PC audio");
    assert!(!settings_store::load(&dir).0.recorder_system_audio);
    d.click("Delete old audio");
    d.click("After a month");
    assert_eq!(settings_store::load(&dir).0.recorder_keep_audio_days, 30);
    d.click("Advanced");
    // Both privacy settings act now, so both are shown and saved.
    let kept = settings_store::load(&dir).0;
    assert!(kept.privacy_preview && kept.privacy_provider == "auto");
    assert!(d.shown().contains("Anonymization engine"));
    d.click("Preview text before sending");
    assert!(!settings_store::load(&dir).0.privacy_preview);

    d.click("About");
    d.click("Check for updates automatically");
    assert!(!settings_store::load(&dir).0.auto_update_enabled);
    d.click("Advanced");
    d.click("Clear…");
    assert!(d.shown().contains("Clear models and dependencies"));
    d.click("Cancel");

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn about_tells_the_state_of_the_updates_and_opens_the_card() {
    use super::super::updater;
    let dir = temp("notes");
    let mut d = settings_page(&dir, &Keys::default());
    d.click("About");
    let has = |d: &Driver<SettingsPage>, name: &str| d.session.frame().hits.iter().any(|h| h.name == name);
    assert!(d.shown().contains("Not checked yet") && d.shown().contains("once an hour"), "{}", d.shown());
    assert!(!has(&d, "What's new") && has(&d, "Check for updates"));
    for (state, line) in [
        ("newest", "Newest version · checked at"),
        ("checking", "Checking…"),
        ("offline", "Could not check for updates: the update server does not answer"),
        ("short", "Echo 9.9.0 is available"),
        ("failed", "Update failed: the update server does not answer"),
        ("downloading", "Downloading 42%"),
    ] {
        super::sample_update(state).unwrap();
        d.settle();
        assert!(d.shown().contains(line), "{state}: {}", d.shown());
        assert!(!has(&d, "Install"), "only the card installs");
    }
    assert!(!has(&d, "Check for updates"), "not while it installs");
    d.click("What's new");
    assert_eq!(d.page.effects.last(), Some(&super::Effect::UpdateCard));
    updater::with(|u| *u = Default::default());
    d.settle();
    assert!(!has(&d, "What's new"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_card_in_its_own_window_closes_by_button_and_by_escape() {
    use super::super::{popups::update::Shown, update_window::UpdatePage};
    for escape in [false, true] {
        super::sample_update("short").unwrap();
        let mut d = Driver::new(UpdatePage::new(Shown::Offer, Settings::default()));
        assert!(d.shown().contains("Echo 9.9.0") && !d.page.wants_close());
        super::sample_update("downloading").unwrap();
        assert!(d.page.poll());
        d.settle();
        assert!(d.shown().contains("Downloading 42%"));
        if escape {
            d.press(Key::Escape);
        } else {
            d.click("Close");
        }
        assert!(d.page.wants_close());
    }
}

/// Installs nothing; answers with what the test has prepared.
#[derive(Default)]
struct FakeInstaller {
    results: Mutex<Vec<Result<Option<PathBuf>, String>>>,
    calls: Mutex<Vec<String>>,
}

impl Installer for FakeInstaller {
    fn autostart(&self) -> bool {
        true
    }
    fn install(&self, autostart: bool) -> Result<Option<PathBuf>, String> {
        self.calls.lock().unwrap().push(format!("install {autostart}"));
        self.results.lock().unwrap().remove(0)
    }
    fn installed(&self) -> Option<PathBuf> {
        None
    }
    fn stay(&self, autostart: bool) {
        self.calls.lock().unwrap().push(format!("stay {autostart}"));
    }
}

/// A wizard at its options step, with a key already stored and no speech to download.
fn at_options(name: &str, installer: Option<Arc<FakeInstaller>>) -> (Driver<WizardPage>, PathBuf) {
    let dir = temp(name);
    let mut keys = Keys::default();
    keys.set("gemini", "k").unwrap();
    let mut page = WizardPage::new(Settings::default(), Some(dir.clone()), Box::new(keys), false);
    if let Some(installer) = installer {
        page.set_installer(installer);
    }
    let mut d = Driver::new(page);
    d.click("Continue");
    d.click("Next");
    assert_eq!(d.page.flow.step, Step::Options);
    d.click("Download speech recognition");
    (d, dir)
}

#[test]
fn wizard_asks_for_a_key_and_can_skip_speech() {
    let dir = temp("wizard");
    let keys = Keys::default();
    let page = WizardPage::new(Settings::default(), Some(dir.clone()), Box::new(keys.clone()), false);
    let mut d = Driver::new(page);
    d.click("Continue");
    d.click("Next");
    assert_eq!(d.page.flow.step, Step::Provider);
    d.click("Gemini API key");
    d.type_text("wizard-key");
    assert!(!d.shown().contains("wizard-key"));
    d.click("Show key");
    assert!(d.shown().contains("wizard-key"));
    d.click("Next");
    assert_eq!(keys.0.borrow().get("gemini").map(String::as_str), Some("wizard-key"));
    // This copy has no installer: nothing is offered that would not happen.
    assert!(d.shown().contains("This copy will not be installed"));
    assert!(!d.shown().contains("Start Echo with Windows"));
    d.click("Download speech recognition");
    d.click("Folder for models and components");
    d.type_text("models");
    d.click("Start setup");
    assert_eq!(d.page.flow.step, Step::Options, "a relative folder is refused");
    assert!(d.shown().contains("Enter the full path of the folder"));
    d.click("Folder for models and components");
    d.press(Key::Home);
    d.type_text(r"D:\");
    d.click("Start setup");
    assert_eq!(d.page.flow.step, Step::Done);
    let saved = settings_store::load(&dir).0;
    assert!(saved.setup_completed);
    assert_eq!(saved.voice_dir, r"D:\models");
    d.click("Finish");
    assert!(d.page.wants_close() && !d.page.leaving());
    assert_eq!(d.page.take_next(), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wizard_picks_a_language_and_a_deepseek_key() {
    let dir = temp("wizard-choices");
    let keys = Keys::default();
    let mut d = Driver::new(WizardPage::new(Settings::default(), Some(dir.clone()), Box::new(keys.clone()), false));
    let tall = d.page.size().1;
    d.click("Continue");
    assert!(d.page.size().1 > tall, "the window is as tall as its step");
    d.click("OpenAI & compatible");
    d.click("DeepSeek");
    d.click("DeepSeek API key");
    d.type_text("sk-deep");
    d.click("Next");
    let saved = settings_store::load(&dir).0;
    assert_eq!((saved.ai_provider.as_str(), saved.openai_model.as_str()), ("openai", "deepseek-chat"));
    assert!(saved.openai_base_url.contains("deepseek"));
    assert_eq!(keys.0.borrow().get("openai").map(String::as_str), Some("sk-deep"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wizard_installs_and_hands_over_to_the_installed_copy() {
    let installer = Arc::new(FakeInstaller::default());
    installer.results.lock().unwrap().push(Ok(Some("installed.exe".into())));
    let (mut d, dir) = at_options("wizard-install", Some(installer.clone()));
    assert!(installer.calls.lock().unwrap().is_empty(), "closing the window here leaves nothing behind");
    d.click("Start Echo with Windows");
    d.click("Start setup");
    wait_for_check(&mut d);
    assert_eq!(*installer.calls.lock().unwrap(), ["install false"]);
    assert_eq!(d.page.flow.step, Step::Done);
    assert!(settings_store::load(&dir).0.setup_completed);
    assert!(d.page.leaving());
    d.click("Start Echo");
    assert!(d.page.wants_close());
    assert_eq!(d.page.take_next(), Some("installed.exe".into()));
    assert_eq!(d.page.take_next(), None, "once");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wizard_does_not_wait_for_the_speech_model() {
    let installer = Arc::new(FakeInstaller::default());
    installer.results.lock().unwrap().push(Ok(Some("installed.exe".into())));
    let (mut d, dir) = at_options("wizard-speech", Some(installer));
    d.click("Download speech recognition");
    d.click("Start setup");
    assert_eq!(settings_store::load(&dir).0.stt_download, "", "nothing is wanted before the install");
    wait_for_check(&mut d);
    assert_eq!(d.page.flow.step, Step::Done);
    assert!(d.shown().contains("downloads in the background"));
    let saved = settings_store::load(&dir).0;
    assert!(saved.setup_completed);
    assert_eq!(saved.stt_download, saved.stt_engine);
    assert!(d.page.leaving(), "the installed copy downloads it, not this one");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wizard_survives_a_failed_install() {
    let installer = Arc::new(FakeInstaller::default());
    let failed = || Err("Access is denied.".to_string());
    installer.results.lock().unwrap().extend([failed(), failed()]);
    let (mut d, dir) = at_options("wizard-install-fails", Some(installer.clone()));
    d.click("Start setup");
    wait_for_check(&mut d);
    assert_eq!(d.page.flow.step, Step::Options);
    assert!(d.shown().contains("Echo could not be installed: Access is denied. It still works"));
    assert!(!settings_store::load(&dir).0.setup_completed);
    d.click("Try again");
    wait_for_check(&mut d);
    d.click("Go on without installing");
    assert_eq!(*installer.calls.lock().unwrap(), ["install true", "install true", "stay true"]);
    assert_eq!(d.page.flow.step, Step::Done);
    assert!(d.shown().contains("Echo is not installed"));
    assert!(!d.page.leaving());
    assert!(settings_store::load(&dir).0.setup_completed);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn wizard_scrolls_when_the_screen_is_too_low() {
    let (mut d, dir) = at_options("wizard-low", Some(Arc::default()));
    let whole = d.page.size().1;
    d.page.set_max_height(300.0);
    d.settle();
    assert_eq!(d.page.size().1, 300.0);
    let start = |d: &Driver<WizardPage>| {
        d.session.frame().hits.iter().find(|h| h.name == "Start setup").map(|h| h.rect.bottom())
    };
    assert!(start(&d).is_none_or(|bottom| bottom > 300.0));
    assert!(d.page.reveal(Rect::new(20.0, whole - 56.0, 100.0, 36.0)));
    d.settle();
    assert!(start(&d).is_some_and(|bottom| bottom <= 300.0));
    let _ = std::fs::remove_dir_all(dir);
}

/// Local server: answers each request with the next status, no internet.
fn model_list(statuses: &'static [&'static str]) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for status in statuses {
            let Ok((mut conn, _)) = listener.accept() else { return };
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && conn.read(&mut byte).unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let _ = write!(conn, "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
        }
    });
    base
}

fn wait_for_check(d: &mut Driver<WizardPage>) {
    for _ in 0..600 {
        if d.page.poll() {
            d.settle();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("the key check did not answer");
}

#[test]
fn wizard_checks_the_key_online_before_keeping_it() {
    let dir = temp("wizard-check");
    let keys = Keys::default();
    // On disk, not only in memory: the wizard reloads settings as it saves.
    let base = model_list(&["401 Unauthorized", "200 OK"]);
    let settings = settings_store::update(&dir, |s| {
        s.ai_provider = "openai".into();
        s.openai_base_url = base.clone();
    })
    .unwrap();
    let mut page = WizardPage::new(settings, Some(dir.clone()), Box::new(keys.clone()), false);
    page.check_online = true;
    let mut d = Driver::new(page);
    d.click("Continue");
    assert_eq!(d.page.settings.openai_base_url, base);
    d.click("API key");
    d.type_text("sk-bad");
    d.click("Next");
    wait_for_check(&mut d);
    assert_eq!(d.page.flow.step, Step::Provider);
    assert!(d.shown().contains("The API key was not accepted"));
    assert!(keys.0.borrow().is_empty());
    d.click("Next");
    wait_for_check(&mut d);
    assert_eq!(d.page.flow.step, Step::Options);
    assert_eq!(keys.0.borrow().get("openai").map(String::as_str), Some("sk-bad"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_closed_window_asks_once_to_free_the_caches() {
    use super::super::host::Host;
    use super::super::recordings::calls::OfferPage;
    use super::Dialogs;
    use echo_gfx::windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SendMessageW, WM_CLOSE};
    let gfx = echo_gfx::Gfx::new().expect("compositor");
    let monitor = echo_platform::monitors::enumerate().into_iter().find(|m| m.primary).expect("monitor");
    let dir = std::env::temp_dir().join(format!("echo-dialogs-{}", std::process::id()));
    let mut dialogs = Dialogs::new(&dir);
    let offer = || Host::new(&gfx, OfferPage::new("Zoom", Settings::default()), monitor).expect("window");

    dialogs.offer = Some(offer());
    dialogs.update(&gfx);
    assert!(!dialogs.take_released(), "still open");
    let title = echo_gfx::windows::core::HSTRING::from(dialogs.offer.as_ref().unwrap().page.title());
    let class = echo_gfx::windows::core::w!("Echo.Dialog");
    // SAFETY: plain window calls on this thread's own window.
    unsafe {
        let hwnd = FindWindowW(class, &title).expect("the offer");
        SendMessageW(hwnd, WM_CLOSE, None, None);
    }
    dialogs.update(&gfx);
    assert!(dialogs.offer.is_none());
    assert!(dialogs.take_released());
    assert!(!dialogs.take_released(), "once per close");

    // Turning the prompt off closes it as well; with nothing open there is nothing to free.
    dialogs.offer = Some(offer());
    let off = Settings { recorder_call_prompt: false, ..Settings::default() };
    dialogs.sync_recorder(&off, || unreachable!());
    assert!(dialogs.take_released());
    dialogs.sync_recorder(&off, || unreachable!());
    assert!(!dialogs.take_released());
}

fn hit(d: &Driver<WizardPage>, name: &str) -> Option<echo_ui::Hit<()>> {
    d.session.frame().hits.iter().find(|h| h.name == name).cloned()
}

#[test]
fn the_wizard_moves_by_its_header_and_closes_by_its_own_button() {
    let (mut d, dir) = at_options("wizard-frame", Some(Arc::default()));
    assert!(d.page.frameless());
    let (w, _) = d.page.size();
    let zone = d.page.drag_zone();
    assert_eq!((zone.x, zone.y, zone.w), (0.0, 0.0, w));
    let close = hit(&d, "Close").expect("the close button");
    assert_eq!(close.tooltip.as_deref(), Some("Close"));
    assert!(zone.contains(close.rect.center()) && close.rect.right() < w);
    // Nothing else is on the header, and it ends above the first card.
    for h in d.session.frame().hits.iter().filter(|h| h.name != "Close") {
        assert!(h.rect.y >= zone.bottom(), "{} is in the drag zone", h.name);
    }

    // Scrolled: the strip with the button stays, and what is under it takes no clicks.
    d.page.set_max_height(300.0);
    d.settle();
    d.page.reveal(Rect::new(20.0, 2000.0, 100.0, 36.0));
    d.settle();
    let zone = d.page.drag_zone();
    assert_eq!(hit(&d, "Close").expect("the close button").rect, close.rect);
    for h in d.session.frame().hits.iter().filter(|h| h.name != "Close") {
        let shown = h.clip.map_or(h.rect, |c| c.intersect(&h.rect));
        assert!(shown.h <= 0.0 || shown.y >= zone.bottom(), "{} is under the strip", h.name);
    }

    assert!(!d.page.wants_close());
    d.click("Close");
    assert!(d.page.wants_close());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_wizard_window_is_only_its_page() {
    use super::super::host::Host;
    use echo_gfx::windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
    let gfx = echo_gfx::Gfx::new().expect("compositor");
    let monitor = echo_platform::monitors::enumerate().into_iter().find(|m| m.primary).expect("monitor");
    let page = WizardPage::new(Settings::default(), None, Box::new(Keys::default()), false);
    let mut host = Host::new(&gfx, page, monitor).expect("window");
    host.update(&gfx);
    let hwnd = host.hwnd();
    let rects = || {
        let (mut window, mut client) = (RECT::default(), RECT::default());
        // SAFETY: valid out rectangles for this thread's own window.
        unsafe {
            GetWindowRect(hwnd, &mut window).unwrap();
            GetClientRect(hwnd, &mut client).unwrap();
        }
        (
            (window.left, window.top),
            (window.right - window.left, window.bottom - window.top),
            (client.right, client.bottom),
        )
    };
    let expected = |host: &Host<WizardPage>, scale: f32| {
        let (w, h) = host.page.size();
        let (w, h) = echo_gfx::metrics::surface_px(w, h, scale);
        (w as i32, h as i32)
    };
    let scale = echo_gfx::metrics::dpi_scale(monitor.dpi);
    let (at, outer, client) = rects();
    assert_eq!(outer, client, "no strip of a caption or frame");
    assert_eq!(client, expected(&host, scale));

    let send = |msg: u32, wp: usize, lp: isize| {
        // SAFETY: a plain message to this thread's own window.
        unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(LPARAM(lp))) }.0
    };
    let point = |x: i32, y: i32| ((y << 16) | (x & 0xffff)) as isize;
    let test =
        |x: f32, y: f32| send(WM_NCHITTEST, 0, point(at.0 + (x * scale) as i32, at.1 + (y * scale) as i32)) as u32;
    let (w, h) = host.page.size();
    assert_eq!(test(2.0, 2.0), HTCAPTION, "dragged by the very corner, not sized");
    assert_eq!(test(w / 2.0, 60.0), HTCAPTION);
    assert_eq!(test(w - 22.0, 22.0), HTCLIENT, "the close button");
    assert_eq!(test(w / 2.0, h - 40.0), HTCLIENT, "the button of the step");
    assert_eq!(test(2.0, h - 2.0), HTCLIENT);

    // Another scale: exactly the suggested place, and the size that belongs to it.
    let to = RECT { left: at.0 + 7, top: at.1 + 5, right: at.0 + 900, bottom: at.1 + 900 };
    for dpi in [192usize, 120, 96] {
        send(WM_DPICHANGED, dpi | (dpi << 16), &raw const to as isize);
        host.update(&gfx);
        let (place, outer, client) = rects();
        assert_eq!((place, outer), ((to.left, to.top), client));
        assert_eq!(client, expected(&host, dpi as f32 / 96.0));
    }

    send(WM_LBUTTONDOWN, 1, point(w as i32 - 22, 22));
    send(WM_LBUTTONUP, 0, point(w as i32 - 22, 22));
    assert!(!host.update(&gfx), "closed by its own button");
}

#[test]
fn a_copy_that_handed_over_stays_out_of_the_way() {
    let mut dialogs = super::Dialogs::new(Path::new("unused"));
    assert!(!dialogs.leaving());
    dialogs.hand_over(PathBuf::from("installed.exe"));
    // The wizard is gone by now; settings are still written and watched until the loop ends.
    assert!(dialogs.wizard.is_none());
    assert!(dialogs.leaving());
}

#[test]
fn the_setup_says_what_the_clipboard_history_keeps_and_turns_it_off_with_one_click() {
    use echo_core::clip::intro;
    let stage = |dir: &Path| {
        let s = settings_store::load(dir).0;
        (s.clipboard_history_enabled, s.clipboard_history_intro)
    };
    for (name, off) in [("wizard-clip-on", false), ("wizard-clip-off", true)] {
        let dir = temp(name);
        intro::settle(&dir).unwrap();
        let mut keys = Keys::default();
        keys.set("gemini", "k").unwrap();
        let page = WizardPage::new(settings_store::load(&dir).0, Some(dir.clone()), Box::new(keys), false);
        let mut d = Driver::new(page);
        d.click("Continue");
        d.click("Next");
        assert_eq!(stage(&dir), (true, intro::NEW.into()), "not told before the line is seen");
        let shown = d.shown();
        assert!(shown.contains("on this PC only, encrypted, and deleted after 1 day unless you pin it"), "{shown}");
        assert!(shown.contains("password managers mark as private is not kept") && shown.contains("Win+V opens it"));
        if off {
            d.click("Clipboard history");
            assert_eq!(stage(&dir), (false, intro::DONE.into()), "even if the window is closed here");
        }
        d.click("Start setup");
        assert_eq!(d.page.flow.step, Step::Done);
        let left = if off { intro::DONE } else { intro::HINT };
        assert_eq!(stage(&dir), (!off, left.into()));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn the_question_about_the_clipboard_history_changes_only_what_is_answered() {
    let ask = |on: bool, button: &str| {
        let mut d = Driver::new(ChoicePage::new(Settings { clipboard_history_enabled: on, ..Settings::default() }));
        d.settle();
        assert!(d.shown().contains("on this PC only"));
        d.click(button);
        assert!(d.page.wants_close());
        d.page.answer
    };
    assert_eq!(ask(false, "Turn on"), Some(true));
    assert_eq!(ask(false, "No, thanks"), None);
    assert_eq!(ask(true, "Keep it on"), None);
    assert_eq!(ask(true, "Turn off and delete"), Some(false));
    let mut d = Driver::new(ChoicePage::new(Settings::default()));
    d.press(Key::Escape);
    assert!(d.page.wants_close() && d.page.answer.is_none());

    let dir = temp("clip-answer");
    assert!(answer_clipboard(&dir, true));
    let s = settings_store::load(&dir).0;
    assert!(s.clipboard_history_enabled && !echo_core::clip::intro::hints(&s), "chosen, so no hint");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_old_voice_is_listed_for_its_owner_only() {
    let dir = temp("old-voice");
    let lessac = "en_US-lessac-high";
    let models = dir.join("voice").join("models");
    std::fs::create_dir_all(&models).unwrap();
    for ext in ["onnx", "onnx.json"] {
        std::fs::write(models.join(format!("{lessac}.{ext}")), b"{}").unwrap();
    }
    let saved = settings_store::update(&dir, |s| {
        s.tts_voice = lessac.into();
        s.setup_completed = true;
    })
    .unwrap();
    let context = super::super::settings_ui::light_context(&dir, &saved, Vec::new());
    assert_eq!(context.downloaded_voices, [lessac]);
    let mut d = Driver::new(SettingsPage::new(
        saved,
        Some(dir.clone()),
        Box::new(Keys::default()),
        Box::new(NoAutostart),
        context,
    ));
    d.click("Voice");
    assert!(d.shown().contains("Lessac") && !d.shown().contains("Ryan"));

    // Another folder has no such voice: Kristin takes over, and nothing starts to download.
    let other = dir.join("other");
    std::fs::create_dir_all(&other).unwrap();
    d.page.change(|s| s.voice_dir = other.to_string_lossy().into_owned());
    for _ in 0..500 {
        if d.page.poll() && d.page.settings.tts_voice != lessac {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    d.settle();
    assert_eq!(settings_store::load(&dir).0.tts_voice, "en_US-kristin-medium");
    assert!(d.shown().contains("Kristin") && !d.shown().contains("Lessac"));
    assert!(std::fs::read_dir(&other).unwrap().next().is_none());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn vc_runtime_notice_is_shown_in_voice_only_when_forced_or_missing() {
    let mut page = SettingsPage::new(
        Settings::default(),
        None,
        Box::new(Keys::default()),
        Box::new(NoAutostart),
        Context { stt_ready: true, piper_ready: true, local_model_ready: true, ..Context::default() },
    );
    page.show(Section::Voice);
    let mut d = Driver::new(page);
    assert!(!d.shown().contains("Microsoft Visual C++ library"));
    assert!(!d.shown().contains("Get it from Microsoft"));

    d.page.set_runtime_forced(true);
    d.settle();
    let shown = d.shown();
    assert!(shown.contains("Microsoft Visual C++ library"), "{shown}");
    assert!(shown.contains("nothing has to be restarted"), "{shown}");
    assert!(d.session.frame().hits.iter().any(|h| h.name == "Get it from Microsoft"));
}

#[test]
fn hub_player_row_in_settings_shows_choice_and_picks_app_echo_other_or_unset() {
    use echo_core::hub::PlayerChoice;
    let dir = temp("hub-player");
    let mut d = settings_page(&dir, &Keys::default());
    assert!(d.shown().contains("Player"));
    assert!(d.shown().contains("Ask on first click"));

    d.click("Player");
    assert!(d.page.player_picker.open);
    assert_eq!(d.page.player_picker.found.as_deref(), Some(&[][..]));

    d.page.sample_player_picker(true, false);
    d.settle();
    assert!(d.shown().contains("Echo radio / music panel"));
    assert!(d.shown().contains("Don't open anything"));
    assert!(d.shown().contains("Ask on first click"));
    assert!(d.shown().contains("Other app…"));

    d.click("Spotify");
    assert!(!d.page.player_picker.open);
    assert!(matches!(&settings_store::load(&dir).0.hub_player, PlayerChoice::App(p) if p.name == "Spotify"));
    assert!(d.page.effects.contains(&Effect::Changed));
    assert!(d.shown().contains("Spotify"));

    d.click("Player");
    d.page.sample_player_picker(true, false);
    d.settle();
    d.click("Echo radio / music panel");
    assert!(!d.page.player_picker.open);
    assert_eq!(settings_store::load(&dir).0.hub_player, PlayerChoice::Echo);
    assert!(d.shown().contains("Echo radio / music panel"));

    d.click("Player");
    d.page.sample_player_picker(true, false);
    d.settle();
    d.click("Don't open anything");
    assert!(!d.page.player_picker.open);
    assert_eq!(settings_store::load(&dir).0.hub_player, PlayerChoice::Nothing);
    assert!(d.shown().contains("Don't open anything"));

    d.click("Player");
    d.page.sample_player_picker(true, false);
    d.settle();
    d.click("Other app…");
    assert!(d.page.player_picker.other);
    d.type_text("note");
    d.click("Notepad");
    assert!(!d.page.player_picker.open);
    assert!(matches!(&settings_store::load(&dir).0.hub_player, PlayerChoice::App(p) if p.name == "Notepad"));
    assert!(d.shown().contains("Notepad"));

    d.click("Player");
    d.page.sample_player_picker(true, true);
    d.settle();
    assert!(d.page.escape());
    d.settle();
    assert!(d.page.player_picker.open && !d.page.player_picker.other);
    d.click("Ask on first click");
    assert!(!d.page.player_picker.open);
    assert_eq!(settings_store::load(&dir).0.hub_player, PlayerChoice::Unset);
    assert!(d.shown().contains("Ask on first click"));

    d.click("Player");
    assert!(d.page.player_picker.open);
    assert!(d.page.escape());
    assert!(!d.page.player_picker.open);
    let _ = std::fs::remove_dir_all(dir);
}
