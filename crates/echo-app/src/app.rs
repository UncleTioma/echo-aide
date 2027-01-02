//! The mutable state of the running app. Only the loop thread touches it, so there are no locks.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::shell::{
    actions::{self, Actions, Effect},
    app_actions,
    data::AppWorker,
    pill_reach, popups,
    view::{AppButton, BarData, Msg, PanelKind},
};
use echo_brain::feeds::shared::{self, SharedFeeds};
use echo_core::{
    app_menu::{AppMenuAction, AppMenuItem},
    appearance::{theme_choice, SystemLook},
    apps::{self, AppGroup, ClickAction},
    bar_faces::{Due, Needs, WEATHER_EVERY},
    clip::intro::{self, Notice},
    i18n::{tr, tr_args},
    music_player, settings, settings_store,
    shell_mode::{switch_steps, text_hotkey, HotkeyStep, ShellMode, Step},
    update::desk::{Moment, News, Status, Work},
};
use echo_gfx::windows::core::Result;
use echo_gfx::Gfx;
use echo_platform::system_look;
use echo_platform::system_widgets::Services;
use echo_platform::uiloop::{self, Dialog, Event, Handler, MouseKind};
use echo_platform::{error, info, monitors, warn};
use echo_ui::{Scheduler, Theme, Topics};

use crate::shell::bar_layout_view;
use crate::shell::config::BarConfig;
use crate::shell::screen::{Context, IslandKind, Screen, BAR_INPUT, CLOCK, DATA, LAYOUT, NOTIF, PANEL, PANEL_INPUT};
use crate::shell::{bar_sources::Sources, bar_tray::BarTray};
use crate::shell::{dialogs::Dialogs, services, updater};
use crate::shell::{
    quick_view::{QuickMsg, View},
    quick_worker::QuickWorker,
};
use echo_core::bar_edit::edit::{self, EditMsg, Slot};
use echo_core::pill_input::inline::FocusEvent;
use echo_core::smooth_scroll;
use echo_platform::tray_icon::TrayIcon;

/// Told the "Mode" setting at start and after every settings change (the taskbar follows it).
pub type ShellModeSink = Box<dyn FnMut(&str)>;

struct PinDrag {
    gen: u64,
    target: Option<echo_core::app_menu::PinTarget>,
    icon: Option<echo_ui::ImageId>,
    bitmap: Option<Arc<echo_platform::icons::IconBitmap>>,
    gap: Option<usize>,
}

/// Runs the bar until quit; returns the process exit code.
pub fn run(dir: &Path, try_mode: bool, mut shell_mode: ShellModeSink) -> i32 {
    monitors::set_dpi_aware();
    crate::shell::old_import::run(dir, try_mode);
    services::settle_voice(dir);
    crate::shell::feature_marks::init(dir);
    let mut app = match App::new(dir, try_mode) {
        // Only once the bar exists is the Windows taskbar taken away.
        Ok(mut a) => {
            shell_mode(&settings_store::load(dir).0.shell_mode);
            a.shell_mode = Some(shell_mode);
            a
        }
        Err(e) => {
            error!("cannot start the bar: {e}");
            return 1;
        }
    };
    if !try_mode {
        // Not in the way of the start: it may ask another Echo whether it knows the mode.
        let dir = dir.to_owned();
        std::thread::spawn(move || echo_platform::claude_status::follow(&dir));
    }
    // Kept until the bar quits: it rereads the user's commands.yaml when that changes.
    let _commands = crate::shell::user_commands::start();
    let code = match uiloop::run(&mut app) {
        Ok(code) => code,
        Err(e) => {
            error!("cannot run the message loop: {e}");
            1
        }
    };
    // Running downloads stop here; the speech model goes on at the next start, the others
    // from their part files on the user's next click.
    crate::shell::downloads::app().stop_all();
    crate::shell::speedtest::app().stop();
    code
}

struct App {
    // Take drops on the bar's windows, so they go before the screens.
    bar_drops: Vec<crate::shell::clip::BarDrop>,
    clip: crate::shell::clip::Clip,
    shell_mode: Option<ShellModeSink>,
    chat: Option<crate::shell::chat::Chat>,
    chat_draft: String,
    /// The gallery's wheel glide.
    chat_dir: std::path::PathBuf,
    settings: settings::Settings,
    spotlight: Option<crate::shell::spotlight::Spotlight>,
    pill: Option<crate::shell::pill_window::PillWindow>,
    voice: crate::shell::voice::Voice,
    // Windows hold compositor objects too.
    dialogs: Dialogs,
    dir: std::path::PathBuf,
    try_mode: bool,
    /// `(text, voice, start keys)` as they are bound now.
    hotkeys: Hotkeys,
    _keys: Option<echo_platform::keys::Keys>,
    // Screens hold compositor objects, so they are declared (and dropped) before `gfx`.
    screens: Vec<Screen>,
    /// What this copy shows; follows `settings.shell_mode`.
    mode: ShellMode,
    icon: Option<TrayIcon>,
    gfx: Gfx,
    theme: Theme,
    /// The theme id from the settings; high contrast overrides it.
    theme_id: String,
    look: SystemLook,
    look_changed: bool,
    config: BarConfig,
    scheduler: Scheduler<(usize, IslandKind)>,
    started: Instant,
    data: BarData,
    popups: popups::Popups,
    players: crate::shell::music_player::Players,
    tools: crate::shell::bar_tools::Tools,
    actions: Actions,
    bar_layout: settings::BarLayout,
    icon_px: u32,
    services: Services,
    worker: Option<AppWorker>,
    groups: Vec<AppGroup>,
    windows_pins: Vec<echo_core::apps::PinnedApp>,
    layout_gen: u64,
    pin_preview_gen: u64,
    pin_drag: Option<PinDrag>,
    jump_list: Option<std::sync::mpsc::Receiver<Vec<echo_core::app_menu::JumpListItem>>>,
    next_image: u32,
    app_icons: crate::shell::app_icons::Held,
    weather: Option<crate::shell::weather::WeatherWorker>,
    calendar: Option<crate::shell::calendar::CalendarWorker>,
    quick: Option<QuickWorker>,
    /// The worker was told to keep the network list fresh.
    quick_watch: bool,
    sources: Sources,
    tray: Option<BarTray>,
    weather_due: Due,
    /// Online answers shared by the bar, the chat and the converters.
    feeds: Arc<SharedFeeds>,
    displays_changed: bool,
    update: Status,
    /// When the news about Echo itself is tried again; the last moment may have been a bad one.
    news_at: Duration,
    /// It waits for the bar to come out: no timer is needed.
    news_hidden: bool,
    /// The first setup is open: the clipboard history waits for its end.
    clip_held: bool,
    /// The one notice about it is out, or could not be marked as told.
    clip_told: bool,
    first_frame_logged: bool,
    /// The drawing caches go at the end of the next update that has nothing moving.
    trim_due: bool,
    last_workflow_notice: Option<String>,
    volume_sound: echo_core::volume_sound::VolumeSound,
    notif_worker: Option<echo_platform::notifications::NotificationWorker>,
    notif_store: echo_core::notifications::NotificationStore,
    notif_queue: echo_core::notifications::PillQueue,
    notif_screen: Option<usize>,
    notif_wiggled_id: Option<u32>,
    notif_obstacles: Vec<echo_core::screen_side::Rect>,
    language: echo_core::i18n::Language,
    weather_preserve_on_error: bool,
    layout_refresh: echo_core::keys::LayoutRefresh,
}

fn notify(notice: actions::Notice, now: Duration) -> echo_core::pill::Notification {
    echo_core::pill::Notification { text: notice.0, expires_at: now + Duration::from_secs(10) }
}

/// Settings are only read here; a broken file falls back to the defaults.
fn load_config(dir: &Path, try_mode: bool) -> (BarConfig, settings::Settings) {
    let (mut settings, broken) = match settings_store::read(dir) {
        Ok((s, w)) => (s, w.iter().any(settings::Warning::requires_broken_backup)),
        Err(_) => (Default::default(), true),
    };
    if !broken
        && settings::ensure_notifications_widget(&mut settings)
        && !try_mode
        && !echo_platform::quiet::quiet()
        && dir.join(settings_store::SETTINGS_FILE).exists()
    {
        let _ = settings_store::save(dir, &settings);
    }
    (BarConfig::new(&settings.bar_layout, try_mode, |name| std::env::var(name).ok()), settings)
}

type Hotkeys = (String, Option<String>, bool, Option<String>);

fn hotkeys(s: &settings::Settings, mode: ShellMode) -> Hotkeys {
    let voice = s.voice_enabled.then(|| s.voice_hotkey.clone());
    // Off, Win+V stays with Windows.
    let clipboard = s.clipboard_history_enabled.then(|| s.clipboard_hotkey.clone());
    (s.text_hotkey.clone(), voice, mode.surfaces().start_keys, clipboard)
}

/// The settings as the clipboard history sees them.
fn held_back(s: &settings::Settings, held: bool) -> settings::Settings {
    settings::Settings { clipboard_history_enabled: s.clipboard_history_enabled && !held, ..s.clone() }
}

/// Nobody is asked about the clipboard history right after the start.
const OFFER_AFTER: Duration = Duration::from_secs(120);

/// When the notice about the clipboard history may be tried, if there is one. News about Echo itself
/// go first; `next` is the pause between tries.
fn clip_news_at(
    s: &settings::Settings,
    copied: bool,
    try_mode: bool,
    update: bool,
    next: Duration,
) -> Option<(Notice, Duration)> {
    match intro::due(s, copied).filter(|_| !update)? {
        // A trial runs beside the Echo that has this to say.
        Notice::Offer => (!try_mode).then_some((Notice::Offer, next.max(OFFER_AFTER))),
        Notice::Kept => Some((Notice::Kept, next)),
    }
}

/// How long the news about Echo itself stays on the pill: twice as long as other notices.
const NEWS_FOR: Duration = Duration::from_secs(20);
/// Pause before the next try to tell it.
const NEWS_RETRY: Duration = Duration::from_secs(30);

/// The news as a title and what a click does.
fn news_text(news: &News) -> (String, &'static str) {
    let title = match news {
        News::Available(v) => tr_args("Echo {version} is here", &[("version", v)]),
        News::Installed(v) => tr_args("Echo is now {version}", &[("version", v)]),
    };
    (title, tr("Click to see what's new"))
}

fn tray_labels() -> [String; 3] {
    [tr("Open Assistant"), tr("Settings"), tr("Exit")].map(String::from)
}

fn primary_monitor() -> Option<monitors::Monitor> {
    monitors::enumerate().into_iter().find(|m| m.primary)
}

/// The hook for the configured hotkeys, and what to tell the user about those it cannot take.
fn start_keys(
    (text, voice, start, clipboard): &Hotkeys,
    trial: bool,
) -> (Option<echo_platform::keys::Keys>, Vec<String>) {
    use echo_core::hotkeys::{plan, Problem};
    let mut plan = plan(text, voice.as_deref(), trial, echo_platform::focus::chord_free);
    if let Some(keys) = clipboard {
        plan.add(keys, echo_core::keys::Action::ToggleClipboard, trial, &echo_platform::focus::chord_free);
    }
    // Echo only leaves the Start menu to Windows.
    if !start {
        plan.bindings.retain(|b| b.action != echo_core::keys::Action::ToggleSpotlight);
    }
    let mut told: Vec<String> = plan
        .problems
        .iter()
        .map(|problem| {
            warn!("hotkeys: {problem:?}");
            match problem {
                Problem::Invalid(key) => tr_args("Hotkey {key} is not valid", &[("key", key)]),
                Problem::Taken(key) => tr_args("Hotkey {key} is used by another program", &[("key", key)]),
            }
        })
        .collect();
    let keys = echo_platform::keys::Keys::start(plan.bindings)
        .map_err(|e| {
            warn!("keys: {e}");
            told.push(tr("Hotkeys are not available").into());
        })
        .ok();
    (keys, told)
}

/// Without a bar, voice mode grows from the bottom middle of the screen.
fn floating_anchor(m: &monitors::Monitor) -> crate::shell::pill_window::Anchor {
    let scale = echo_gfx::metrics::dpi_scale(m.dpi);
    let px = |v: f32| (v * scale).round() as i32;
    let (middle, bottom) = ((m.work.left + m.work.right) / 2, m.work.bottom - px(12.0));
    let pill = echo_core::screen_side::Rect::new(middle - px(130.0), bottom - px(36.0), middle + px(130.0), bottom);
    crate::shell::pill_window::Anchor {
        pill,
        card: pill,
        area: m.work,
        dock: echo_core::screen_side::Dock::Bottom,
        scale,
    }
}

fn clock_text() -> String {
    let (h, m, _, _) = uiloop::local_time();
    format!("{h:02}:{m:02}")
}

impl App {
    fn new(dir: &Path, try_mode: bool) -> Result<App> {
        echo_platform::hardware::baseline();
        crate::shell::perf::init(dir);
        let (config, settings) = load_config(dir, try_mode);
        services::apply_language(&settings.language);
        let look = system_look::read();
        echo_gfx::set_reduced_motion(!look.animations);
        let theme = crate::shell::look::theme(theme_choice(services::theme_id(&settings), &look));
        let services = Services::new();
        let mut system = services.snapshot();
        if system.layout.is_empty() {
            system.layout = echo_platform::system_widgets::thread_layout().unwrap_or_default();
        }
        let mut data =
            BarData { clock: clock_text(), system, layout: settings.bar_layout.clone(), ..BarData::default() };
        let icon_px = monitors::enumerate()
            .iter()
            .filter(|m| m.primary)
            .map(|m| (24.0 * echo_gfx::metrics::dpi_scale(m.dpi)).ceil() as u32)
            .next()
            .unwrap_or(24);
        let worker = AppWorker::start(dir, settings.theme != "light", icon_px, settings.bar_layout.clone())
            .map_err(|e| warn!("app worker: {e}"))
            .ok();
        let (actions, notices) = Actions::new(dir, &settings, &mut data.actions, &mut data.images, icon_px);
        for notice in notices {
            data.pill.notifications.push(notify(notice, Duration::ZERO));
        }
        info!("bar: {config:?}");
        let feeds = shared::in_dir(dir);
        feeds.on_fresh(|| uiloop::post(Event::WorkerReady));
        let weather = crate::shell::weather::WeatherWorker::start(
            dir,
            settings.default_city.clone(),
            settings.weather_units.clone(),
            settings.language.clone(),
        )
        .map_err(|e| warn!("weather worker: {e}"))
        .ok();
        let calendar = crate::shell::calendar::CalendarWorker::start().map_err(|e| warn!("calendar worker: {e}")).ok();
        if let Some(worker) = &calendar {
            worker.startup();
        }
        let mode = ShellMode::effective(&settings, try_mode);
        info!("mode: {mode:?}");
        crate::shell::workflow_exec::set_recording_activity(actions.recording_activity());
        let clip_held = intro::waits_for_setup(&settings, !try_mode);
        let held = held_back(&settings, clip_held);
        let mut app = App {
            bar_drops: Vec::new(),
            clip: crate::shell::clip::Clip::new(dir, &held),
            shell_mode: None,
            mode,
            icon: None,
            chat: None,
            chat_draft: String::new(),
            chat_dir: dir.to_owned(),
            settings: settings.clone(),
            spotlight: None,
            pill: None,
            voice: crate::shell::voice::Voice::new(dir, actions.recording_activity()),
            dialogs: Dialogs::new(dir),
            dir: dir.to_path_buf(),
            try_mode,
            hotkeys: hotkeys(&held, mode),
            _keys: None,
            screens: Vec::new(),
            gfx: Gfx::new()?,
            theme,
            theme_id: services::theme_id(&settings).to_string(),
            look,
            look_changed: false,
            config,
            scheduler: Scheduler::new(),
            started: Instant::now(),
            data,
            actions,
            bar_layout: settings.bar_layout.clone(),
            icon_px,
            services,
            worker,
            groups: Vec::new(),
            windows_pins: Vec::new(),
            layout_gen: 0,
            pin_preview_gen: 0,
            pin_drag: None,
            jump_list: None,
            next_image: 0,
            app_icons: Default::default(),
            weather,
            calendar,
            quick: None,
            quick_watch: false,
            sources: Sources::system(dir, settings.clone()),
            tray: None,
            weather_due: Due::default(),
            feeds,
            displays_changed: false,
            update: Status::default(),
            news_at: Duration::ZERO,
            news_hidden: false,
            clip_held,
            clip_told: false,
            first_frame_logged: false,
            trim_due: false,
            last_workflow_notice: None,
            volume_sound: Default::default(),
            notif_worker: None,
            notif_store: Default::default(),
            notif_queue: Default::default(),
            notif_screen: None,
            notif_wiggled_id: None,
            notif_obstacles: Vec::new(),
            language: echo_core::i18n::language(),
            weather_preserve_on_error: false,
            layout_refresh: Default::default(),
            popups: Default::default(),
            players: crate::shell::music_player::Players::new(dir, icon_px),
            tools: Default::default(),
        };
        app.follow_player();
        app.build_screens()?;
        app.sync_tray();
        app.sync_notifications();
        app.icon = TrayIcon::new(tray_labels()).map_err(|e| warn!("tray icon: {e}")).ok();
        if !try_mode {
            let rolled_back = updater::start(&settings, dir);
            // The offer of the last run is known at once.
            app.receive_update();
            if rolled_back {
                app.report_rollback();
            }
        }
        app.pill = crate::shell::pill_window::PillWindow::new(dir).map_err(|e| warn!("pill input: {e}")).ok();
        app.spotlight = Some(crate::shell::spotlight::Spotlight::new(
            &app.gfx,
            &app.theme,
            dir,
            settings.spotlight_compact,
            primary_monitor(),
        )?);
        app.bind_keys();
        crate::shell::downloads::app().follow(dir, &settings);
        if !try_mode {
            let recorder = app.actions.recorder_handle();
            app.dialogs.sync_recorder(&settings, || recorder.clone());
            // Audio that grew too old while Echo was closed.
            if settings.recorder_keep_audio_days > 0 {
                if let Err(e) = recorder.cleanup_audio(settings.recorder_keep_audio_days) {
                    warn!("recordings: cleanup: {e}");
                }
            }
            if !settings.setup_completed || crate::setup::needs_install(try_mode) {
                uiloop::post(Event::OpenDialog(Dialog::Wizard));
            } else if mode.surfaces().chat_at_start {
                uiloop::post(Event::ChatShow { anchor: None, toggle: false });
            }
        }
        Ok(app)
    }

    /// Entry point for the pill's "Open in chat": a new chat with the question and its answer.
    fn open_chat_with(&mut self, prompt: &str, answer: &str) {
        self.open_chat(None, false);
        if let Some(chat) = &mut self.chat {
            chat.open_exchange(prompt, answer);
        }
    }

    /// "Open in chat" of the recorder popup.
    fn open_recording_chat(&mut self, id: &str) {
        let service = self.actions.recorder_handle();
        match crate::shell::recorder_chat::ensure(&self.chat_dir, &service, id) {
            Ok(chat_id) => self.open_chat_session(&chat_id),
            Err(e) => warn!("recording chat: {e}"),
        }
    }

    fn open_chat_session(&mut self, id: &str) {
        self.open_chat(None, false);
        if let Some(chat) = &mut self.chat {
            chat.open_session(id);
        }
    }

    fn open_chat(&mut self, anchor: Option<(i32, i32)>, toggle: bool) {
        if toggle && self.chat.as_ref().is_some_and(|c| c.is_visible()) {
            if let Some(chat) = &mut self.chat {
                chat.hide();
            }
            return;
        }
        let Some(monitor) = self.screens.first().map(Screen::monitor).or_else(primary_monitor) else {
            return;
        };
        if self.chat.is_none() {
            match crate::shell::chat::Chat::new(&self.gfx, &self.chat_dir, self.settings.clone(), &self.chat_draft) {
                Ok(chat) => self.chat = Some(chat),
                Err(e) => error!("cannot open the chat: {e}"),
            }
        }
        if let Some(chat) = &mut self.chat {
            if popups::SpeedCard::needs_history(
                &self.data.layout,
                self.settings.hub_cards_8a.iter().any(|c| c.id == "speedtest"),
            ) {
                self.data.speed.sync_widget(&self.dir, unix_now());
            }
            self.actions.refresh(&mut self.data.actions);
            self.actions
                .hub_recorder(self.settings.hub_cards_8a.iter().any(|c| c.id == "recorder"), &mut self.data.actions);
            chat.show(&self.gfx, &self.theme, monitor, anchor, &self.data);
        }
    }

    /// Parity with Echo 0.50: a bar on the primary monitor only, one `Screen` per bar.
    fn build_screens(&mut self) -> Result<()> {
        self.bar_drops.clear();
        self.clip.close();
        self.screens.clear();
        self.notif_screen = None;
        // The window that shows voice mode goes away with the screens.
        self.voice.cancel();
        if let Some(p) = &mut self.pill {
            p.close();
        }
        self.scheduler = Scheduler::new();
        let wanted = self.mode.surfaces().bar;
        for monitor in monitors::enumerate().into_iter().filter(|m| m.primary && wanted) {
            info!("screen: {monitor:?}");
            let mut screen = Screen::new(&self.gfx, monitor, &self.config, &self.theme)?;
            screen.show_page(self.data.layout.main_screen.max(0) as usize);
            screen.set_editing(self.data.edit.is_some());
            let index = self.screens.len();
            for kind in [IslandKind::Bar, IslandKind::Panel, IslandKind::Notif] {
                self.scheduler.register((index, kind), kind.topics());
            }
            self.bar_drops.extend(self.clip.bar_drop(screen.id()));
            self.screens.push(screen);
        }
        if self.screens.is_empty() && wanted {
            warn!("no primary monitor, waiting for a display change");
        }
        if let Some(s) = &mut self.spotlight {
            s.set_monitor(primary_monitor());
        }
        self.scheduler.mark(LAYOUT | CLOCK);
        Ok(())
    }

    /// The clipboard window, on everything or on the shelf, at its button when that is where it was asked for.
    fn show_clipboard(&mut self, shelf: bool, index: Option<usize>) {
        let anchor = index.and_then(|i| self.screens.get(i)).and_then(|s| s.button_anchor(&Msg::Clipboard { shelf }));
        self.close_menus();
        self.clip.fields = self.typed_windows();
        self.clip.toggle(&self.gfx, &self.theme, shelf, anchor);
    }

    /// Windows of ours with a field in use that are not ordinary windows.
    fn typed_windows(&self) -> Vec<isize> {
        let bar = self.pill.as_ref().is_some_and(|p| p.keyboard_wanted());
        let bars = self.screens.iter().map(Screen::id).filter(|_| bar);
        let pill = self.pill.as_ref().and_then(|p| p.field_id());
        bars.chain(pill).chain(self.spotlight.as_ref().and_then(|s| s.open_id())).collect()
    }

    fn sync_bar_drops(&self) {
        for (drop, screen) in self.bar_drops.iter().zip(&self.screens) {
            let shelf = screen.button_anchor(&Msg::Clipboard { shelf: true });
            drop.set_spots(screen.pill_place().into_iter().chain(shelf).map(|(r, _)| r).collect());
            drop.set_pin_area(screen.pin_area());
        }
    }

    fn clear_pin_drag(&mut self) {
        if let Some(id) = self.pin_drag.take().and_then(|d| d.icon) {
            self.data.images.remove(&id);
        }
    }

    fn optimistic_pin(
        &mut self,
        targets: &[echo_core::app_menu::PinTarget],
        at: Option<usize>,
        mut drag: Option<PinDrag>,
    ) {
        let Some(pos) = at else {
            if let Some(id) = drag.and_then(|d| d.icon) {
                self.data.images.remove(&id);
            }
            return;
        };
        let pinned_len = self.groups.iter().take_while(|g| g.pinned).count();
        let mut insert_at = pos.min(pinned_len);
        for (idx, target) in targets.iter().enumerate() {
            if let Some(old) = self.groups.iter().position(|g| echo_core::apps::same_app(&g.identity, &target.identity))
            {
                let mut group = self.groups.remove(old);
                let mut btn = self.data.apps.remove(old);
                group.pinned = true;
                btn.pinned = true;
                if old < insert_at {
                    insert_at -= 1;
                }
                let at_idx = insert_at.min(self.groups.len());
                if idx == 0 {
                    if let Some(id) = btn.icon {
                        for s in &mut self.screens {
                            s.land_app_icon(id);
                        }
                    }
                    if let Some(id) = drag.as_mut().and_then(|d| d.icon.take()) {
                        self.data.images.remove(&id);
                    }
                }
                self.groups.insert(at_idx, group);
                self.data.apps.insert(at_idx, btn);
            } else {
                let mut icon = None;
                if idx == 0 {
                    if let Some(mut d) = drag.take() {
                        if let (Some(id), Some(bmp)) = (d.icon.take(), d.bitmap.take()) {
                            self.app_icons.adopt(bmp, id);
                            for s in &mut self.screens {
                                s.land_app_icon(id);
                            }
                            icon = Some(id);
                        } else if let Some(id) = d.icon.take() {
                            self.data.images.remove(&id);
                        }
                    }
                }
                let at_idx = insert_at.min(self.groups.len());
                self.groups.insert(
                    at_idx,
                    AppGroup {
                        key: target.identity.key(),
                        identity: target.identity.clone(),
                        name: target.name.clone(),
                        launch_target: target.launch_target.clone(),
                        pinned: true,
                        ..Default::default()
                    },
                );
                self.data.apps.insert(
                    at_idx,
                    AppButton {
                        key: target.identity.key(),
                        name: target.name.clone(),
                        icon,
                        pinned: true,
                        active: false,
                        running: false,
                        attention: false,
                        windows: Vec::new(),
                    },
                );
            }
            insert_at += 1;
        }
        if let Some(id) = drag.and_then(|d| d.icon) {
            self.data.images.remove(&id);
        }
    }

    fn sync_clipboard(&mut self) {
        use crate::shell::clip::Effect;
        use crate::shell::view::AppDropPreview;
        use echo_core::bar_edit::place::AppSlot;
        self.sync_bar_drops();
        if let Some(worker) = &self.worker {
            for preview in worker.preview_rx.try_iter() {
                let Some(drag) = &mut self.pin_drag else { continue };
                if preview.gen != drag.gen {
                    continue;
                }
                drag.target = preview.target;
                drag.bitmap = preview.icon.clone();
                if let Some(bmp) = preview.icon {
                    let id = echo_ui::ImageId(self.next_image);
                    self.next_image = self.next_image.wrapping_add(1);
                    self.data.images.insert(id, echo_gfx::Image::from_pbgra(bmp.width, bmp.height, bmp.bgra.clone()));
                    if let Some(old) = drag.icon.replace(id) {
                        self.data.images.remove(&old);
                    }
                    if let Some(p) = &mut self.data.app_drop {
                        p.icon = Some(id);
                        if let Some(t) = &drag.target {
                            p.name = t.name.clone();
                        }
                        self.scheduler.mark(DATA);
                    }
                }
            }
        }
        let mut over = None;
        let mut dropped = None;
        let mut any_left = false;
        let mut entered: Option<std::path::PathBuf> = None;
        for (idx, drop) in self.bar_drops.iter().enumerate() {
            if drop.take_own() {
                self.clip.shelve_dragged();
            }
            if drop.take_pin_left() {
                any_left = true;
            }
            if let Some(files) = drop.take_pin_enter().filter(|_| entered.is_none()) {
                entered = files.into_iter().next();
            }
            if let Some(pos) = drop.pin_over() {
                over = Some((idx, pos.0, pos.1));
            }
            if let Some(pin) = drop.take_pin_drop() {
                dropped = Some((idx, pin.x, pin.y, pin.files));
            }
        }
        if let Some(path) = entered {
            self.clear_pin_drag();
            self.pin_preview_gen += 1;
            let gen = self.pin_preview_gen;
            if let Some(worker) = &self.worker {
                worker.load_preview(gen, path);
            }
            self.pin_drag = Some(PinDrag { gen, target: None, icon: None, bitmap: None, gap: None });
        }
        if let Some((idx, x, y, pin_files)) = dropped {
            self.data.app_drop = None;
            let drag = self.pin_drag.take();
            let prev_gap = drag.as_ref().and_then(|d| d.gap);
            let at = self.screens.get(idx).and_then(|s| s.pin_slot_at(x, y, prev_gap));
            let mut targets = Vec::new();
            for path in pin_files {
                let Some(pin) = echo_platform::windows::pins::pin_from_file(&path) else { continue };
                let dup = targets
                    .iter()
                    .any(|t: &echo_core::app_menu::PinTarget| echo_core::apps::same_app(&t.identity, &pin.identity));
                if !dup {
                    targets.push(pin);
                }
            }
            if targets.is_empty() {
                if let Some(id) = drag.as_ref().and_then(|d| d.icon) {
                    self.data.images.remove(&id);
                }
                self.scheduler.mark(DATA);
            } else {
                let windows_pins = self.windows_pins.clone();
                let saved = app_actions::save_layout(&self.dir, |s| {
                    echo_core::bar_apps::pin_at(s, &windows_pins, &targets, at);
                });
                if saved.is_some() {
                    self.optimistic_pin(&targets, at, drag);
                    self.take_layout(saved);
                } else {
                    if let Some(id) = drag.as_ref().and_then(|d| d.icon) {
                        self.data.images.remove(&id);
                    }
                    self.scheduler.mark(DATA);
                }
            }
        } else if let Some((idx, x, y)) = over {
            let prev_gap = self.pin_drag.as_ref().and_then(|d| d.gap);
            let next_gap = self.screens.get(idx).and_then(|s| s.pin_slot_at(x, y, prev_gap));
            if let Some(drag) = &mut self.pin_drag {
                drag.gap = next_gap;
                let next_drop = next_gap.map(|gap| AppDropPreview {
                    slot: AppSlot::Insert(gap),
                    icon: drag.icon,
                    name: drag.target.as_ref().map_or_else(String::new, |t| t.name.clone()),
                });
                if self.data.app_drop != next_drop {
                    self.data.app_drop = next_drop;
                    self.scheduler.mark(DATA);
                }
            }
        } else if any_left {
            self.clear_pin_drag();
            if self.data.app_drop.take().is_some() {
                self.scheduler.mark(DATA);
            }
        }
        for effect in self.clip.update(&self.gfx, &self.theme, &mut self.data) {
            match effect {
                Effect::Hinted => {
                    match settings_store::update(&self.dir, |s| s.clipboard_history_intro = intro::DONE.into()) {
                        Ok(settings) => self.settings.clipboard_history_intro = settings.clipboard_history_intro,
                        Err(e) => warn!("clipboard history: {e}"),
                    }
                }
                Effect::Settings => self.open_dialog(Dialog::Settings),
                Effect::TurnOn => {
                    if let Err(e) = settings_store::update(&self.dir, |s| s.clipboard_history_enabled = true) {
                        warn!("clipboard history: {e}");
                    }
                    self.apply_settings();
                }
                Effect::Attach(files) => {
                    self.open_chat(None, false);
                    if let Some(chat) = &mut self.chat {
                        chat.attach(files);
                    }
                }
                Effect::Notice(text) if self.screens.is_empty() => {
                    let _ = echo_platform::notify::show("Echo", &text, || {});
                }
                Effect::Notice(text) => {
                    let now = self.started.elapsed();
                    self.data.pill.notifications.push(notify(actions::Notice(text), now));
                    self.scheduler.mark(DATA);
                }
            }
        }
        let now = self.clip.bar(self.bar_drops.iter().find_map(|d| d.over()));
        if now != self.data.clip {
            self.data.clip = now;
            self.scheduler.mark(DATA);
        }
    }

    /// The newest copy on the pill: comes, stays while pointed at, goes.
    fn sync_card(&mut self) {
        use echo_core::clip::card::Facts;
        let now = self.started.elapsed();
        self.data.now = now;
        if self.clip.take_card_drag() {
            self.screens.iter_mut().for_each(Screen::forget_press);
            self.drop_card();
        }
        let first = self.screens.first();
        let input = self.pill.as_ref().is_some_and(|p| p.input_open() || p.covers_pill());
        let facts = Facts {
            show: Default::default(),
            taken: input || self.voice.active() || crate::shell::view::pill_taken(&self.data),
            fullscreen: first.is_none_or(Screen::is_fullscreen),
            seen: first.is_some_and(|s| s.pill_place().is_some()),
            motion: !echo_gfx::motion_prefs().reduced,
        };
        let on_card = first.is_some_and(Screen::on_card);
        let news = self.clip.sync_card(facts, on_card, now, &mut self.data);
        if let Some(screen) = self.screens.first_mut() {
            // Typing or an answer took the pill: nothing lands there any more.
            if self.data.clip_card.is_none() {
                screen.end_flight(true);
            }
            match &self.data.clip_card {
                Some(card) if news.fly => _ = screen.fly(&self.gfx, &self.theme, card),
                None if screen.card_open() => {
                    screen.close_panel();
                    self.scheduler.mark(PANEL);
                }
                Some(_) if news.preview && !screen.busy() => {
                    screen.open_panel(PanelKind::Card);
                    self.scheduler.mark(PANEL);
                }
                _ => {}
            }
        }
        if news.changed {
            self.scheduler.mark(DATA | PANEL);
        }
    }

    fn drop_card(&mut self) {
        if self.clip.end_card(&mut self.data) {
            self.scheduler.mark(DATA | PANEL);
        }
        if let Some(s) = self.screens.iter_mut().find(|s| s.card_open()) {
            s.close_panel();
        }
    }

    fn card_message(&mut self, index: usize, msg: crate::shell::clip::pill::CardMsg) {
        use crate::shell::clip::pill::CardMsg;
        let entry = self.data.clip_card.as_ref().map(|c| (c.which, c.entry.id));
        if self.clip.card_message(msg, &self.data) {
            let anchor = self.screens.get(index).and_then(Screen::pill_place);
            self.drop_card();
            if let (CardMsg::Open, Some(spot)) = (msg, entry) {
                let shelf = spot.0 == echo_platform::clip::Which::Shelf;
                self.clip.close();
                self.clip.toggle(&self.gfx, &self.theme, shelf, anchor);
                self.clip.choose(spot);
            }
        }
    }

    fn close_menus(&mut self) {
        if self.screens.iter_mut().fold(false, |closed, s| s.close_menu() | closed) {
            self.data.menu = None;
            self.jump_list = None;
            self.scheduler.mark(PANEL);
        }
    }

    fn toggle_spotlight(&mut self, index: Option<usize>, requested: Instant) {
        self.close_menus();
        if self.screens.iter_mut().fold(false, |closed, s| s.close_dismissible() | closed) {
            self.scheduler.mark(PANEL);
        }
        if let Some(s) = &mut self.spotlight {
            s.set_pinned(self.groups.iter().filter(|g| g.pinned).map(|g| g.identity.clone()).collect());
            let monitor = index.and_then(|i| self.screens.get(i)).map(Screen::monitor);
            s.toggle(&self.gfx, &self.theme, requested, monitor);
        }
    }

    /// The focus went somewhere: popups close as in Echo 0.50.
    fn focus_moved(&mut self) {
        use echo_core::bar_focus::Front;
        let id = echo_platform::windows::info::foreground();
        let ours = self.screens.iter().find_map(|s| s.front(id as isize));
        // Win+Space shows the language picker for a moment.
        let picker = || echo_platform::windows::info::is_language_picker(id);
        let front = if id == 0 {
            Front::Ours
        } else {
            ours.unwrap_or_else(|| if picker() { Front::Ours } else { Front::Other })
        };
        if !self.tray.as_ref().is_some_and(BarTray::menu_open) {
            self.screens.iter_mut().for_each(Screen::tray_menu_closed);
        }
        let work = Actions::aliases_busy(&self.data.actions);
        if self.screens.iter_mut().fold(false, |closed, s| s.focus_moved(front, work) | closed) {
            self.data.menu = None;
            self.jump_list = None;
            self.scheduler.mark(PANEL);
        }
    }

    /// The pill's field closes when the user goes to another program or to the chat, which is typed
    /// into itself.
    fn follow_pill_focus(&mut self) {
        use echo_core::blur_hide::Front;
        use echo_platform::windows::info;
        let Some(pill) = self.pill.as_mut().filter(|p| p.input_open()) else { return };
        let id = info::foreground();
        let front = match () {
            () if pill.hwnd_id() == Some(id as isize) => Front::Here,
            () if self.screens.iter().any(|s| s.owns(id as isize)) => Front::Here,
            () if info::is_language_picker(id) => Front::Picker,
            () if self.chat.as_ref().is_some_and(|c| c.in_front()) => Front::Other,
            () if id != 0 && info::window_pid(id) == std::process::id() => Front::Ours,
            () => Front::Other,
        };
        let held = self.tray.as_ref().is_some_and(BarTray::menu_open);
        pill.follow_focus(front, held, self.started.elapsed());
    }

    fn bind_keys(&mut self) {
        // The old hook must be gone before the new one starts.
        self._keys = None;
        let (keys, told) = start_keys(&self.hotkeys, self.try_mode);
        self._keys = keys;
        let now = self.started.elapsed();
        for text in told {
            self.data.pill.notifications.push(notify(actions::Notice(text), now));
            self.scheduler.mark(DATA);
        }
    }

    fn summon_bar(&mut self) {
        let now = self.started.elapsed().as_millis() as u32;
        let mut cx = Context { gfx: &self.gfx, theme: &self.theme, data: &mut self.data };
        self.screens.iter_mut().for_each(|s| s.summon(&mut cx, now));
    }

    /// An auto-hiding bar is on screen only while something needs it.
    fn sync_visibility(&mut self) {
        use echo_platform::windows::info;
        let now = self.started.elapsed().as_millis() as u32;
        let raise = echo_core::bar_focus::Raise {
            pill_input: self.pill.as_ref().is_some_and(|p| p.input_open() || p.covers_pill()),
            voice: self.voice.active(),
            assistant: self.chat.as_ref().is_some_and(|c| c.in_front()),
            menu: self.tray.as_ref().is_some_and(|t| t.menu_open()),
            desktop: matches!(info::class_name(info::foreground()).as_str(), "Progman" | "WorkerW"),
            ..Default::default()
        };
        let below = self.pill.as_ref().and_then(|p| p.hwnd_id());
        for screen in &mut self.screens {
            let changed = screen.sync_visibility(raise, below, now);
            self.scheduler.mark(changed);
        }
    }

    fn sync_media_window(&mut self) {
        let title = self.data.actions.music.as_ref().map_or("", |m| m.title.as_str());
        let fg = echo_platform::windows::info::foreground();
        let next = (!self.actions.player.is_empty() && self.data.actions.music.is_some())
            .then(|| echo_core::bar_actions::match_player_window(&self.actions.player, title, &self.groups, fg))
            .flatten()
            .map(|(_, win_id)| win_id);
        if self.data.media_window != next {
            self.data.media_window = next;
            self.scheduler.mark(PANEL);
        }
    }

    fn open_dialog(&mut self, which: Dialog) {
        self.close_menus();
        if which == Dialog::Update {
            return self.open_update(None);
        }
        // Settings open inside the chat window.
        if which == Dialog::Settings {
            self.open_chat(None, false);
            let dir = self.dir.clone();
            if let Some(chat) = &mut self.chat {
                chat.open_settings(|| crate::shell::dialogs::settings_page(&dir));
            }
            return;
        }
        // So do the recordings.
        if which == Dialog::Recordings {
            self.dialogs.set_recorder(self.actions.recorder_handle());
            self.open_chat(None, false);
            if let Some(chat) = &mut self.chat {
                chat.open_recordings(|| self.dialogs.recordings_page());
            }
            return;
        }
        if let Some(monitor) = monitors::enumerate().into_iter().find(|m| m.primary) {
            self.dialogs.open(&self.gfx, which, monitor, self.try_mode);
        }
        // The setup did not open, so there is nothing to wait for.
        if self.clip_held && !self.dialogs.wizard_open() {
            self.apply_settings();
        }
    }

    fn receive_update(&mut self) {
        let status = updater::status();
        if status == self.update {
            return;
        }
        let before = std::mem::replace(&mut self.update, status);
        // The exe is already swapped; the handover waits for us to leave.
        if self.update.work == Work::Restarting {
            echo_platform::msgwin::request_quit(0);
        }
        let available = self.update.offer.is_some();
        if self.data.pill.update_available != available {
            self.data.pill.update_available = available;
            self.label_tray_icon();
            self.scheduler.mark(DATA);
        }
        let failed = matches!(self.update.work, Work::InstallFailed(_)) && before.work.is_installing();
        if self.refresh_update_card() {
            return;
        }
        if failed && !self.dialogs.update_open() {
            self.tell_news(tr("Echo was not updated"), tr("Click to see why"), popups::update::Shown::Offer);
        }
    }

    fn label_tray_icon(&self) {
        if let Some(icon) = &self.icon {
            let update = self.data.pill.update_available.then(|| tr("Update Echo").to_string());
            icon.set_labels(tray_labels(), update);
        }
    }

    /// Brings the open card up to date; false when it is not open at the pill.
    fn refresh_update_card(&mut self) -> bool {
        let open = self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Update));
        if open {
            self.data.update.refresh(&self.gfx, &self.theme);
            self.scheduler.mark(PANEL);
        }
        open
    }

    /// The update card at the pill, or in a window of its own when no bar can show it.
    fn open_update(&mut self, shown: Option<popups::update::Shown>) {
        use popups::update::Shown;
        let offer = self.update.offer.is_some();
        let shown = shown.unwrap_or(if offer { Shown::Offer } else { Shown::Installed });
        // Seen is told.
        match updater::news() {
            Some(n @ News::Available(_)) if shown == Shown::Offer => updater::told(&n),
            Some(n @ News::Installed(_)) if shown == Shown::Installed => updater::told(&n),
            _ => {}
        }
        if let Some((text, _)) = self.data.news.take() {
            self.data.pill.notifications.retain(|n| n.text != text);
            self.scheduler.mark(DATA);
        }
        let open = self.screens.iter().position(|s| s.tool_popup() == Some(PanelKind::Update));
        self.close_menus();
        if let Some(screen) = open.and_then(|i| self.screens.get_mut(i)) {
            screen.close_panel();
            self.scheduler.mark(PANEL);
            return;
        }
        let place = self.screens.iter().position(|s| !s.is_fullscreen()).filter(|_| self.data.edit.is_none());
        if let Some(index) = place {
            self.dialogs.close_update();
            self.summon_bar();
            self.data.update.open(shown);
            self.data.update.refresh(&self.gfx, &self.theme);
            self.screens[index].open_panel(PanelKind::Update);
            self.scheduler.mark(PANEL);
        } else if let Some(monitor) = primary_monitor() {
            self.dialogs.open_update(&self.gfx, shown, monitor);
        }
    }

    /// Two lines on the pill that open the update card, or a Windows notification where the pill
    /// has no room for them.
    fn tell_news(&mut self, title: &str, detail: &str, shown: popups::update::Shown) {
        if self.pill_reads() {
            let text = format!("{title}\n{detail}");
            let expires_at = self.started.elapsed() + NEWS_FOR;
            self.data.pill.notifications.push(echo_core::pill::Notification { text: text.clone(), expires_at });
            self.data.news = Some((text, shown));
            self.scheduler.mark(DATA);
        } else {
            let _ = echo_platform::notify::show(title, detail, || uiloop::post(Event::OpenDialog(Dialog::Update)));
        }
    }

    /// The pill is in sight and wide enough for words.
    fn pill_reads(&self) -> bool {
        let anchor = self.screens.iter().find_map(Screen::pill_anchor);
        anchor.is_some_and(|a| a.pill.width() as f32 / a.scale >= 120.0)
            && self.screens.iter().any(|s| s.pill_place().is_some())
    }

    fn moment(&self) -> Moment {
        Moment {
            bar: !self.screens.is_empty(),
            fullscreen: self.screens.iter().any(Screen::is_fullscreen),
            user_state: echo_platform::notify::user_state(),
            recording: updater::recording(),
            in_call: crate::shell::recordings::calls::in_call(),
            busy: self.data.edit.is_some() || self.pill.as_ref().is_some_and(|p| p.input_open() || p.covers_pill()),
            pill: echo_core::pill::pill_state(&self.data.pill, self.data.now).kind(),
        }
    }

    /// Tells once that a version is there or was installed, at the first suitable moment.
    fn sync_news(&mut self) {
        let recording = self.actions.recording_activity().is_active() || self.voice.active();
        if recording != updater::recording() {
            updater::set_recording(recording);
            self.refresh_update_card();
        }
        let news = updater::news();
        let Some(at) = self.news_due(news.is_some()) else { return };
        if self.started.elapsed() < at {
            return;
        }
        // A bar that hides shows its pill sooner or later.
        self.news_hidden = self.screens.iter().any(|s| s.pill_anchor().is_none() && !s.pill_away(&self.data));
        if self.news_hidden {
            return;
        }
        self.news_at = self.started.elapsed() + NEWS_RETRY;
        if !self.moment().suits() {
            return;
        }
        let Some(news) = news else { return self.tell_clipboard() };
        updater::told(&news);
        let shown = match news {
            News::Available(_) => popups::update::Shown::Offer,
            News::Installed(_) => popups::update::Shown::Installed,
        };
        let (title, detail) = news_text(&news);
        self.tell_news(&title, detail, shown);
    }

    fn clip_news(&self, update: bool) -> Option<(Notice, Duration)> {
        clip_news_at(&self.settings, self.clip.copied(), self.try_mode, update, self.news_at)
            .filter(|_| !self.clip_told)
    }

    /// When there is something to tell, if anything; `update`: about Echo itself.
    fn news_due(&self, update: bool) -> Option<Duration> {
        if update {
            Some(self.news_at)
        } else {
            self.clip_news(false).map(|(_, at)| at)
        }
    }

    /// The history is there, or can be: told once, unless something of ours is being looked at.
    fn tell_clipboard(&mut self) {
        let Some((notice, _)) = self.clip_news(false) else { return };
        let looking = self.data.clip_card.is_some()
            || self.clip.is_open()
            || self.dialogs.wizard_open()
            || self.dialogs.update_open()
            || self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Update));
        if looking {
            return;
        }
        self.clip_told = true;
        if !intro::take(&self.dir, notice) {
            return;
        }
        self.settings.clipboard_history_intro = settings_store::load(&self.dir).0.clipboard_history_intro;
        let (title, detail) = crate::shell::clip::choice::notice_text(notice);
        if self.pill_reads() {
            let text = format!("{title}\n{detail}");
            let expires_at = self.started.elapsed() + NEWS_FOR;
            self.data.pill.notifications.push(echo_core::pill::Notification { text: text.clone(), expires_at });
            self.data.clip_news = Some(text);
            self.scheduler.mark(DATA);
        } else {
            let _ = echo_platform::notify::show(title, detail, || uiloop::post(Event::OpenDialog(Dialog::Clipboard)));
        }
    }

    fn report_rollback(&mut self) {
        let text = match &self.update.failed {
            Some(v) => tr_args("Echo {version} did not start; the previous version is back", &[("version", v)]),
            None => tr("The update failed to start; the previous version is back").into(),
        };
        if self.screens.is_empty() {
            let _ = echo_platform::notify::show("Echo", &text, || {});
        }
        self.data.pill.notifications.push(notify(actions::Notice(text), self.started.elapsed()));
    }

    fn retranslate_weather(&mut self, lang: &str) {
        if let Some(now) = &mut self.data.weather_card.now {
            let (chip, detail, tooltip) = crate::shell::weather::retranslate(now, lang);
            self.data.weather = Some(chip);
            self.data.weather_detail = Some(detail);
            self.data.weather_tooltip = Some(tooltip);
        }
    }

    fn sync_language(&mut self) {
        let lang = echo_core::i18n::language();
        if lang == self.language {
            return;
        }
        self.language = lang;
        let lang_code = if lang == echo_core::i18n::Language::Uk { "uk" } else { "en" };
        self.retranslate_weather(lang_code);
        if let Some((old_text, shown)) = &mut self.data.news {
            let news = match *shown {
                popups::update::Shown::Offer => self.update.offer.as_ref().map(|m| News::Available(m.version.clone())),
                popups::update::Shown::Installed => Some(News::Installed(
                    self.update.installed.as_ref().map_or(env!("CARGO_PKG_VERSION"), |m| m.version.as_str()).into(),
                )),
            };
            if let Some(news) = news {
                let (title, detail) = news_text(&news);
                let next_text = format!("{title}\n{detail}");
                for item in &mut self.data.pill.notifications {
                    if item.text == *old_text {
                        item.text = next_text.clone();
                    }
                }
                *old_text = next_text;
            }
        }
        self.actions.refresh(&mut self.data.actions);
        self.clip.close();
        self.sources.refresh_quotas();
        if !matches!(self.settings.news_language.as_str(), "uk" | "en") {
            self.tools.reset_news();
        }
        if let Some(s) = &mut self.spotlight {
            s.appearance_changed();
        }
        if let Some(p) = &mut self.pill {
            p.refresh_language();
        }
        if let Some(chat) = &mut self.chat {
            chat.refresh_language();
        }
        self.screens.iter_mut().for_each(Screen::appearance_changed);
        self.label_tray_icon();
        self.dialogs.invalidate();
        self.refresh_update_card();
        self.scheduler.mark(DATA | LAYOUT | PANEL | CLOCK | NOTIF);
    }

    /// Takes over what the settings windows (or Windows itself) changed.
    fn apply_settings(&mut self) {
        if self.dialogs.leaving() {
            return;
        }
        let _frame = crate::shell::perf::Frame::start("apply-settings");
        let settings = settings_store::load(&self.dir).0;
        if !self.dialogs.wizard_open() {
            services::apply_language(&settings.language);
        }
        crate::shell::downloads::app().follow(&self.dir, &settings);
        if !self.try_mode {
            self.dialogs.sync_recorder(&settings, || self.actions.recorder_handle());
        }
        let choice = theme_choice(services::theme_id(&settings), &self.look);
        let recolor = choice != theme_choice(&self.theme_id, &self.look);
        self.theme_id = services::theme_id(&settings).to_string();
        if recolor {
            self.theme = crate::shell::look::theme(choice);
            if let Some(s) = &mut self.spotlight {
                if let Err(e) = s.set_theme(&self.gfx, &self.theme) {
                    warn!("Spotlight theme: {e}");
                }
            }
            if let Err(e) = self.build_screens() {
                error!("cannot rebuild the screens: {e}");
            }
        }
        if let Some(s) = &mut self.spotlight {
            s.appearance_changed();
        }
        self.screens.iter_mut().for_each(Screen::appearance_changed);
        self.actions.set_settings(&settings);
        updater::configure(&settings);
        if settings.bar_layout != self.bar_layout {
            self.actions.apply(&settings, &mut self.data.actions, &mut self.data.images, self.icon_px);
            self.bar_layout = settings.bar_layout.clone();
            self.data.layout = settings.bar_layout.clone();
            self.push_layout(&settings.bar_layout);
            self.configure_bar();
        }
        let lang_changed = settings.language != self.settings.language;
        let city_or_units_changed = (&settings.default_city, &settings.weather_units)
            != (&self.settings.default_city, &self.settings.weather_units);
        let weather_changed = city_or_units_changed || lang_changed;
        if weather_changed {
            if let Some(old) = self.weather.take() {
                old.abandon();
            }
            self.weather = crate::shell::weather::WeatherWorker::start(
                &self.dir,
                settings.default_city.clone(),
                settings.weather_units.clone(),
                settings.language.clone(),
            )
            .map_err(|e| warn!("weather worker: {e}"))
            .ok();
            if city_or_units_changed {
                self.data.weather = None;
                self.data.weather_detail = None;
                self.data.weather_tooltip = None;
                self.data.weather_card.now = None;
                self.weather_preserve_on_error = false;
            } else if self.data.weather_card.now.is_some() {
                self.retranslate_weather(&settings.language);
                self.weather_preserve_on_error = true;
            }
            self.weather_due = Due::default();
        }
        let rate_changed =
            (&settings.currency_provider, &settings.currency_base, &settings.currency_quote, &settings.currency_pairs)
                != (
                    &self.settings.currency_provider,
                    &self.settings.currency_base,
                    &self.settings.currency_quote,
                    &self.settings.currency_pairs,
                );
        let crypto_changed = (&settings.crypto_coin, &settings.crypto_quote, &settings.crypto_coins)
            != (&self.settings.crypto_coin, &self.settings.crypto_quote, &self.settings.crypto_coins);
        if rate_changed {
            (self.data.readings.rate, self.data.readings.rate_failed) = (None, None);
        }
        if crypto_changed {
            (self.data.readings.crypto, self.data.readings.crypto_failed) = (None, None);
        }
        if weather_changed || rate_changed || crypto_changed {
            self.feeds.network_back();
        }
        if rate_changed || crypto_changed || settings.gemini_model != self.settings.gemini_model {
            let old = std::mem::replace(&mut self.sources, Sources::system(&self.dir, settings.clone()));
            old.abandon();
        } else if lang_changed {
            self.sources.refresh_quotas();
        }
        if settings.news_language != self.settings.news_language
            || (lang_changed && !matches!(settings.news_language.as_str(), "uk" | "en"))
        {
            self.tools.reset_news();
        }
        if lang_changed {
            self.actions.refresh(&mut self.data.actions);
        }
        // The chat must see privacy and provider changes without a restart.
        if let Some(chat) = &mut self.chat {
            chat.set_settings(&settings);
        }
        self.settings = settings;
        self.follow_player();
        self.label_tray_icon();
        self.refresh_update_card();
        self.set_mode(ShellMode::effective(&self.settings, self.try_mode));
        // The taskbar follows once the bar is built or gone.
        if let Some(sink) = &mut self.shell_mode {
            sink(self.mode.as_str());
        }
        self.clip_held &= intro::waits_for_setup(&self.settings, self.dialogs.wizard_open());
        self.clip.apply(&held_back(&self.settings, self.clip_held));
        self.sync_keys();
        self.sync_tray();
        self.sync_notifications();
        self.scheduler.mark(DATA | LAYOUT | PANEL | CLOCK);
    }

    fn sync_keys(&mut self) {
        let wanted = hotkeys(&held_back(&self.settings, self.clip_held), self.mode);
        if wanted == self.hotkeys {
            return;
        }
        self.hotkeys = wanted;
        self.bind_keys();
    }

    /// Switches between "Echo only", "bar + Echo" and "bar only" without a restart.
    fn set_mode(&mut self, mode: ShellMode) {
        let steps = switch_steps(self.mode, mode);
        if mode == self.mode {
            return;
        }
        info!("mode: {:?} -> {mode:?}", self.mode);
        self.mode = mode;
        for step in steps {
            match step {
                Step::HideChat => {
                    if let Some(chat) = &mut self.chat {
                        chat.hide();
                    }
                }
                Step::OpenBar => {
                    if let Err(e) = self.build_screens() {
                        // The taskbar follows the mode, so it stays where it is.
                        error!("cannot open the bar: {e}");
                        self.screens.clear();
                        self.mode = ShellMode::Assistant;
                        match settings_store::update(&self.dir, |s| s.shell_mode = ShellMode::Assistant.as_str().into())
                        {
                            Ok(settings) => self.settings = settings,
                            Err(e) => warn!("cannot save the mode: {e}"),
                        }
                        return;
                    }
                }
                Step::CloseBar => {
                    self.close_menus();
                    self.data.edit = None;
                    self.data.menu = None;
                    if let Err(e) = self.build_screens() {
                        error!("cannot close the bar: {e}");
                    }
                    // The notification area goes back to Explorer before its taskbar shows.
                    self.sync_tray();
                    self.sync_notifications();
                }
                Step::ShowChat => self.open_chat(None, false),
            }
        }
    }

    fn push_layout(&mut self, layout: &settings::BarLayout) {
        self.layout_gen += 1;
        if let Some(worker) = &self.worker {
            worker.set_layout(self.layout_gen, layout);
        }
    }

    fn receive_apps(&mut self) {
        let Some(worker) = &self.worker else {
            return;
        };
        let Some(snapshot) = worker.rx.try_iter().last() else {
            return;
        };
        if snapshot.layout_gen < self.layout_gen {
            return;
        }
        self.windows_pins = snapshot.windows_pins;
        let ids = self.app_icons.update(&mut self.data.images, snapshot.icons, &mut self.next_image);
        self.data.apps = snapshot
            .groups
            .iter()
            .zip(ids)
            .map(|(g, image)| AppButton {
                key: g.key.clone(),
                name: g.name.clone(),
                icon: image,
                pinned: g.pinned,
                active: g.active,
                running: g.running,
                attention: g.attention,
                windows: g.windows.iter().map(|w| (w.id, w.title.clone())).collect(),
            })
            .collect();
        self.groups = snapshot.groups;
        if let Some(s) = &mut self.spotlight {
            s.set_pinned(self.groups.iter().filter(|g| g.pinned).map(|g| g.identity.clone()).collect());
        }
        self.sync_media_window();
        self.scheduler.mark(DATA | PANEL);
    }

    fn receive_jump_list(&mut self) {
        let Some(items) = self.jump_list.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.jump_list = None;
        let Some(menu) = &mut self.data.menu else { return };
        if let Some(group) = self.groups.iter().find(|g| g.key == menu.key) {
            app_actions::fill_menu(menu, group, &items, &self.data.layout);
            self.scheduler.mark(PANEL);
        }
    }

    /// The layout as it was just saved.
    fn take_layout(&mut self, saved: Option<settings::Settings>) {
        let Some(settings) = saved else { return };
        self.data.layout = settings.bar_layout.clone();
        self.bar_layout = settings.bar_layout.clone();
        self.push_layout(&settings.bar_layout);
        self.settings = settings;
        self.follow_player();
        self.sync_notifications();
        if let Some(chat) = &mut self.chat {
            chat.set_settings(&self.settings);
        }
        self.scheduler.mark(DATA | LAYOUT);
    }

    /// The music widget's player from the shared setting.
    fn follow_player(&mut self) {
        self.players.follow(&self.settings.hub_player, &mut self.data.actions.player);
    }

    fn player_open(&self) -> bool {
        self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Player))
    }

    /// Opens the player chooser at the music widget.
    fn choose_player(&mut self, index: usize, note: String) {
        if let Some(s) = self.screens.get_mut(index) {
            s.open_panel(PanelKind::Player);
        }
        self.players.opened(note, &mut self.data.actions.player, &mut self.data.images);
        self.scheduler.mark(DATA | PANEL);
    }

    fn player_message(&mut self, index: usize, msg: popups::PlayerMsg) {
        let choice = if let Some(player) = crate::shell::music_player::picked(&self.data.actions.player, msg) {
            Some(echo_core::hub::PlayerChoice::App(player))
        } else if msg == popups::PlayerMsg::Nothing {
            Some(echo_core::hub::PlayerChoice::Nothing)
        } else {
            None
        };
        if let Some(choice) = choice {
            let start = matches!(choice, echo_core::hub::PlayerChoice::App(_));
            let saved = app_actions::save_layout(&self.dir, |s| s.hub_player = choice);
            self.take_layout(saved);
            if let Some(s) = self.screens.get_mut(index) {
                s.close_panel();
            }
            if start {
                self.start_player(index);
            }
        } else if msg == popups::PlayerMsg::Open {
            self.start_player(index);
        } else if msg == popups::PlayerMsg::Close {
            // From the keyboard; the pointer's click is handled by the screen.
            if let Some(s) = self.screens.get_mut(index) {
                s.close_panel();
            }
        } else {
            self.data.actions.player.apply(msg);
        }
        self.scheduler.mark(DATA | PANEL);
    }

    /// Brings the chosen player up (or starts it), or shows the playing program / asks.
    fn start_player(&mut self, index: usize) {
        use echo_core::music_player::Click;
        let playing = self.data.actions.music.is_some().then_some(self.actions.player.as_str());
        let card = &mut self.data.actions.player;
        match echo_core::music_player::click(&card.choice, &self.groups, playing, card.starting) {
            Click::Choose => self.choose_player(index, String::new()),
            Click::Show(window) => {
                echo_platform::windows::actions::activate(window);
            }
            Click::Start => self.players.start(card),
            Click::Wait | Click::Nothing => {}
        }
    }

    /// What the player's threads found; a player that did not start brings the chooser up.
    fn receive_player(&mut self) {
        let open = self.player_open();
        let res = self.players.receive(&mut self.data.actions.player, &mut self.data.images, open);
        if res.changed {
            self.scheduler.mark(DATA | PANEL);
        }
        if res.missing {
            let saved = app_actions::save_layout(&self.dir, |s| s.hub_player = echo_core::hub::PlayerChoice::Unset);
            self.take_layout(saved);
        }
        if let Some(note) = res.failed {
            self.choose_player(0, note);
        }
    }

    fn quota_message(&mut self, index: usize, msg: crate::shell::quota_view::QuotaMsg) {
        use crate::shell::quota_view::QuotaMsg;
        match msg {
            QuotaMsg::Select(provider, window) => {
                let Some(id) = echo_core::bar_faces::QUOTA_IDS.get(usize::from(provider)) else { return };
                let saved = settings_store::update(&self.dir, |s| {
                    s.bar_layout.entries.iter_mut().filter(|e| e.id == *id).for_each(|e| e.window.clone_from(&window));
                });
                self.take_layout(saved.map_err(|e| warn!("cannot save the quota window: {e}")).ok());
            }
            QuotaMsg::Refresh(provider) => {
                self.sources.refresh(usize::from(provider));
                self.data.quota.busy = self.sources.refreshing();
            }
            QuotaMsg::Connect => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.open_dialog(Dialog::Settings);
                if let Some(chat) = &mut self.chat {
                    chat.show_claude_limits();
                }
            }
            QuotaMsg::Close => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
            }
        }
        self.scheduler.mark(PANEL);
    }

    /// The open popup counts down to the resets, so it repaints when the minute changes.
    fn quota_popup_open(&self) -> bool {
        self.screens.iter().any(|s| matches!(s.tool_popup(), Some(PanelKind::Quota(_))))
    }

    fn launch_group(&mut self, index: usize, group: usize) {
        let Some(g) = self.groups.get(group) else { return };
        if let Some(s) = self.screens.get_mut(index) {
            s.launching(&g.name);
            self.scheduler.mark(DATA);
        }
        app_actions::run_item(&self.dir, g, AppMenuAction::LaunchApp);
    }
    /// Spotlight's "Ask Echo": the pill answers, or the chat when no bar shows it.
    fn ask_echo(&mut self, prompt: String) {
        use echo_core::spotlight::{ask_target, AskTarget};
        let anchor = if prompt.trim().is_empty() { None } else { self.show_pill() };
        match ask_target(&prompt, anchor.is_some()) {
            Some(AskTarget::Pill) => {
                self.voice.cancel();
                self.sync_voice();
                if let (Some(pill), Some(anchor)) = (&mut self.pill, anchor) {
                    pill.ask(&self.gfx, &self.theme, anchor, prompt);
                }
            }
            Some(AskTarget::Chat) => {
                self.open_chat(None, false);
                if let Some(chat) = &mut self.chat {
                    chat.ask(&prompt);
                }
            }
            None => {}
        }
    }

    fn click_pill(&mut self, x: i32) {
        if let Some(shown) = self.data.news_shown() {
            return self.open_update(Some(shown));
        }
        if self.data.clip_news_shown() {
            let text = self.data.clip_news.take();
            self.data.pill.notifications.retain(|n| Some(&n.text) != text.as_ref());
            self.scheduler.mark(DATA);
            return self.open_dialog(Dialog::Clipboard);
        }
        self.close_menus();
        if self.voice.active() || self.pill.as_ref().is_some_and(|p| p.in_voice()) {
            return;
        }
        let text_left = self.data.ask_at.get().0;
        match (&mut self.pill, self.screens.iter().find_map(Screen::pill_anchor)) {
            (Some(pill), Some(anchor)) => pill.click(&self.gfx, &self.theme, anchor, x as f32 - text_left),
            _ => uiloop::post(Event::SpotlightToggle(Instant::now())),
        }
    }

    fn text_hotkey(&mut self) {
        // Asked first: closing the menus may move the foreground.
        let front = self.chat.as_ref().is_some_and(|c| c.in_front());
        self.close_menus();
        for step in text_hotkey(self.mode, front) {
            match step {
                HotkeyStep::HideChat => {
                    if let Some(chat) = &mut self.chat {
                        chat.hide();
                    }
                }
                HotkeyStep::ShowChat => self.open_chat(None, false),
                HotkeyStep::TogglePill => self.toggle_pill_input(),
            }
        }
    }

    /// Brings the pill into view because the user asked for it; `None` is logged with the reason.
    fn show_pill(&mut self) -> Option<crate::shell::pill_window::Anchor> {
        let mut cx = Context { gfx: &self.gfx, theme: &self.theme, data: &mut self.data };
        let shown = match self.pill {
            Some(_) => pill_reach::show(&mut self.screens, &mut cx),
            None => Err("no pill window"),
        };
        shown.inspect_err(|why| info!("the pill cannot be shown: {why}")).ok()
    }

    /// With no pill to show the request goes to Spotlight, so the hotkey always answers.
    fn toggle_pill_input(&mut self) {
        self.close_menus();
        self.summon_bar();
        // Typing takes over from voice mode.
        self.voice.cancel();
        self.sync_voice();
        let mut cx = Context { gfx: &self.gfx, theme: &self.theme, data: &mut self.data };
        if let Err(why) = pill_reach::toggle(self.pill.as_mut(), &mut self.screens, &mut cx) {
            info!("text hotkey: Spotlight instead of the pill: {why}");
            uiloop::post(Event::SpotlightToggle(Instant::now()));
        }
    }

    /// Moves voice mode on and puts its state on the pill.
    fn sync_voice(&mut self) {
        let anchor = if self.mode.surfaces().bar {
            self.screens.iter().find_map(Screen::pill_anchor)
        } else if self.voice.active() {
            primary_monitor().map(|m| floating_anchor(&m))
        } else {
            None
        };
        let cx = crate::shell::voice::Sync { gfx: &self.gfx, theme: &self.theme, anchor };
        if self.voice.sync(cx, self.pill.as_mut(), &mut self.data.pill) {
            self.scheduler.mark(DATA);
        }
        if let Some(handoff) = self.voice.take_chat_handoff() {
            if let Some(session) = self.pill.as_mut().and_then(|p| p.take_voice_chat_session()) {
                self.open_chat_session(&session);
            } else {
                self.show_chat(handoff);
            }
        }
    }

    /// `show chat`: the chat window (built separately) takes the exchange from here.
    fn show_chat(&mut self, handoff: crate::shell::pill_window::ChatHandoff) {
        self.open_chat_with(&handoff.prompt, &handoff.answer);
    }

    fn run_chat_command(&mut self, line: String) {
        self.open_chat(None, false);
        if let Some(chat) = &mut self.chat {
            chat.run_slash(&line);
        }
    }

    fn run_record_command(&mut self, action: echo_core::slash::RecordAction, arg: String) {
        use echo_core::slash::RecordAction;
        use echo_voice::recorder::{StartOptions, Status};
        let recorder = self.actions.recorder_handle();
        let start = |system_audio: bool| {
            let options = StartOptions { system_audio, source: "slash".into(), call_app: arg.clone() };
            if let Err(e) = recorder.start(options) {
                warn!("recorder: {e}");
            }
        };
        let status = recorder.state().status;
        match action {
            RecordAction::Start => start(self.settings.recorder_system_audio),
            RecordAction::MicOnly => start(false),
            RecordAction::Stop => {
                if let Err(e) = recorder.stop() {
                    warn!("recorder: {e}");
                }
            }
            RecordAction::Pause => {
                let res = if status == Status::Paused { recorder.resume() } else { recorder.pause() };
                if let Err(e) = res {
                    warn!("recorder: {e}");
                }
            }
            RecordAction::Toggle | RecordAction::Other(_) => {
                if matches!(status, Status::Recording | Status::Paused) {
                    if let Err(e) = recorder.stop() {
                        warn!("recorder: {e}");
                    }
                } else {
                    start(self.settings.recorder_system_audio);
                }
            }
        }
        self.scheduler.mark(DATA | PANEL);
    }

    fn action(&mut self, index: usize, action: Msg) {
        match action {
            Msg::VolumeStep(delta) => {
                let value = self.data.system.volume.unwrap_or(0.0) + delta as f32 / 100.0;
                self.set_volume(value);
            }
            Msg::SetVolume(value) => self.slide_volume(value, echo_core::volume_sound::SliderInput::Drag),
            Msg::VolumeDragEnd => {
                if self.volume_sound.release(self.sound_blocked()) {
                    echo_voice::playback::play_volume_sound();
                }
            }
            Msg::ToggleMute => {
                self.set_mute(!self.data.system.muted);
                self.volume_sound.cancel();
                self.scheduler.mark(PANEL);
            }
            Msg::Activate(group) => {
                if let Some(g) = self.groups.get(group) {
                    // A click answers the hover preview.
                    if let Some(s) = self.screens.get_mut(index) {
                        s.close_panel();
                        self.scheduler.mark(PANEL);
                    }
                    match apps::choose_click(g, echo_platform::windows::info::foreground()) {
                        ClickAction::Activate(id) => {
                            echo_platform::windows::actions::activate(id);
                        }
                        ClickAction::Minimize(id) => {
                            echo_platform::windows::actions::minimize(id);
                        }
                        ClickAction::Menu => {
                            self.actions.ensure_media();
                            if let Some(s) = self.screens.get_mut(index) {
                                s.open_app(group);
                                self.scheduler.mark(PANEL);
                            }
                        }
                        ClickAction::Launch => self.launch_group(index, group),
                        ClickAction::Close(id) => {
                            echo_platform::windows::actions::close(id);
                        }
                    }
                }
            }
            Msg::MiddleClick(group) => {
                let setting = echo_core::bar_apps::middle_click(&self.data.layout);
                let front = echo_platform::windows::info::foreground();
                match self.groups.get(group).map(|g| apps::choose_middle_click(g, setting, front)) {
                    Some(ClickAction::Close(id)) => {
                        echo_platform::windows::actions::close(id);
                    }
                    Some(_) => self.launch_group(index, group),
                    None => {}
                }
            }
            Msg::AppMenu(group) => {
                if let Some(g) = self.groups.get(group) {
                    let (menu, jump_list) = app_actions::open_menu(g, &self.data.layout);
                    self.data.menu = Some(menu);
                    self.jump_list = Some(jump_list);
                    self.scheduler.mark(PANEL);
                }
            }
            Msg::MenuItem(item) => {
                let Some(menu) = self.data.menu.take() else { return };
                let group = self.groups.iter().find(|g| g.key == menu.key);
                if let (Some(group), Some(AppMenuItem::Item { action, .. })) = (group, menu.items.get(item)) {
                    let saved = app_actions::run_item(&self.dir, group, action.clone());
                    self.take_layout(saved);
                }
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.scheduler.mark(PANEL);
            }
            Msg::CloseWindow(id) => {
                echo_platform::windows::actions::close(id);
            }
            Msg::Reorder { from, to } => {
                self.data.app_drop = None;
                let land_id = self.data.apps.get(from).and_then(|a| a.icon);
                if let Some(id) = land_id {
                    for s in &mut self.screens {
                        s.land_app_icon(id);
                    }
                }
                let saved = app_actions::reorder(&self.dir, &self.groups, from, to);
                if saved.is_some() {
                    let pinned_len = self.groups.iter().take_while(|g| g.pinned).count();
                    if from < pinned_len && to < pinned_len {
                        let g = self.groups.remove(from);
                        self.groups.insert(to, g);
                        let b = self.data.apps.remove(from);
                        self.data.apps.insert(to, b);
                    }
                    self.take_layout(saved);
                } else {
                    self.scheduler.mark(DATA);
                }
            }
            Msg::AppDrag(slot) => {
                let next =
                    slot.map(|slot| crate::shell::view::AppDropPreview { slot, icon: None, name: String::new() });
                if self.data.app_drop != next {
                    self.data.app_drop = next;
                    self.scheduler.mark(DATA);
                }
            }
            Msg::Unpin(group) => {
                self.data.app_drop = None;
                if let Some(g) = self.groups.get(group) {
                    let saved = app_actions::unpin(&self.dir, g);
                    self.take_layout(saved);
                }
            }
            Msg::Layout(layout) => {
                echo_platform::system_widgets::switch_layout(layout);
                self.layout_refresh.arm(self.started.elapsed());
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                    self.scheduler.mark(PANEL);
                }
            }
            Msg::Window(id) => {
                echo_platform::windows::actions::activate(id);
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                    self.scheduler.mark(PANEL);
                }
            }
            Msg::RadioPage(view) => {
                self.open_quick();
                self.data.quick.open(view);
                self.scheduler.mark(PANEL);
            }
            Msg::Tool(crate::shell::bar_tools::ToolMsg::Close) => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.scheduler.mark(PANEL);
            }
            Msg::Tool(msg) => {
                if matches!(
                    msg,
                    crate::shell::bar_tools::ToolMsg::DownloadOpen(_)
                        | crate::shell::bar_tools::ToolMsg::DownloadReveal(_)
                        | crate::shell::bar_tools::ToolMsg::DownloadsOpenFolder
                ) {
                    if let Some(s) = self.screens.get_mut(index) {
                        if s.tool_popup() == Some(PanelKind::Downloads) {
                            s.close_panel();
                        }
                    }
                }
                self.tools.apply(msg, &self.dir, &mut self.data);
                self.scheduler.mark(DATA | PANEL);
            }
            Msg::Open(PanelKind::Quick) => self.open_quick(),
            Msg::Open(kind) if popups::is_popup(kind) => {
                match kind {
                    PanelKind::Notifications => crate::shell::feature_marks::mark(&["bar:notifications"]),
                    PanelKind::Downloads => crate::shell::feature_marks::mark(&["bar:downloads"]),
                    PanelKind::Calendar => crate::shell::feature_marks::mark(&["bar:clock"]),
                    PanelKind::Weather => crate::shell::feature_marks::mark(&["bar:weather"]),
                    PanelKind::Password => crate::shell::feature_marks::mark(&["bar:password"]),
                    PanelKind::Player => crate::shell::feature_marks::mark(&["bar:music"]),
                    _ => {}
                }
                self.popups.opened(kind, &mut self.data);
                if kind == PanelKind::Recorder {
                    self.actions.recorder_opened(&mut self.data.actions);
                }
                if kind == PanelKind::Network {
                    self.data.speed.open(&self.dir);
                }
                if kind == PanelKind::Player {
                    self.players.opened(String::new(), &mut self.data.actions.player, &mut self.data.images);
                }
                if kind == PanelKind::Projects {
                    self.tools.projects(&self.dir, &mut self.data);
                }
                if kind == PanelKind::Downloads {
                    self.tools.sync_downloads(&mut self.data, true, true);
                }
                if kind == PanelKind::Calendar && self.data.calendar.needs_refresh(self.started.elapsed()) {
                    if let Some(worker) = &self.calendar {
                        self.data.calendar.refreshing = true;
                        worker.refresh(self.data.calendar.seq);
                    }
                }
                // The bar may have been left with a stale timer text.
                self.scheduler.mark(PANEL);
            }
            Msg::Calendar(msg) => {
                use popups::CalendarMsg;
                match msg {
                    CalendarMsg::Shift(delta) => self.data.calendar.shift(delta, self.data.system.date),
                    CalendarMsg::SelectDay(day) => self.data.calendar.select_day(day, self.data.system.date),
                    CalendarMsg::Today => self.data.calendar.go_today(self.data.system.date),
                    CalendarMsg::OpenConnect => {
                        crate::shell::feature_marks::mark(&["popup:calendar.connect"]);
                        self.data.calendar.open_connect();
                    }
                    CalendarMsg::OpenSettings => self.data.calendar.open_settings(),
                    CalendarMsg::OpenNewEvent => {
                        crate::shell::feature_marks::mark(&["popup:calendar.new_event"]);
                        self.data.calendar.open_new_event(self.data.system.date, &self.data.clock)
                    }
                    CalendarMsg::Back => self.data.calendar.back(),
                    CalendarMsg::OpenGoogle => popups::calendar::launch_google_calendar(),
                    CalendarMsg::Submit => {
                        if let Some(cmd) = self.data.calendar.submit() {
                            if let Some(worker) = &self.calendar {
                                worker.send(cmd);
                            }
                        }
                    }
                    CalendarMsg::ToggleAllDay => self.data.calendar.toggle_all_day(),
                    CalendarMsg::SubmitNewEvent => {
                        let now = self.started.elapsed();
                        self.data.calendar.submit_new_event(self.data.system.date, now, unix_now());
                    }
                    CalendarMsg::DismissPending(id) => self.data.calendar.dismiss_pending(id),
                    CalendarMsg::Disconnect => {
                        let cmd = self.data.calendar.disconnect();
                        if let Some(worker) = &self.calendar {
                            worker.send(cmd);
                        }
                    }
                }
                self.scheduler.mark(PANEL);
            }
            Msg::PasswordPopup(msg) => {
                if matches!(msg, popups::PasswordMsg::CopyHistory(_) | popups::PasswordMsg::Close) {
                    crate::shell::feature_marks::mark(&["popup:password.history"]);
                }
                self.popups.password(msg, &mut self.data);
                self.scheduler.mark(PANEL);
            }
            Msg::Quota(msg) => self.quota_message(index, msg),
            Msg::Speed(popups::SpeedMsg::Close) => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.scheduler.mark(PANEL);
            }
            Msg::Speed(msg) => {
                self.data.speed.apply(msg, &self.dir);
                self.scheduler.mark(PANEL);
            }
            Msg::Player(msg) => {
                crate::shell::feature_marks::mark(&["bar:music"]);
                self.player_message(index, msg);
            }
            Msg::Weather(msg) => {
                crate::shell::feature_marks::mark(&["bar:weather"]);
                self.popups.weather(msg, &mut self.data);
                self.scheduler.mark(PANEL);
            }
            Msg::AskChat(line) => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                    self.scheduler.mark(PANEL);
                }
                self.run_chat_command(line);
            }
            Msg::Quick(msg) => self.quick_message(index, msg),
            Msg::Open(PanelKind::Aliases) => {
                self.actions.load_aliases(&mut self.data.actions, &mut self.data.images);
                self.data.actions.aliases_panel.open_list();
                self.actions.apply_alias_effects(&mut self.data.actions, &mut self.data.images);
                self.scheduler.mark(PANEL);
            }
            Msg::Action(action) => {
                if matches!(
                    action,
                    crate::shell::actions_view::ActionMsg::ActivatePlayer
                        | crate::shell::actions_view::ActionMsg::Media(_)
                ) {
                    crate::shell::feature_marks::mark(&["bar:music"]);
                }
                let effect = self.actions.click(action, &mut self.data.actions);
                self.effect(index, effect);
                self.scheduler.mark(DATA | PANEL);
            }
            Msg::Open(PanelKind::Tray) => {
                if let Some(tray) = &mut self.tray {
                    tray.reopen(&mut self.data);
                }
                self.scheduler.mark(PANEL);
            }
            Msg::Open(PanelKind::Notifications) => {
                crate::shell::feature_marks::mark(&["bar:notifications"]);
                self.notif_store.mark_all_read();
                self.sync_notif_card();
                self.data.notifications.scroll.scroll_to(0.0);
                if let Some(worker) = &self.notif_worker {
                    worker.refresh();
                }
                self.scheduler.mark(DATA | PANEL);
            }
            Msg::Open(_) => {}
            Msg::Notif(msg) => self.notif_message(index, msg),
            Msg::Card(msg) => self.card_message(index, msg),
            Msg::Clipboard { shelf } => self.show_clipboard(shelf, Some(index)),
            Msg::Spotlight => {
                crate::shell::feature_marks::mark(&["bar:filesearch"]);
                self.toggle_spotlight(Some(index), Instant::now());
            }
            Msg::PillClick(x) => self.click_pill(x),
            Msg::OpenUpdate => self.open_update(Some(popups::update::Shown::Offer)),
            Msg::Update(popups::update::UpdateMsg::Install) => updater::install(),
            // From the keyboard; the pointer's click is handled by the screen.
            Msg::Update(popups::update::UpdateMsg::Close) => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.scheduler.mark(PANEL);
            }
            Msg::PillVoice => {
                self.close_menus();
                self.voice.toggle();
            }
            Msg::Edit(msg) => self.edit_bar(index, msg),
            Msg::OpenChat | Msg::OpenSettings => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                    self.scheduler.mark(PANEL);
                }
                if action == Msg::OpenChat {
                    self.open_chat(None, false);
                } else {
                    self.open_dialog(Dialog::Settings);
                }
            }
            Msg::OpenPowerSettings => {
                echo_platform::system_widgets::launch(echo_core::quick::ENERGY_SAVER_URI);
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.scheduler.mark(PANEL);
            }
            // The screen turns these into `TrayClick`.
            Msg::Tray(_) => {}
            Msg::BarMenu(item) => {
                use echo_core::bar_menu::BarMenuAction;
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                    if item != BarMenuAction::Widgets {
                        s.set_keyboard(false);
                    }
                    self.scheduler.mark(PANEL);
                }
                match item {
                    BarMenuAction::Widgets => self.edit_bar(index, EditMsg::Toggle),
                    BarMenuAction::Settings => self.open_dialog(Dialog::Settings),
                    BarMenuAction::Update => self.open_update(Some(popups::update::Shown::Offer)),
                    BarMenuAction::ChoosePlayer => {
                        crate::shell::feature_marks::mark(&["bar:music"]);
                        self.choose_player(index, String::new());
                    }
                    BarMenuAction::HideIdleMusic(on) => {
                        let hide = |s: &mut settings::Settings| music_player::set_hides_idle(&mut s.bar_layout, !on);
                        let saved = app_actions::save_layout(&self.dir, hide);
                        self.take_layout(saved);
                    }
                    BarMenuAction::StartSpeedTest => crate::shell::speedtest::app().start_from_widget(&self.dir, index),
                    BarMenuAction::StopSpeedTest => crate::shell::speedtest::app().stop(),
                    BarMenuAction::TaskManager => {
                        if let Err(e) = echo_platform::launcher::open("taskmgr.exe", "", None, false) {
                            warn!("task manager: {e}");
                        }
                    }
                    BarMenuAction::Quit => echo_platform::msgwin::request_quit(0),
                }
            }
            Msg::TrayClick { index: icon, at, right } => {
                if let (Some(tray), Some(button)) = (&self.tray, self.data.tray.get(icon)) {
                    self.data.tray_menu = tray.click(button, at, right);
                }
                self.scheduler.mark(PANEL);
            }
            Msg::TrayMenu(action) => {
                if let Some(menu) = self.data.tray_menu.take() {
                    menu.run(action);
                }
                self.scheduler.mark(PANEL);
            }
        }
    }
    /// Echo takes over the notification area only while the bar has a tray widget.
    fn sync_tray(&mut self) {
        let wanted =
            !self.try_mode && self.mode.surfaces().bar && self.data.layout.entries.iter().any(|e| e.id == "tray");
        if wanted && self.tray.is_none() {
            self.tray = BarTray::start();
            if let Some(tray) = &mut self.tray {
                tray.refresh(&mut self.data);
            }
        } else if let Some(tray) = self.tray.take_if(|_| !wanted) {
            tray.stop(&mut self.data);
        }
    }

    fn sync_notifications(&mut self) {
        let wanted = !self.try_mode
            && !echo_platform::quiet::quiet()
            && self.mode.surfaces().bar
            && self.data.layout.entries.iter().any(|e| e.id == "notifications");
        self.data.notifications.enabled = wanted;
        if wanted && self.notif_worker.is_none() {
            self.notif_store = Default::default();
            self.notif_queue = Default::default();
            self.notif_screen = None;
            self.notif_wiggled_id = None;
            self.data.notifications.items.clear();
            self.data.notifications.active = None;
            self.data.notifications.unread = 0;
            self.data.notifications.access_denied = false;
            self.notif_worker = echo_platform::notifications::NotificationWorker::start(self.dir.clone(), || {
                uiloop::post(Event::WorkerReady)
            })
            .map_err(|e| warn!("notifications worker: {e}"))
            .ok();
            self.scheduler.mark(NOTIF);
        } else if !wanted {
            if let Some(worker) = self.notif_worker.take() {
                drop(worker);
            }
            self.notif_store = Default::default();
            self.notif_queue = Default::default();
            self.notif_screen = None;
            self.notif_wiggled_id = None;
            self.data.notifications.items.clear();
            self.data.notifications.active = None;
            self.data.notifications.unread = 0;
            self.data.notifications.access_denied = false;
            for screen in &mut self.screens {
                if screen.tool_popup() == Some(PanelKind::Notifications) {
                    screen.close_panel();
                }
            }
            self.scheduler.mark(NOTIF);
        }
    }

    fn sync_notif_card(&mut self) {
        self.data.notifications.items = self.notif_store.items().to_vec();
        self.data.notifications.unread = self.notif_store.unread_count();
        self.data.notifications.now_ms = unix_now() * 1000;
    }

    fn receive_notifications(&mut self) {
        let events: Vec<_> = match &self.notif_worker {
            Some(worker) => worker.rx.try_iter().collect(),
            None => return,
        };
        if events.is_empty() {
            return;
        }
        let now = self.started.elapsed();
        for ev in events {
            self.data.notifications.access_denied = ev.access_denied;
            if ev.access_denied {
                continue;
            }
            for (aumid, bmp) in ev.logos {
                if self.data.notifications.logos.contains_key(&aumid) {
                    continue;
                }
                let id = echo_ui::ImageId(self.next_image);
                self.next_image += 1;
                self.data.images.insert(id, echo_gfx::Image::from_pbgra(bmp.width, bmp.height, bmp.bgra));
                self.data.notifications.logos.insert(aumid, id);
            }
            let arrived = self.notif_store.sync(ev.items);
            if let Some(cur) = self.notif_queue.current().map(|c| c.id) {
                if self.notif_store.items().iter().all(|s| s.item.id != cur) {
                    self.notif_queue.remove_id(cur, now);
                }
            }
            let allow_pill = echo_core::notifications::should_pop_on_pill(echo_platform::notify::user_state())
                && self.screens.iter().all(|s| !s.is_fullscreen());
            if allow_pill && !arrived.is_empty() {
                self.notif_queue.push(arrived, now);
            }
        }
        self.sync_notif_card();
        self.scheduler.mark(DATA | PANEL);
    }

    fn notif_message(&mut self, index: usize, msg: popups::NotifMsg) {
        use popups::NotifMsg;
        let now = self.started.elapsed();
        match msg {
            NotifMsg::Open(id) => {
                let aumid = self
                    .notif_store
                    .remove(id)
                    .map(|s| s.item.aumid)
                    .or_else(|| self.notif_queue.current().filter(|c| c.id == id).map(|c| c.aumid.clone()));
                self.notif_queue.remove_id(id, now);
                if let Some(worker) = &self.notif_worker {
                    worker.remove(id);
                }
                if let Some(s) = self.screens.get_mut(index) {
                    if s.tool_popup() == Some(PanelKind::Notifications) {
                        s.close_panel();
                    }
                }
                self.sync_notif_card();
                if let Some(aumid) = aumid {
                    if !echo_core::notifications::is_own_aumid(&aumid) {
                        echo_platform::notifications::launch_app(&aumid);
                    }
                }
                self.scheduler.mark(DATA | PANEL | NOTIF);
            }
            NotifMsg::DismissPill => {
                self.notif_queue.dismiss_current(now);
                self.scheduler.mark(DATA | NOTIF);
            }
            NotifMsg::Remove(id) => {
                self.notif_store.remove(id);
                self.notif_queue.remove_id(id, now);
                if let Some(worker) = &self.notif_worker {
                    worker.remove(id);
                }
                self.sync_notif_card();
                self.scheduler.mark(DATA | PANEL | NOTIF);
            }
            NotifMsg::ClearAll => {
                let ids = self.notif_store.clear();
                self.notif_queue.clear();
                if let Some(worker) = &self.notif_worker {
                    worker.remove_many(ids);
                }
                self.sync_notif_card();
                self.scheduler.mark(DATA | PANEL | NOTIF);
            }
            NotifMsg::OpenSettings => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                if !self.try_mode && !echo_platform::quiet::quiet() {
                    echo_platform::system_widgets::launch("ms-settings:privacy-notifications");
                }
                self.scheduler.mark(PANEL);
            }
            NotifMsg::Close => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.scheduler.mark(PANEL);
            }
        }
    }
    fn configure_bar(&mut self) {
        let config = BarConfig::new(&self.data.layout, self.try_mode, |name| std::env::var(name).ok());
        if config != self.config {
            self.config = config;
            self.screens.iter_mut().for_each(|s| s.configure(&config));
            self.scheduler.mark(LAYOUT);
        }
    }

    /// Edit mode of the bar; every change of the layout is saved at once.
    fn edit_bar(&mut self, index: usize, mut msg: EditMsg) {
        let Some(screen) = self.screens.get_mut(index) else { return };
        if msg == EditMsg::Toggle {
            let on = self.data.edit.is_none();
            if !on {
                crate::shell::feature_marks::mark(&["gallery:drag"]);
            }
            self.data.edit = on.then(Default::default);
            screen.set_editing(on);
            if let Some(state) = self.data.edit.as_mut() {
                state.bar_length = screen.slots().1;
            }
            self.scheduler.mark(DATA | LAYOUT | PANEL);
            return;
        }
        if msg == EditMsg::ChoosePlayer {
            crate::shell::feature_marks::mark(&["bar:music"]);
            self.edit_bar(index, EditMsg::Toggle);
            return self.choose_player(index, String::new());
        }
        if matches!(msg, EditMsg::Help | EditMsg::Add { .. } | EditMsg::GalleryDrop(..) | EditMsg::Drop(..)) {
            crate::shell::feature_marks::mark(&["gallery:drag"]);
        }
        let Some(state) = self.data.edit.as_mut() else { return };
        if let EditMsg::Scroll(notches) = msg {
            // The view moves once to the target; the compositor springs there.
            if let Some(to) = smooth_scroll::wheel_target(state.scroll.get(), notches, state.scroll_max.get()) {
                state.scroll.set(to);
                self.scheduler.mark(PANEL_INPUT);
            }
            return;
        }
        if let EditMsg::Drop(_, target @ None)
        | EditMsg::DropGroup(_, target @ None)
        | EditMsg::GalleryDrop(_, _, target @ None) = &mut msg
        {
            let (list, length) = screen.slots();
            let entries = &self.data.layout.entries;
            let slots: Vec<Slot> = list
                .into_iter()
                .map(|(id, start, end)| {
                    let groupable = entries.iter().any(|e| e.id == id && settings::groupable(e));
                    Slot { id, start, end, groupable }
                })
                .collect();
            let plan = bar_layout_view::drag_plan(&self.data.layout, state, &slots, length, screen.page());
            *target = plan.map(|p| p.drop);
        }
        if edit::apply(&mut self.data.layout, state, &msg) {
            let layout = self.data.layout.clone();
            match settings_store::update(&self.dir, |s| {
                s.bar_layout = layout;
                s.notifications_widget_added = true;
            }) {
                Ok(settings) => {
                    self.actions.apply(&settings, &mut self.data.actions, &mut self.data.images, self.icon_px);
                    self.push_layout(&settings.bar_layout);
                    self.bar_layout = settings.bar_layout.clone();
                    self.settings = settings;
                    // An open settings panel shows the bar mode too.
                    if let Some(chat) = &mut self.chat {
                        chat.set_settings(&self.settings);
                    }
                }
                Err(e) => warn!("cannot save the bar layout: {e}"),
            }
            self.configure_bar();
            self.sync_tray();
            self.sync_notifications();
            self.follow_player();
        }
        // Repaint only what a message can change.
        self.scheduler.mark(match msg {
            EditMsg::Grab(..) | EditMsg::GrabGroup(..) | EditMsg::Resize(_) | EditMsg::Drag(..) => BAR_INPUT,
            EditMsg::GalleryGrab(..) => BAR_INPUT | PANEL_INPUT,
            // The gallery says what a release would do.
            EditMsg::Aim(_) | EditMsg::CancelDrag => BAR_INPUT | PANEL_INPUT,
            EditMsg::Family(_) | EditMsg::Help | EditMsg::Type(_) => PANEL_INPUT,
            _ => DATA | LAYOUT | PANEL,
        });
    }

    fn effect(&mut self, index: usize, effect: Effect) {
        match effect {
            Effect::Nothing => {}
            Effect::ClosePanel => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
            }
            Effect::OpenAliases => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.open_panel(PanelKind::Aliases);
                }
            }
            Effect::OpenRecordingChat(id) => {
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
                self.open_recording_chat(&id);
            }
            Effect::ActivatePlayer => {
                self.start_player(index);
            }
        }
    }

    /// Timers set inside answers ring like any other.
    fn widget_timers(&mut self) {
        let mut requests = self.spotlight.as_mut().map(|s| s.take_timer_requests()).unwrap_or_default();
        requests.extend(self.pill.as_mut().map(|p| p.take_timer_requests()).unwrap_or_default());
        requests.extend(self.chat.as_mut().map(|c| c.take_timer_requests()).unwrap_or_default());
        if requests.is_empty() {
            return;
        }
        for request in requests {
            self.actions.widget_timer(request, &mut self.data.actions);
        }
        self.run_timers();
    }

    fn sync_workflow_notices(&mut self) {
        let now = self.data.now;
        let mut wf_notices = self.actions.take_workflow_notices();
        wf_notices.extend(self.tools.take_notices());
        if let Some(latest) = wf_notices.pop() {
            if let Some(prev) = self.last_workflow_notice.take() {
                self.data.pill.notifications.retain(|n| n.text != prev);
            }
            self.last_workflow_notice = Some(latest.0.clone());
            self.data.pill.notifications.push(notify(latest, now));
            self.scheduler.mark(DATA);
        }
    }

    /// Timers that are due, and the countdown the pill shows.
    fn run_timers(&mut self) {
        let now = self.data.now;
        let chat_open = self.chat.as_ref().is_some_and(|c| c.is_visible());
        let (notices, changed) = self.actions.tick(&mut self.data.actions, chat_open);
        let toasts = self.actions.take_toasts();
        self.data.pill.notifications.retain(|n| n.expires_at > now);
        if !notices.is_empty() {
            self.data.pill.notifications.extend(notices.into_iter().map(|n| notify(n, now)));
            self.scheduler.mark(DATA);
        }
        self.sync_workflow_notices();
        if !toasts.is_empty() {
            let policy = echo_core::commands::timers::ToastPolicy {
                try_mode: self.try_mode,
                registered: echo_platform::notify::is_registered(),
            };
            if echo_core::commands::timers::decide_delivery(policy)
                == echo_core::commands::timers::Delivery::PillAndToast
            {
                for toast in toasts {
                    let _ = echo_platform::notify::show(&toast.title, &toast.body, || {
                        uiloop::post(Event::ChatShow { anchor: None, toggle: false });
                    });
                }
            }
        }
        let timer = self.actions.pill_timer(now);
        // The end moves by a few milliseconds each look; only a real change counts.
        let moved = match (&self.data.pill.timer, &timer) {
            (Some(a), Some(b)) => a.phase != b.phase || a.ends_at.abs_diff(b.ends_at) > Duration::from_millis(50),
            (a, b) => a.is_some() != b.is_some(),
        };
        if moved {
            self.data.pill.timer = timer;
        }
        if changed || moved {
            self.scheduler.mark(DATA | PANEL);
        }
    }

    /// The worker starts with the first opening; until then nothing runs.
    fn ensure_quick(&mut self) {
        if self.quick.is_none() {
            let prior = echo_core::quick_net::prior_from_setting(&self.settings.airplane_prior);
            self.quick = QuickWorker::start(
                move || Box::new(echo_platform::quick::WindowsQuick::new(prior)),
                || uiloop::post(Event::WorkerReady),
            )
            .map_err(|e| warn!("quick panel worker: {e}"))
            .ok();
        }
    }

    fn open_quick(&mut self) {
        self.ensure_quick();
        self.data.quick.reset();
        if let Some(worker) = &self.quick {
            worker.send(echo_core::quick::Command::Refresh);
        }
        self.scheduler.mark(PANEL);
    }

    fn quick_message(&mut self, index: usize, msg: QuickMsg) {
        match msg {
            QuickMsg::Open(view) => self.data.quick.open(view),
            QuickMsg::Page(page) => self.data.quick.go_to(page),
            QuickMsg::Wheel { delta, y, at } => self.data.quick.wheel(delta, y, at),
            QuickMsg::DragEnd => {
                self.data.quick.dragging = false;
                if self.volume_sound.release(self.sound_blocked()) {
                    echo_voice::playback::play_volume_sound();
                }
            }
            QuickMsg::Password(ssid) => self.data.quick.ask_password(ssid),
            QuickMsg::ShowPassword => self.data.quick.show_password ^= true,
            QuickMsg::Join => {
                if let Some(command) = self.data.quick.join() {
                    self.quick_message(index, QuickMsg::Run(command));
                }
            }
            QuickMsg::Drag(name, value) => {
                (self.data.quick.focus, self.data.quick.dragging) = (Some(name.clone()), true);
                if let Some(msg) = crate::shell::quick_view::slider_msg(&self.data.quick.state, &name, value) {
                    match msg {
                        Msg::SetVolume(v) => self.slide_volume(v, echo_core::volume_sound::SliderInput::Drag),
                        other => {
                            self.volume_sound.changed(
                                echo_core::volume_sound::SliderControl::Other,
                                echo_core::volume_sound::SliderInput::Drag,
                                None,
                                None,
                                false,
                                self.started.elapsed(),
                            );
                            self.action(index, other);
                        }
                    }
                }
            }
            QuickMsg::Settings(uri) => {
                echo_platform::system_widgets::launch(uri);
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
            }
            QuickMsg::SystemQuickSettings => {
                echo_platform::bar_buttons::open_quick_settings();
                if let Some(s) = self.screens.get_mut(index) {
                    s.close_panel();
                }
            }
            QuickMsg::Run(command) => {
                self.ensure_quick();
                if let Some(worker) = &self.quick {
                    let seq = worker.send(command.clone());
                    self.data.quick.started(&command, seq);
                }
            }
        }
        self.scheduler.mark(DATA | PANEL);
    }

    /// The radios to bring back after airplane mode survive a restart.
    fn save_airplane(&mut self, prior: Option<(bool, bool)>) {
        let value = echo_core::quick_net::prior_to_setting(prior);
        if value == self.settings.airplane_prior {
            return;
        }
        match settings_store::update(&self.dir, |s| s.airplane_prior = value) {
            Ok(settings) => self.settings.airplane_prior = settings.airplane_prior,
            Err(e) => warn!("cannot save the airplane mode memory: {e}"),
        }
    }

    /// Watches the network list and takes the keyboard only while the panel needs them.
    /// Opens the popup `/speedtest` or a question of the widget's test asked for; a closed popup
    /// ends its test.
    fn sync_speed_test(&mut self) {
        let test = crate::shell::speedtest::app();
        if popups::SpeedCard::needs_history(
            &self.data.layout,
            self.chat.as_ref().is_some_and(|c| c.hub_has("speedtest")),
        ) && self.data.speed.sync_widget(&self.dir, unix_now())
        {
            self.scheduler.mark(DATA);
        }
        let shown = self.screens.iter().position(|s| !s.is_fullscreen());
        if let Some((from, first)) = shown.and_then(|first| Some((test.take_question()?, first))) {
            let index = if self.screens.get(from).is_some_and(|s| !s.is_fullscreen()) { from } else { first };
            self.close_menus();
            self.summon_bar();
            self.screens[index].open_panel(PanelKind::Network);
            self.data.speed.open(&self.dir);
            self.scheduler.mark(PANEL);
        }
        if let (Some(confirmed), Some(index)) = (test.take_asked(), shown) {
            self.close_menus();
            self.summon_bar();
            self.screens[index].open_panel(PanelKind::Network);
            self.data.speed.open(&self.dir);
            self.data.speed.apply(popups::SpeedMsg::Start { confirmed }, &self.dir);
            self.scheduler.mark(PANEL);
        }
        test.sync_popup(shown.is_some(), self.screens.iter().any(Screen::network_open));
    }

    fn sync_quick(&mut self) {
        let open = self.screens.iter().position(Screen::quick_open);
        if open.is_none() && (self.data.quick.focus.is_some() || self.data.quick.view == View::Password) {
            self.data.quick.open(View::Main);
        }
        let q = &self.data.quick;
        let watch = open.is_some() && q.view == View::Wifi;
        let aliases_open = self.screens.iter().position(Screen::aliases_open);
        let keyboard = open
            .filter(|_| q.view == View::Password || q.focus.is_some())
            .or(aliases_open.filter(|_| !self.data.actions.aliases_panel.browsing))
            // The open widget gallery types into its search field.
            .or(self.data.edit.is_some().then_some(0))
            .or_else(|| self.screens.iter().position(Screen::bar_menu_open))
            .or_else(|| self.screens.iter().position(|s| s.tool_popup().is_some()));
        if watch != self.quick_watch {
            if let Some(worker) = &self.quick {
                if watch {
                    worker.send(echo_core::quick::Command::Refresh);
                }
                worker.send(echo_core::quick::Command::Watch(watch));
                self.quick_watch = watch;
            }
        }
        let pill = self.pill.as_ref().is_some_and(|p| p.keyboard_wanted());
        let keyboard = if pill { Some(0) } else { keyboard };
        // Keep WS_EX_NOACTIVATE on the bar while Spotlight is open so bar clicks do not steal focus.
        let keyboard = if self.spotlight.as_ref().is_some_and(|s| s.visible) { None } else { keyboard };
        let caret = pill.then(|| self.data.ask_at.get().1);
        let mut refused = false;
        for (i, screen) in self.screens.iter_mut().enumerate() {
            refused |= !screen.set_keyboard(keyboard == Some(i));
            screen.set_inline_ime(caret.filter(|_| i == 0));
        }
        // A field without the keyboard would only look focused.
        if let Some(leaving) = self.pill.as_mut().filter(|_| pill && refused) {
            leaving.leave(FocusEvent::Blur);
        }
    }

    fn quick_key(&mut self, window: isize, vk: u16, shift: bool, ctrl: bool) {
        let Some(index) = self.screens.iter().position(|s| s.id() == window) else { return };
        let Some(key) = crate::shell::host::map_key(vk) else { return };
        let press = echo_ui::KeyPress { key, mods: echo_ui::Mods { shift, ctrl, alt: false } };
        let q = &mut self.data.quick;
        if key == echo_ui::Key::Char('V') && ctrl {
            if let Ok(Some(text)) = echo_platform::screen::get_clipboard_text() {
                q.pasted(&text);
            }
        } else if key == echo_ui::Key::Escape && q.view != View::Password {
            self.screens[index].close_panel();
        } else if let Some(msg) = q.key(press, self.data.system.volume.map(|v| v * 100.0)) {
            match msg {
                Msg::SetVolume(v) => self.slide_volume(v, echo_core::volume_sound::SliderInput::Key),
                other => self.action(index, other),
            }
        }
        self.scheduler.mark(PANEL);
    }

    fn popup_key(&mut self, index: usize, vk: u16, shift: bool, ctrl: bool) {
        use popups::KeyOutcome;
        let Some(key) = crate::shell::host::map_key(vk) else { return };
        let Some(kind) = self.screens[index].tool_popup() else { return };
        if key == echo_ui::Key::Escape {
            if !self.popups.escape(kind, &mut self.data) {
                self.screens[index].close_panel();
            }
        } else {
            let paste = (ctrl && key == echo_ui::Key::Char('V'))
                .then(|| echo_platform::screen::get_clipboard_text().ok().flatten())
                .flatten();
            match self.popups.key(kind, (key, shift, ctrl), paste.as_deref(), &mut self.data) {
                KeyOutcome::Handled => {}
                KeyOutcome::Send(msg) => self.action(index, msg),
                KeyOutcome::Panel => {
                    let changed = self.screens[index].popup_key(key, shift, ctrl, paste.as_deref());
                    self.scheduler.mark(changed);
                }
            }
        }
        self.scheduler.mark(PANEL);
    }

    fn sound_blocked(&self) -> bool {
        self.voice.listening() || self.actions.recording_activity().is_active()
    }

    fn slide_volume(&mut self, value: u8, input: echo_core::volume_sound::SliderInput) {
        let before = self.data.system.volume.map(|v| (v, self.data.system.muted));
        // Moving the slider unmutes, as the old popup did.
        if self.data.system.muted {
            self.set_mute(false);
        }
        self.set_volume(f32::from(value) / 100.0);
        let after = self.data.system.volume.map(|v| (v, self.data.system.muted));
        self.volume_sound.changed(
            echo_core::volume_sound::SliderControl::Volume,
            input,
            before,
            after,
            self.sound_blocked(),
            self.started.elapsed(),
        );
    }

    fn take_snapshot(&mut self) {
        let prev_layout = std::mem::take(&mut self.data.system.layout);
        self.data.system = self.services.snapshot();
        if self.data.system.layout.is_empty() {
            self.data.system.layout = prev_layout;
        }
    }

    fn refresh_layout(&mut self) -> bool {
        let Some(layout) = echo_platform::system_widgets::current_layout() else {
            return false;
        };
        if layout == self.data.system.layout {
            return false;
        }
        self.data.system.layout = layout;
        self.scheduler.mark(DATA);
        true
    }

    fn set_volume(&mut self, value: f32) {
        if let Err(e) = self.services.set_volume(value) {
            warn!("set volume: {e}");
            return;
        }
        self.take_snapshot();
        self.data.pill.volume =
            self.data.system.volume.map(|value| echo_core::pill::Volume { value, changed_at: self.started.elapsed() });
        self.scheduler.mark(DATA);
    }
    fn system_load_open(&self) -> bool {
        self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::SystemLoad))
    }
    fn set_mute(&mut self, muted: bool) {
        if let Err(e) = self.services.set_mute(muted) {
            warn!("mute: {e}");
            return;
        }
        self.take_snapshot();
        self.scheduler.mark(DATA);
    }
    fn volume_key(&mut self, key: echo_core::volume_keys::VolumeKey) {
        echo_platform::volume_keys::handled();
        match self.services.volume_key(key) {
            Ok(Some((value, muted))) => {
                self.data.system.volume = Some(value);
                self.data.system.muted = muted;
                self.data.pill.volume = Some(echo_core::pill::Volume { value, changed_at: self.started.elapsed() });
                self.scheduler.mark(DATA);
            }
            Ok(None) => {}
            Err(e) => warn!("volume key: {e}"),
        }
    }

    /// The hook may take the volume keys only while the pill would show the change.
    fn arm_volume_keys(&self) {
        use echo_core::volume_keys::{arm, Arm};
        let pill_dip = self.screens.iter().find_map(Screen::pill_anchor).map(|a| a.pill.width() as f32 / a.scale);
        echo_platform::volume_keys::arm(arm(Arm {
            setting: self.settings.pill_volume,
            device: self.data.system.volume.is_some(),
            pill: &self.data.pill,
            covered: self.pill.as_ref().is_some_and(|p| p.hides_pill()),
            pill_dip,
        }));
    }
    fn apply_display_change(&mut self) {
        let bar = self.mode.surfaces().bar;
        let primary: Vec<_> = monitors::enumerate().into_iter().filter(|m| m.primary && bar).collect();
        let same =
            primary.len() == self.screens.len() && self.screens.iter().zip(&primary).all(|(s, m)| s.same_geometry(m));
        if !same {
            if let Err(e) = self.build_screens() {
                error!("cannot rebuild the screens: {e}");
            }
        }
        match self.gfx.handle_device_loss() {
            Ok(true) => {
                self.screens.iter_mut().for_each(|s| s.repaint_lost(&self.gfx));
                self.scheduler.mark(DATA | LAYOUT | PANEL | NOTIF);
            }
            Ok(false) => {}
            Err(e) => error!("graphics device could not be rebuilt: {e}"),
        }
    }

    /// Applies "animation effects", "transparency effects" and high contrast as they are now.
    fn apply_look(&mut self) {
        self.screens.iter_mut().for_each(Screen::appearance_changed);
        if let Some(s) = &mut self.spotlight {
            s.appearance_changed();
        }
        let look = system_look::read();
        if look == self.look {
            return;
        }
        info!("system look: animations={} high_contrast={}", look.animations, look.high_contrast.is_some());
        echo_gfx::set_reduced_motion(!look.animations);
        let choice = theme_choice(&self.theme_id, &look);
        let recolor = choice != theme_choice(&self.theme_id, &self.look);
        self.look = look;
        if !recolor {
            return;
        }
        self.theme = crate::shell::look::theme(choice);
        if let Err(e) = self.build_screens() {
            error!("cannot rebuild the screens: {e}");
        }
        if let Some(s) = &mut self.spotlight {
            if let Err(e) = s.set_theme(&self.gfx, &self.theme) {
                warn!("Spotlight theme: {e}");
            }
        }
    }

    /// Logs the start-to-bar time once DWM has taken the first bar frame.
    fn log_first_frame(&mut self) {
        if self.first_frame_logged || !self.screens.iter().any(Screen::has_frame) {
            return;
        }
        self.first_frame_logged = true;
        let since_loop = self.started.elapsed().as_millis() as u64;
        let log = move || {
            let ms = uiloop::ms_since_process_start().unwrap_or(since_loop);
            info!("first-window-ms={ms}");
        };
        if let Err(e) = crate::shell::screen::on_commit(&self.gfx, log) {
            warn!("cannot wait for the first commit: {e}");
        }
    }

    /// Where the recorder's spinner turns now; nothing when it is not seen or Windows animations are off.
    fn spinner_parts(&self) -> Topics {
        let busy = matches!(self.data.actions.recorder, echo_core::bar_actions::RecorderChip::Transcribing { .. });
        if !busy || echo_gfx::motion_prefs().reduced {
            return Topics::NONE;
        }
        self.screens.iter().fold(Topics::NONE, |parts, s| parts | s.recorder_parts())
    }
}

impl Handler for App {
    fn handle(&mut self, event: Event) {
        match event {
            // `update` looks at the windows after every batch of events.
            Event::DialogInput => {}
            Event::OverlayKey { window, vk, shift, ctrl } => {
                if let Some(pill) = self.pill.as_mut().filter(|p| p.keyboard_wanted()) {
                    pill.key(vk, shift, ctrl);
                } else if self.data.edit.is_some() {
                    // The gallery's search field: Backspace and Esc arrive as keys, not characters.
                    match vk {
                        0x08 => self.edit_bar(0, EditMsg::Type('\u{8}')),
                        0x5A if ctrl => self.edit_bar(0, EditMsg::Undo),
                        0x1B if self.data.edit.as_ref().is_some_and(|e| e.menu.is_some()) => {
                            self.edit_bar(0, EditMsg::CloseMenu)
                        }
                        // Esc clears the search first, then leaves edit mode.
                        0x1B if self.data.edit.as_ref().is_some_and(|e| e.query.is_empty()) => {
                            self.edit_bar(0, EditMsg::Toggle)
                        }
                        0x1B => self.edit_bar(0, EditMsg::Type('\u{1b}')),
                        0x21 | 0x22 => {
                            if let Some(s) = self.screens.get_mut(0) {
                                let changed = s.turn_page(if vk == 0x22 { 1 } else { -1 });
                                self.scheduler.mark(changed);
                            }
                        }
                        _ => {}
                    }
                } else if let Some(screen) = self.screens.iter_mut().find(|s| s.id() == window && s.bar_menu_open()) {
                    let changed = screen.bar_menu_key(vk, shift);
                    self.scheduler.mark(changed);
                } else if let Some(s) = self.screens.iter_mut().find(|s| s.id() == window && s.aliases_open()) {
                    let t = if vk == 0x5D || (vk == 0x79 && shift) {
                        self.data.actions.aliases_panel.trigger_context_menu();
                        PANEL
                    } else {
                        s.aliases_key(vk, shift, ctrl)
                    };
                    self.scheduler.mark(t);
                } else if let Some(index) =
                    self.screens.iter().position(|s| s.id() == window && s.tool_popup().is_some())
                {
                    self.popup_key(index, vk, shift, ctrl);
                } else {
                    self.quick_key(window, vk, shift, ctrl);
                }
            }
            Event::OverlayBlur { .. } => {
                if let Some(pill) = &mut self.pill {
                    pill.blurred();
                }
                self.focus_moved();
            }
            Event::OverlayIme => {
                for step in echo_platform::overlay::take_ime() {
                    if let Some(pill) = self.pill.as_mut().filter(|p| p.keyboard_wanted()) {
                        pill.ime(step);
                    }
                }
            }
            Event::OverlayChar { ch } => {
                if let Some(pill) = self.pill.as_mut().filter(|p| p.keyboard_wanted()) {
                    pill.typed(ch);
                } else if self.data.edit.is_some() {
                    self.edit_bar(0, EditMsg::Type(ch));
                } else if let Some(s) = self.screens.iter_mut().find(|s| s.aliases_open()) {
                    let t = s.aliases_char(ch);
                    self.scheduler.mark(t);
                } else if let Some(s) = self.screens.iter_mut().find(|s| s.tool_popup() == Some(PanelKind::IpCalc)) {
                    let t = s.popup_char(ch);
                    self.scheduler.mark(t);
                } else if let Some(kind) = self.screens.iter().find_map(Screen::tool_popup) {
                    self.popups.typed(kind, ch, &mut self.data);
                    self.scheduler.mark(PANEL);
                } else {
                    self.data.quick.typed(ch.encode_utf8(&mut [0; 4]));
                    self.scheduler.mark(PANEL);
                }
            }
            // Something else took the pointer: the button's release will not come.
            Event::CaptureLost => {
                self.volume_sound.cancel_drag();
                if self.screens.iter_mut().fold(false, |hit, s| s.cancel_drag() | hit) {
                    self.scheduler.mark(DATA | LAYOUT);
                }
            }
            Event::BarDragEscape => {
                if self.screens.iter_mut().fold(false, |hit, s| s.cancel_drag() | hit) {
                    self.scheduler.mark(DATA | LAYOUT);
                }
                self.close_menus();
            }
            // A click in the menu a tray program opened over the bar.
            Event::OutsideClick { x, y } if self.tray.as_ref().is_some_and(|t| t.on_popup(x, y)) => {}
            Event::OutsideClick { x, y } => {
                let work = Actions::aliases_busy(&self.data.actions);
                if self.screens.iter_mut().fold(false, |closed, s| s.outside_click(x, y, work) | closed) {
                    self.data.menu = None;
                    self.jump_list = None;
                    self.scheduler.mark(PANEL);
                }
            }
            Event::MenuFocusLost => {
                // Posted on every foreground change: the shell's notices are not always paired.
                for screen in &mut self.screens {
                    if screen.check_fullscreen() {
                        self.scheduler.mark(LAYOUT | PANEL);
                    }
                }
                self.focus_moved();
                self.clip.fields = self.typed_windows();
                self.clip.front_changed();
                self.sync_media_window();
            }
            Event::OpenDialog(which) => self.open_dialog(which),
            Event::ChatShow { anchor, toggle } => {
                self.close_menus();
                self.open_chat(anchor, toggle);
            }
            Event::SpotlightToggle(requested) => self.toggle_spotlight(None, requested),
            Event::ClipboardShow { shelf } => self.show_clipboard(shelf, None),
            Event::PillInputToggle => self.text_hotkey(),
            Event::VoiceToggle => {
                self.close_menus();
                self.summon_bar();
                // Turning it off leaves the bar where it is.
                if !self.voice.active() && self.mode.surfaces().bar {
                    self.show_pill();
                }
                self.voice.toggle();
            }
            Event::VoiceCancel => self.voice.cancel(),
            Event::VolumeKey(key) => self.volume_key(key),
            Event::SpotlightClosed => {
                if let Err(e) = crate::shell::screen::on_commit(&self.gfx, || uiloop::post(Event::TrimCaches)) {
                    warn!("Spotlight close commit: {e}");
                }
            }
            Event::TrimCaches => {
                // Closing Spotlight asks again.
                self.trim_due = self.spotlight.as_ref().is_none_or(|s| !s.visible);
            }
            Event::FileIndexReady => {
                if let Some(s) = &mut self.spotlight {
                    s.refresh_files();
                }
            }
            Event::Mouse { window, x, y, kind } => {
                let now = self.started.elapsed().as_millis() as u32;
                for screen in &mut self.screens {
                    if screen.id() == window {
                        if matches!(kind, MouseKind::Down(_)) && !screen.over_pill(x, y) {
                            if let Some(pill) = &mut self.pill {
                                pill.leave(FocusEvent::ClickElsewhere);
                            }
                        }
                        if matches!(kind, MouseKind::Down(_)) && !screen.over_clipboard(x, y) {
                            self.clip.bar_pressed();
                        }
                        let changed = screen.mouse(x, y, kind, now);
                        self.scheduler.mark(changed);
                    }
                }
            }
            Event::SystemChanged => {
                if let Some(s) = &mut self.spotlight {
                    s.appearance_changed();
                }
                let before = self.data.system.volume;
                let before_battery = self.data.system.battery_state;
                self.take_snapshot();
                if self.data.system.volume != before {
                    self.data.pill.volume = self
                        .data
                        .system
                        .volume
                        .map(|value| echo_core::pill::Volume { value, changed_at: self.started.elapsed() });
                }
                if self.data.system.battery_state != before_battery {
                    self.scheduler.mark(PANEL);
                }
                self.screens.iter_mut().for_each(Screen::appearance_changed);
                self.scheduler.mark(DATA);
                self.dialogs.invalidate();
                // Dark or light may have been switched in Windows.
                self.apply_settings();
            }
            Event::LayoutChanged => {
                self.refresh_layout();
            }
            Event::LayoutSwitchHint => {
                self.layout_refresh.arm(self.started.elapsed());
            }
            Event::AudioDeviceChanged => {
                self.services.rebind_audio();
                self.take_snapshot();
                self.scheduler.mark(DATA);
            }
            Event::WorkerReady => {
                self.receive_update();
                self.receive_apps();
                self.receive_notifications();
                self.receive_jump_list();
                if let Some(update) = self.quick.as_ref().and_then(|w| w.rx.try_iter().last()) {
                    self.save_airplane(update.airplane_prior);
                    self.tools.quick_updated();
                    self.data.quick.receive(update);
                    self.scheduler.mark(DATA | PANEL);
                }
                for key in self.feeds.take_fresh() {
                    self.sources.fresh(&key);
                    if self.weather_due.failing() && self.weather.as_ref().is_some_and(|w| w.key == key) {
                        self.weather_due.at_once();
                    }
                }
                if self.sources.receive(&mut self.data.readings, self.started.elapsed()) {
                    self.data.quota.busy = self.sources.refreshing();
                    let popup = self.quota_popup_open() || self.system_load_open();
                    self.scheduler.mark(if popup { DATA | PANEL } else { DATA });
                }
                if let Some(tray) = self.tray.as_mut().filter(|t| t.changed()) {
                    tray.refresh(&mut self.data);
                    self.scheduler.mark(DATA | PANEL);
                }
                match self.data.speed.receive() {
                    Some(popups::SpeedNews::Stage) => self.scheduler.mark(DATA | PANEL),
                    Some(popups::SpeedNews::Progress) => {
                        if self.screens.iter().any(Screen::network_open) {
                            self.scheduler.mark(PANEL_INPUT);
                        }
                        if popups::SpeedCard::placed(&self.data.layout)
                            && self.data.speed.widget_due(self.started.elapsed())
                        {
                            self.scheduler.mark(BAR_INPUT);
                        }
                    }
                    None => {}
                }
                self.receive_player();
                if self.actions.receive(&mut self.data.actions, &mut self.data.images) {
                    self.sync_media_window();
                    if self.data.actions.aliases_panel.pending_confirm.is_some()
                        && self.screens.iter().all(|s| !s.aliases_open())
                    {
                        if let Some(s) = self.screens.first_mut() {
                            s.open_panel(PanelKind::Aliases);
                        }
                    }
                    self.scheduler.mark(DATA | PANEL);
                }
                if let Some(weather) = &self.weather {
                    if let Some(news) = weather.rx.try_iter().last() {
                        if let Some(wait) = news.retry_in {
                            self.weather_due.failed(self.started.elapsed(), wait);
                        }
                        match news.reading {
                            Some(r) => {
                                self.weather_preserve_on_error = false;
                                self.data.weather = Some(r.chip);
                                self.data.weather_detail = Some(r.detail);
                                self.data.weather_tooltip = Some(r.tooltip);
                                self.data.weather_card.now = Some(r.now);
                            }
                            None if !self.weather_preserve_on_error => {
                                self.data.weather = None;
                                self.data.weather_detail = None;
                                self.data.weather_tooltip = None;
                                self.data.weather_card.now = None;
                            }
                            None => {}
                        }
                        self.scheduler.mark(DATA | PANEL);
                    }
                }
                if let Some(calendar) = &self.calendar {
                    let mut changed = false;
                    let now = self.started.elapsed();
                    let hhmm = clock_text();
                    for news in calendar.rx.try_iter() {
                        changed |= self.data.calendar.apply_news(news, self.data.system.date, now, &hhmm);
                    }
                    if changed {
                        self.scheduler.mark(PANEL);
                    }
                }
                if let Some(city) = self.popups.new_city(&mut self.data) {
                    match settings_store::update(&self.dir, |s| s.default_city = city) {
                        // Restarts the weather worker for the new city. The old reading stays
                        // on screen until the new one arrives, as in the old bar.
                        Ok(_) => {
                            let d = &mut self.data;
                            let old = (
                                d.weather.take(),
                                d.weather_detail.take(),
                                d.weather_tooltip.take(),
                                d.weather_card.now.take(),
                            );
                            self.apply_settings();
                            let d = &mut self.data;
                            (d.weather, d.weather_detail, d.weather_tooltip, d.weather_card.now) = old;
                        }
                        Err(e) => {
                            warn!("save the city: {e}");
                            self.data.weather_card.error = Some("Failed to change city");
                            self.data.weather_card.edit = Some(Default::default());
                        }
                    }
                    self.scheduler.mark(DATA | PANEL);
                }
            }
            Event::DisplaysChanged => self.displays_changed = true,
            Event::Woke => {
                updater::woke();
                self.feeds.network_back();
                self.sources.woke(self.started.elapsed());
                self.weather_due.woke(self.started.elapsed());
                self.data.calendar.woke();
            }
            // Several windows hear the same broadcast: apply once, in `update`.
            Event::LookChanged => self.look_changed = true,
            Event::WorkAreaChanged => {
                let now = monitors::enumerate();
                for screen in &mut self.screens {
                    screen.work_area_changed(&now);
                }
                self.scheduler.mark(LAYOUT);
            }
            Event::TimeChanged => {
                self.clip.check_expiry();
                self.data.clock = clock_text();
                self.data.system.date = echo_platform::system_widgets::local_date();
                if self.data.calendar.calendar.is_some() {
                    self.data.calendar.events_range = None;
                }
                self.data.calendar.sync_date(self.data.system.date);
                self.scheduler.mark(CLOCK);
            }
            Event::ExplorerRestarted => {
                self.screens.iter().for_each(Screen::reregister);
                if let Some(worker) = &self.worker {
                    worker.resync();
                }
            }
            Event::AppBarPosChanged => self.screens.iter().for_each(Screen::reserve),
            Event::AppBarFullscreen { window, on } => {
                info!("fullscreen notice: {on}");
                for screen in self.screens.iter_mut().filter(|s| s.id() == window) {
                    if screen.set_fullscreen(on) {
                        self.scheduler.mark(LAYOUT | PANEL);
                    }
                }
            }
            Event::AppBarPlaced { window, strip } => {
                for screen in self.screens.iter_mut().filter(|s| s.id() == window) {
                    if screen.placed(strip) {
                        self.scheduler.mark(LAYOUT);
                    }
                }
            }
        }
    }

    fn update(&mut self) -> Option<Duration> {
        self.sync_speed_test();
        self.sync_quick();
        if let Some(s) = &mut self.spotlight {
            s.update(&self.gfx, &self.theme);
        }
        if let Some(prompt) = self.spotlight.as_mut().and_then(|s| s.take_ask()) {
            self.ask_echo(prompt);
        }
        if let Some(handoff) = self.spotlight.as_mut().and_then(|s| s.take_chat_handoff()) {
            self.show_chat(handoff);
        }
        if let Some(cmd) = self.spotlight.as_mut().and_then(|s| s.take_chat_command()) {
            self.run_chat_command(cmd);
        }
        if self.spotlight.as_mut().is_some_and(|s| s.take_open_settings()) {
            self.open_dialog(Dialog::Settings);
        }
        if let Some((action, arg)) = self.spotlight.as_mut().and_then(|s| s.take_record()) {
            self.run_record_command(action, arg);
        }
        if let Some(p) = &mut self.pill {
            p.update(&self.gfx, &self.theme);
        }
        if self.pill.as_mut().is_some_and(|p| p.take_voice_toggle()) {
            self.voice.toggle();
        }
        self.sync_voice();
        self.widget_timers();
        if let Some(handoff) = self.pill.as_mut().and_then(|p| p.take_chat_handoff()) {
            self.show_chat(handoff);
        }
        if let Some(session) = self.pill.as_mut().and_then(|p| p.take_session_updated()) {
            if let Some(chat) = &mut self.chat {
                chat.sync_session(&session);
            }
        }
        if let Some(session) = self.pill.as_mut().and_then(|p| p.take_chat_session()) {
            self.open_chat_session(&session);
        }
        if let Some(cmd) = self.pill.as_mut().and_then(|p| p.take_chat_command()) {
            self.run_chat_command(cmd);
        }
        if self.pill.as_mut().is_some_and(|p| p.take_open_settings()) {
            self.open_dialog(Dialog::Settings);
        }
        if let Some((action, arg)) = self.pill.as_mut().and_then(|p| p.take_record()) {
            self.run_record_command(action, arg);
        }
        if self.spotlight.as_mut().is_some_and(|s| s.take_settings_changed())
            || self.pill.as_mut().is_some_and(|p| p.take_settings_changed())
        {
            self.apply_settings();
        }
        if self.dialogs.update(&self.gfx) {
            self.apply_settings();
        }
        self.actions.hub_recorder(self.chat.as_ref().is_some_and(|c| c.hub_has("recorder")), &mut self.data.actions);
        self.actions.hub_media(self.chat.as_ref().is_some_and(|c| c.hub_has("music")), &mut self.data.actions);
        self.data.hub_notes =
            if self.chat.as_ref().is_some_and(|c| c.hub_has("clipboard")) { self.clip.hub_notes() } else { Vec::new() };
        let want_downloads = (self.screens.iter().any(Screen::shows_clock)
            && self.data.layout.entries.iter().any(|e| e.r#type == "widget" && e.id == "downloads"))
            || self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Downloads))
            || self.chat.as_ref().is_some_and(|c| c.hub_has("downloads"));
        if self.tools.sync_downloads(&mut self.data, want_downloads, false) {
            self.scheduler.mark(DATA | PANEL);
        }
        if let Some(chat) = &mut self.chat {
            chat.hub_snapshot(&self.data);
            chat.update(&self.gfx, &self.theme);
            chat.follow_focus(self.mode.surfaces().bar);
        }
        if self.chat.as_ref().is_some_and(|c| c.hub_has("today"))
            && self.data.calendar.connected
            && self.data.calendar.needs_refresh(self.started.elapsed())
        {
            if let Some(worker) = &self.calendar {
                self.data.calendar.refreshing = true;
                worker.refresh(self.data.calendar.seq);
            }
        }
        if let Some(command) = self.chat.as_mut().and_then(|c| c.take_hub_media()) {
            self.action(0, Msg::Action(crate::shell::actions_view::ActionMsg::Media(command)));
        }
        if let Some(id) = self.chat.as_mut().and_then(|c| c.take_hub_open()) {
            if id == "limits" {
                self.open_dialog(Dialog::Settings);
                if let Some(chat) = &mut self.chat {
                    chat.show_claude_limits();
                }
            } else if id == "clipboard" {
                self.show_clipboard(false, None);
            } else if id == "downloads" {
                self.tools.apply(crate::shell::bar_tools::ToolMsg::DownloadsOpenFolder, &self.dir, &mut self.data);
            } else if id == "music-launch" {
                use echo_core::hub::{click_player, PlayerClick};
                let playing = self.data.actions.music.is_some().then_some(self.actions.player.as_str());
                match click_player(&self.settings.hub_player, &self.groups, playing) {
                    PlayerClick::Choose => {
                        if let Some(chat) = &mut self.chat {
                            chat.open_hub_player_chooser_from_app();
                        }
                    }
                    PlayerClick::Nothing => {}
                    PlayerClick::ShowWindow(window) => {
                        if std::env::var_os("ECHO_TEST").is_none() {
                            echo_platform::windows::actions::activate(window);
                        }
                    }
                    PlayerClick::LaunchApp => {
                        if let Some(chat) = &mut self.chat {
                            chat.launch_hub_player();
                        }
                    }
                }
            } else {
                let kind = match id {
                    "recorder" => PanelKind::Recorder,
                    "speedtest" => PanelKind::Network,
                    _ => PanelKind::Calendar,
                };
                if let Some(screen) = self.screens.first_mut() {
                    screen.open_panel(kind);
                }
                self.action(0, Msg::Open(kind));
            }
        }
        if let (Some(chat), Some(pill)) = (&self.chat, &mut self.pill) {
            pill.sync_session(chat.current_session());
        }
        if let Some((action, arg)) = self.chat.as_mut().and_then(|c| c.take_record()) {
            self.run_record_command(action, arg);
        }
        // A download may end with every page that showed it closed.
        let finished = crate::shell::downloads::app().take_finished(&self.dir);
        if !finished.is_empty() {
            self.apply_settings();
            let now = self.started.elapsed();
            for (kind, status) in finished {
                let text = crate::shell::downloads::finished_text(kind, &status, &self.settings);
                self.data.pill.notifications.push(notify(actions::Notice(text), now));
            }
            if let Some(chat) = &mut self.chat {
                chat.download_finished();
            }
        }
        let effects = self.chat.as_mut().map(|c| c.take_settings_effects()).unwrap_or_default();
        for effect in effects {
            use crate::shell::{dialogs, settings_ui::Effect};
            match effect {
                Effect::Changed => self.apply_settings(),
                Effect::OpenFolder(path) => dialogs::open_folder(&path),
                Effect::UpdateCard => self.open_update(None),
                Effect::ClaudeLimits => {
                    crate::shell::quota_sources::forget();
                    self.sources.refresh(0);
                }
            }
        }
        if let Some(chat) = &mut self.chat {
            if chat.is_done() {
                self.chat_draft = chat.draft();
                self.chat = None;
                echo_gfx::release_thread_caches();
                self.gfx.trim();
            }
        }
        if std::mem::take(&mut self.displays_changed) {
            self.apply_display_change();
        }
        if std::mem::take(&mut self.look_changed) {
            self.apply_look();
        }
        let actions: Vec<_> = self
            .screens
            .iter_mut()
            .enumerate()
            .flat_map(|(i, s)| s.take_actions().into_iter().map(move |a| (i, a)))
            .collect();
        for (i, a) in actions {
            self.action(i, a);
        }
        self.sync_clipboard();
        self.sync_card();
        self.sync_news();
        let now = self.started.elapsed().as_millis() as u32;
        for screen in &mut self.screens {
            let mut changed = screen.poll_reveal(now) | screen.poll_hover(now, &self.data) | screen.poll_motion();
            if screen.poll_notif_close() {
                changed |= NOTIF;
            }
            self.scheduler.mark(changed);
        }
        self.follow_pill_focus();
        // Typing goes on only in a field that can be seen; the draft stays.
        if let Some(pill) = self.pill.as_mut().filter(|p| p.keyboard_wanted()) {
            if !self.screens.is_empty() && self.screens.iter().all(|s| s.pill_away(&self.data)) {
                pill.leave(FocusEvent::ClickElsewhere);
            }
        }
        if self.screens.iter().any(Screen::is_preview_open) {
            self.actions.ensure_media();
        }
        self.sync_quick();
        let ask = self.pill.as_ref().map(|p| p.field_view()).unwrap_or_default();
        if ask != self.data.ask {
            self.data.ask = ask;
            self.scheduler.mark(DATA);
        }
        self.tools.refresh(&self.dir, &self.data, self.screens.iter().any(Screen::shows_clock));
        if self.tools.receive(&self.dir, &mut self.data) | self.tools.expire(&mut self.data) {
            self.scheduler.mark(DATA | PANEL);
        }
        self.sync_workflow_notices();
        self.data.now = self.started.elapsed();
        if self.layout_refresh.poll(self.data.now) {
            self.refresh_layout();
        }
        let clock = clock_text();
        if clock != self.data.clock {
            self.data.clock = clock;
            self.data.system.date = echo_platform::system_widgets::local_date();
            self.data.calendar.sync_date(self.data.system.date);
            self.scheduler.mark(CLOCK);
        }

        if let Some(volume) = self.data.pill.volume {
            if self.data.now >= volume.changed_at + echo_core::pill::VOLUME_OSD_FOR {
                self.data.pill.volume = None;
                self.scheduler.mark(DATA);
            }
        }
        if !self.settings.pill_volume {
            self.data.pill.volume = None;
        }
        let shown = match echo_core::pill::pill_state(&self.data.pill, self.data.now) {
            echo_core::pill::PillView::Volume { value } => Some(value),
            _ => None,
        };
        let reduced = echo_gfx::motion_prefs().reduced;
        if self.data.volume_motion.tick(self.data.now, shown, self.data.system.volume, reduced) {
            self.scheduler.mark(DATA);
        }
        let pill_obs = self.pill.as_ref().map_or_else(Vec::new, |p| p.obstacles_px());
        if self.notif_obstacles != pill_obs {
            self.notif_obstacles = pill_obs.clone();
            if self.notif_screen.is_some() || self.notif_queue.current().is_some() {
                self.scheduler.mark(NOTIF);
            }
        }
        let blocked_state = !echo_core::notifications::should_pop_on_pill(echo_platform::notify::user_state())
            || self.screens.iter().any(Screen::is_fullscreen);
        let target_screen = if blocked_state || !self.data.notifications.enabled {
            None
        } else {
            let with_pill: Vec<usize> =
                self.screens.iter().enumerate().filter_map(|(i, s)| s.has_pill(&self.data).then_some(i)).collect();
            with_pill.iter().copied().find(|&i| self.screens[i].has_pointer()).or_else(|| with_pill.first().copied())
        };
        if self.data.notifications.enabled && !blocked_state {
            let over_notif = target_screen.is_some_and(|i| self.screens[i].pointer_over_notif());
            let candidate = self.notif_queue.view();
            let popup_blocks = match (target_screen, candidate.as_ref()) {
                (Some(i), Some(n)) => self.screens[i].notif_blocked(&self.data, n, &pill_obs, &self.gfx),
                _ => false,
            };
            self.notif_queue.set_held(over_notif || popup_blocks, self.data.now);
            self.notif_queue.advance_to(self.data.now);
            let next = if popup_blocks { None } else { self.notif_queue.view() };
            if let (Some(i), Some(n)) = (target_screen, next.as_ref()) {
                if self.notif_wiggled_id != Some(n.id) {
                    self.notif_wiggled_id = Some(n.id);
                    self.screens[i].wiggle_bell();
                    self.scheduler.mark(DATA);
                }
            }
            if next.is_none() && self.notif_queue.current().is_none() {
                self.notif_wiggled_id = None;
            }
            if self.data.notifications.active != next || self.notif_screen != target_screen {
                self.data.notifications.active = next;
                self.notif_screen = target_screen;
                self.scheduler.mark(NOTIF);
            }
            if self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Notifications)) {
                let now_ms = unix_now() * 1000;
                if (now_ms - self.data.notifications.now_ms).abs() >= 30_000 {
                    self.data.notifications.now_ms = now_ms;
                    self.scheduler.mark(PANEL);
                }
            }
        } else {
            if blocked_state {
                self.notif_queue.clear();
            }
            self.notif_wiggled_id = None;
            if self.data.notifications.active.is_some() || self.notif_screen.is_some() {
                self.data.notifications.active = None;
                self.notif_screen = None;
                self.scheduler.mark(NOTIF);
            }
        }
        let current_volume = self.data.system.volume.map(|v| (v, self.data.system.muted));
        if self.volume_sound.poll(self.data.now, self.sound_blocked(), current_volume) {
            echo_voice::playback::play_volume_sound();
        }
        self.run_timers();
        if self.actions.settle_music(&mut self.data.actions, &mut self.data.images, Instant::now()) {
            self.sync_media_window();
            self.scheduler.mark(DATA | PANEL);
        }
        let (open, playing) = (self.player_open(), self.data.actions.music.is_some());
        let card = &mut self.data.actions.player;
        if self.players.tick(card, &mut self.data.images, &self.groups, open, playing) {
            self.scheduler.mark(DATA);
        }
        if self.popups.expire(&mut self.data) {
            self.scheduler.mark(PANEL);
        }
        let popup_scrolls = self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::IpCalc))
            && self.data.tools.ip_ui.is_scrolling();
        let popup_scrolls = popup_scrolls
            || self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Calendar))
                && self.data.calendar.scroll.is_moving()
            || self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Notifications))
                && self.data.notifications.scroll.is_moving()
            || self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Downloads))
                && self.data.tools.downloads_scroll.is_moving()
            || self.screens.iter().any(|s| s.tool_popup() == Some(PanelKind::Update))
                && self.data.update.is_scrolling();
        if (self.screens.iter().any(Screen::aliases_open) && self.data.actions.aliases_panel.is_scrolling())
            || popup_scrolls
        {
            self.scheduler.mark(PANEL);
        }
        let spins = self.spinner_parts();
        if self.data.actions.spinner.step(self.data.now, spins != Topics::NONE) {
            self.scheduler.mark(spins);
        }
        if self.quota_popup_open() && unix_now() >= self.data.quota.now + 60 {
            self.data.quota.now = unix_now();
            self.scheduler.mark(PANEL);
        }
        self.sync_language();
        self.sync_visibility();
        let pending = self.scheduler.pending();
        if pending.intersects(LAYOUT | PANEL | NOTIF) {
            for (i, screen) in self.screens.iter_mut().enumerate() {
                screen.fit_panel(&self.data);
                screen.arrange();
                let item = (self.notif_screen == Some(i)).then_some(self.data.notifications.active.as_ref()).flatten();
                screen.arrange_notif(&self.data, item, &pill_obs, &self.gfx);
            }
        }
        if pending != Topics::NONE {
            crate::shell::perf::line(format_args!("topics={:#x}", pending.0));
            {
                let mut cx = Context { gfx: &self.gfx, theme: &self.theme, data: &mut self.data };
                let screens = &mut self.screens;
                self.scheduler.flush(|&(index, kind)| {
                    if let Some(screen) = screens.get_mut(index) {
                        if let Err(e) = screen.paint(&mut cx, kind) {
                            error!("cannot paint the {kind:?}: {e}");
                        }
                    }
                });
            }
            let alias_effect = self.actions.apply_alias_effects(&mut self.data.actions, &mut self.data.images);
            if alias_effect == Effect::ClosePanel {
                for screen in &mut self.screens {
                    if screen.aliases_open() {
                        screen.close_panel();
                        screen.arrange();
                    }
                }
            } else {
                for screen in &mut self.screens {
                    if screen.sync_aliases_size(&self.data) || screen.sync_ipcalc_size(&self.data) {
                        let mut cx = Context { gfx: &self.gfx, theme: &self.theme, data: &mut self.data };
                        if let Err(e) = screen.paint(&mut cx, IslandKind::Panel) {
                            error!("cannot resize popup panel: {e}");
                        }
                    }
                }
            }
            self.screens.iter_mut().for_each(|s| s.update_region(&self.data));
            self.sync_bar_drops();
            self.log_first_frame();
            if let (Some(tray), Some(screen)) = (&self.tray, self.screens.first()) {
                tray.set_fallback(screen.tray_anchor());
            }
        }
        // A popup or a window closed and freed its picture: give the drawing caches back, once it
        // is off screen.
        let released = self.screens.iter_mut().fold(false, |any, s| s.take_released() | any)
            | self.dialogs.take_released()
            | self.pill.as_mut().is_some_and(|p| p.take_released())
            | self.clip.take_released();
        if released {
            if let Err(e) = crate::shell::screen::on_commit(&self.gfx, || uiloop::post(Event::TrimCaches)) {
                warn!("close commit: {e}");
            }
        }
        self.screens.iter_mut().for_each(|s| s.publish_a11y(&self.data));
        self.arm_volume_keys();

        let weather_shown = self.screens.iter().any(Screen::shows_clock)
            && self.data.layout.entries.iter().any(|e| e.r#type == "widget" && e.id == "weather");
        if weather_shown && self.weather_due.left(self.started.elapsed()).is_zero() {
            if let Some(weather) = &self.weather {
                weather.refresh();
            }
            self.weather_due.asked(self.started.elapsed(), WEATHER_EVERY);
        }
        for screen in &mut self.screens {
            screen.sync_tooltip(&self.gfx, &self.theme, now);
        }
        // Timers only for what is on screen.
        let mut wait: Option<Duration> = self.popups.next_wake().map(|d| d + Duration::from_millis(5));
        if weather_shown {
            let d = self.weather_due.left(self.started.elapsed()) + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        let flying = self.screens.iter_mut().filter_map(|s| s.end_flight(false)).min();
        for d in [flying, self.clip.next_wake(self.data.now)].into_iter().flatten() {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.players.next_wake() {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.tools.next_wake() {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.layout_refresh.next_wake(self.data.now) {
            let d = d + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if self.screens.iter().any(Screen::shows_clock) {
            let (_, _, s, ms) = uiloop::local_time();
            let left = 60_000u64.saturating_sub(u64::from(s) * 1000 + u64::from(ms));
            let clock_wait = Duration::from_millis(left + 5);
            wait = Some(wait.map_or(clock_wait, |w| w.min(clock_wait)));
        }
        if let Some(at) = echo_core::pill::next_change_at(&self.data.pill, self.data.now)
            .filter(|_| self.screens.iter().any(Screen::shows_clock))
        {
            let d = at.saturating_sub(self.data.now);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        // Frames only while the volume glides or fades.
        if self.data.volume_motion.moving() && self.screens.iter().any(Screen::shows_clock) {
            let d = Duration::from_millis(16);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(at) = self.notif_queue.next_change_at(self.data.now) {
            let d = at.saturating_sub(self.data.now) + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.volume_sound.next_wake(self.data.now) {
            let d = d + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if self.spinner_parts() != Topics::NONE {
            let d = self.data.actions.spinner.wait(self.data.now);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        // The answer panel's auto-collapse; a tick past it so `expired` is true on wake.
        if let Some(d) = self.pill.as_ref().and_then(|p| p.next_deadline()) {
            let d = d + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.pill.as_ref().and_then(|p| p.blur_wait(self.started.elapsed())) {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.spotlight.as_ref().and_then(|s| s.next_deadline()) {
            let d = d + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.chat.as_ref().and_then(|c| c.next_wake()) {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        // Voice mode timeouts; idle voice mode asks for nothing.
        if let Some(d) = self.voice.next_wait() {
            let d = d + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        for d in self.screens.iter().filter_map(|s| s.next_poll(now)) {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        // Deadlines of timers always; seconds only while the bar shows them.
        let progress = self.screens.iter().any(|s| s.shows_progress(&self.data));
        if let Some(d) = self.actions.next_wake(
            self.screens.iter().any(Screen::shows_clock) || self.chat.as_ref().is_some_and(|c| c.hub_has("timer")),
            progress,
        ) {
            let d = d + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if (self.screens.iter().any(Screen::aliases_open) && self.data.actions.aliases_panel.is_scrolling())
            || popup_scrolls
        {
            let d = Duration::from_millis(16);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        // Readings are sampled only while a bar is on screen.
        let mut needs = if self.screens.iter().any(Screen::shows_clock) {
            let widgets = self.data.layout.entries.iter().filter(|e| e.r#type == "widget");
            let needs = Needs::from_widgets(widgets.map(|e| e.id.as_str()));
            if self.system_load_open() {
                needs.with_system_load()
            } else {
                needs
            }
        } else {
            Needs::default()
        };
        if self.chat.as_ref().is_some_and(|c| c.hub_has("limits")) {
            needs.quota[0] = true;
            needs.quota[1] = true;
        }
        if let Some(d) = self.sources.tick(needs, self.started.elapsed()) {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(at) = self.news_due(updater::news().is_some()).filter(|_| !self.news_hidden) {
            let d = at.saturating_sub(self.started.elapsed()) + Duration::from_millis(5);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if let Some(d) = self.dialogs.next_wait() {
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if self.quota_popup_open() {
            let left = (self.data.quota.now + 60 - unix_now()).clamp(1, 60);
            let d = Duration::from_secs(left as u64);
            wait = Some(wait.map_or(d, |w| w.min(d)));
        }
        if self.trim_due && !animating(wait) {
            self.trim_due = false;
            echo_gfx::release_thread_caches();
            self.gfx.trim();
        }
        wait
    }
}

/// Something wants its next frame: `wait` is how long the loop may sleep. The loop comes back for
/// that frame anyway, so what must not disturb a motion waits here without a timer of its own.
fn animating(wait: Option<Duration>) -> bool {
    wait.is_some_and(|w| w <= Duration::from_millis(20))
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_wait_for_the_last_frame_of_a_motion() {
        assert!(animating(Some(Duration::from_millis(16))));
        assert!(!animating(Some(Duration::from_secs(1))));
        assert!(!animating(None));
    }

    #[test]
    fn win_v_is_taken_only_while_the_history_is_on() {
        let mut s = settings::Settings::default();
        let takes = |s: &settings::Settings, held| hotkeys(&held_back(s, held), ShellMode::Assistant).3;
        assert_eq!(takes(&s, false), None);
        intro::begin(&mut s);
        assert_eq!(takes(&s, false).as_deref(), Some("Win+V"));
        // The first setup is open: Windows still has the keys, and nothing is kept.
        assert_eq!(takes(&s, true), None);
        assert!(!held_back(&s, true).clipboard_history_enabled && s.clipboard_history_enabled);
    }

    #[test]
    fn the_clipboard_notice_waits_for_its_turn() {
        let (soon, late) = (Duration::from_secs(5), Duration::from_secs(500));
        let off = settings::Settings::default();
        assert_eq!(clip_news_at(&off, false, false, false, soon), Some((Notice::Offer, OFFER_AFTER)));
        assert_eq!(clip_news_at(&off, false, false, false, late), Some((Notice::Offer, late)));
        assert_eq!(clip_news_at(&off, false, false, true, late), None, "an update is told first");
        assert_eq!(clip_news_at(&off, false, true, false, late), None, "a trial asks nothing");
        let mut on = off;
        intro::begin(&mut on);
        assert_eq!(clip_news_at(&on, false, false, false, soon), None);
        assert_eq!(clip_news_at(&on, true, false, false, soon), Some((Notice::Kept, soon)));
        // While somebody plays, records, talks or types, and beside another notice: the next try.
        use echo_core::pill::PillKind;
        let calm = Moment {
            bar: true,
            fullscreen: false,
            user_state: 5,
            recording: false,
            in_call: false,
            busy: false,
            pill: PillKind::Idle,
        };
        assert!(calm.suits());
        for bad in [
            Moment { fullscreen: true, ..calm },
            Moment { recording: true, ..calm },
            Moment { in_call: true, ..calm },
            Moment { busy: true, ..calm },
            Moment { pill: PillKind::Notification, ..calm },
        ] {
            assert!(!bad.suits(), "{bad:?}");
        }
    }
}
