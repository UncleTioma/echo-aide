//! The bar's action widgets and their popups. Views only: state comes in
//! [`ActionsData`], every click leaves as [`ActionMsg`].

use echo_core::bar_actions::{
    self as core, ActionItem, ActionKind, MediaCommand, RecorderChip, Shortcut as CoreShortcut,
};
use echo_core::commands::timers::{Phase, PomodoroStatus};
use echo_core::i18n::tr;
use echo_core::music_player::idle_name;
use echo_motion::bar::BarMotionPrefs;
use echo_ui::{Color, ImageId, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};
use echo_voice::recorder::Status;

use super::alias_form_view::AliasesPanel;
use super::alias_icons;
use super::lucide::{self, Icon};
pub use super::popups::{recorder_panel, recorder_panel_size};
use super::popups::{PlayerCard, PlayerMsg};
use super::view::{Msg, PanelKind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ActionMsg {
    Start,
    Terminal,
    Media(MediaCommand),
    ActivatePlayer,
    /// What a seek line's hit carries: the track's length. A click on it does nothing by itself.
    SeekLine(u64),
    /// The progress line is being dragged: shown, not sent yet.
    SeekPreview(u64),
    Shortcut(usize),
    RunAlias(usize),
    AliasInside,
    PhaseStart(Phase),
    /// No button in the old timer popup; `Actions` still handles it.
    #[allow(dead_code)]
    PomodoroPause,
    PomodoroSkip,
    PomodoroStop,
    AutoAdvance,
    Countdown(u32),
    CustomTimer(u64),
    CancelTimer(usize),
    Stopwatch,
    RecordStart,
    RecordPause,
    RecordStop,
    SetSystemAudio(bool),
    OpenActiveRecording,
    OpenTranscribingRecording,
    OpenRecent(usize),
    /// Open the recordings window.
    Recordings,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MusicView {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
    pub cover: Option<ImageId>,
    /// Share of the track already played, 0..=1.
    pub progress: Option<f32>,
    pub duration_ms: u64,
    pub can_seek: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AliasButton {
    pub name: String,
    pub slash: String,
    /// Runs a command: asks for a second click.
    pub guarded: bool,
    pub icon: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimerView {
    /// Time on the chip per variant of the widget; `None` shows the icon.
    pub chip: Option<String>,
    pub pomodoro: Option<PomodoroStatus>,
    pub pomodoro_time: String,
    pub completed: u32,
    pub long_break_every: u32,
    pub auto_advance: bool,
    /// Title and time left of the running countdowns.
    pub timers: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TranscribingView {
    pub id: String,
    pub title: String,
    pub percent: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentRecordingView {
    pub id: String,
    pub title: String,
    pub duration: String,
    pub status: Status,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecorderView {
    pub active_id: String,
    pub transcribing: Option<TranscribingView>,
    pub recent: Vec<RecentRecordingView>,
    pub notes: Vec<String>,
    pub draft_lines: Vec<String>,
    pub live_lagging: bool,
    pub mic_quiet: bool,
    pub system_audio: bool,
    pub mic_level: f32,
    pub system_level: f32,
    pub error: Option<String>,
}

#[derive(Debug, Default)]
pub struct ActionsData {
    /// Set while the bar draws a track's progress line: only then is the track followed.
    pub progress_drawn: std::cell::Cell<bool>,
    pub motion: BarMotionPrefs,
    pub items: Vec<ActionItem>,
    pub shortcuts: Vec<(CoreShortcut, Option<ImageId>)>,
    pub aliases: Vec<AliasButton>,
    pub aliases_panel: AliasesPanel,
    /// The alias waiting for its confirming click.
    pub confirm: Option<usize>,
    pub music: Option<MusicView>,
    pub player: PlayerCard,
    /// Where the music widget stands, gaps between its buttons included; set while drawing.
    pub music_at: std::cell::Cell<Option<Rect>>,
    pub timer: TimerView,
    pub recorder: RecorderChip,
    /// Turned by the app while the chip or the popup shows a transcription.
    pub spinner: super::spinner::Spinner,
    pub recorder_view: RecorderView,
    /// The popup open over the bar being painted: its button is highlighted.
    pub open: Option<PanelKind>,
}

impl ActionsData {
    /// Icon colour of the button that opens `kind`, as the old `aria-expanded` rule.
    pub(super) fn ink(&self, kind: PanelKind, theme: &echo_ui::Theme) -> echo_ui::Color {
        if self.open == Some(kind) {
            theme.text
        } else {
            theme.icon
        }
    }
}

fn msg(a: ActionMsg) -> Msg {
    Msg::Action(a)
}

fn hit(ui: &mut Ui<Msg>, key: &str, r: Rect, name: &str, action: Msg) {
    let id = ui.make_id(key);
    let spec = Spec::clickable(Role::Button, name, action);
    let response = ui.widget(id, r, spec);
    if response.hovered || response.pressed {
        let t = ui.theme();
        ui.fill(r, t.radius_md, if response.pressed { t.surface_pressed } else { t.hover });
    }
}

fn text(ui: &mut Ui<Msg>, s: &str, r: Rect, strong: bool, align: TextAlign) {
    let t = ui.theme();
    let style = if strong { &t.font_label } else { &t.font_caption };
    ui.draw_text(s, r, style, if strong { t.text } else { t.text_faint }, TextOpts { align, ellipsis: true });
}

/// An outline-icon button of the bar.
fn icon_button(ui: &mut Ui<Msg>, key: &str, r: Rect, icon: Icon, name: &str, ink: echo_ui::Color, action: Msg) {
    hit(ui, key, r, name, action);
    lucide::draw(ui, icon, r, 20.0, ink);
}

/// Corner radius of the Start tile and the music card.
const CARD_RADIUS: f32 = 14.0;

/// The highlighted Start tile with its four squares.
fn start_tile(ui: &mut Ui<Msg>, r: Rect) {
    let t = ui.theme();
    let side = r.w.min(r.h).min(44.0);
    let tile = Rect::new(r.x + (r.w - side) / 2.0, r.y + (r.h - side) / 2.0, side, side);
    ui.fill(tile, CARD_RADIUS, t.accent_bg);
    ui.stroke(tile, CARD_RADIUS, 1.0, t.accent_line);
    let id = ui.make_id("start");
    let response = ui.widget(id, tile, Spec::clickable(Role::Button, tr("Start menu"), msg(ActionMsg::Start)));
    if response.hovered || response.pressed {
        ui.fill(tile, CARD_RADIUS, t.accent_line);
    }
    let (x, y) = (tile.x + (tile.w - 20.0) / 2.0, tile.y + (tile.h - 20.0) / 2.0);
    for (dx, dy) in [(1.25, 1.25), (10.625, 1.25), (1.25, 10.625), (10.625, 10.625)] {
        ui.fill(Rect::new(x + dx, y + dy, 8.125, 8.125), 1.75, t.icon);
    }
}

pub(super) fn draw(ui: &mut Ui<Msg>, data: &ActionsData, item: &ActionItem, r: Rect, compact: bool, vertical: bool) {
    let t = ui.theme();
    match item.kind {
        ActionKind::Start => start_tile(ui, r),
        ActionKind::Files => {
            let ink = data.ink(PanelKind::FileSearch, t);
            icon_button(ui, "files", r, Icon::Search, tr("File Search"), ink, Msg::Open(PanelKind::FileSearch))
        }
        ActionKind::Terminal => {
            icon_button(ui, "terminal", r, Icon::Terminal, tr("Terminal"), t.icon, msg(ActionMsg::Terminal))
        }
        ActionKind::Shortcut(i) => {
            let Some((s, icon)) = data.shortcuts.get(i) else { return };
            hit(ui, "shortcut", r, &s.name, msg(ActionMsg::Shortcut(i)));
            let box_ = Rect::new(r.x + (r.w - 24.0) / 2.0, r.y + (r.h - 24.0) / 2.0, 24.0, 24.0);
            match icon {
                Some(id) => ui.image(*id, box_),
                None => ui.glyph('\u{E8A5}', box_, t.icon),
            }
        }
        ActionKind::Aliases => aliases(ui, data, item, r, compact),
        ActionKind::Recorder => recorder_chip_view(ui, data, item, r, compact),
        ActionKind::Timer => {
            let action =
                if item.variant == "stopwatch" { msg(ActionMsg::Stopwatch) } else { Msg::Open(PanelKind::Timer) };
            let name = if item.variant == "stopwatch" {
                tr("Stopwatch")
            } else if item.variant == "timer" {
                tr("Timer")
            } else {
                tr("Pomodoro")
            };
            hit(ui, "timer", r, name, action);
            // The time replaces the icon while something runs.
            match &data.timer.chip {
                Some(s) if !compact => text(ui, s, r, true, TextAlign::Center),
                Some(_) => lucide::draw(ui, Icon::Timer, r, 20.0, t.accent),
                None => lucide::draw(ui, Icon::Timer, r, 20.0, t.icon),
            }
        }
        ActionKind::Music => music(ui, data, item, r, vertical || compact),
    }
}

fn aliases(ui: &mut Ui<Msg>, data: &ActionsData, item: &ActionItem, r: Rect, compact: bool) {
    let t = ui.theme();
    let row = item.variant == "row" && !compact;
    let cell = if row { r.w / 4.0 } else { r.w };
    if row {
        for (i, a) in data.aliases.iter().take(3).enumerate() {
            let c = Rect::new(r.x + i as f32 * cell, r.y, cell, r.h);
            ui.with_id(&i, |ui| {
                // Its own name, not the widget's tooltip.
                ui.tooltip_over(Some(a.name.clone()), |ui| hit(ui, "run", c, &a.name, msg(ActionMsg::RunAlias(i))));
            });
            if let Some(id) = data.aliases_panel.custom_icons.get(&a.icon) {
                let s = 18.0;
                let box_ = Rect::new(c.x + (c.w - s) / 2.0, c.y + (c.h - s) / 2.0, s, s);
                ui.clip(box_, 4.0, |ui| ui.image(*id, box_));
            } else if !a.icon.is_empty() && !a.icon.starts_with("data:") {
                alias_icons::draw_preset(ui, &a.icon, c, 18.0, t.icon);
            } else {
                let initial: String = a.name.chars().take(1).flat_map(char::to_uppercase).collect();
                text(ui, &initial, c, true, TextAlign::Center);
            }
        }
    }
    let c = Rect::new(r.right() - cell, r.y, cell, r.h);
    if data.open == Some(PanelKind::Aliases) {
        ui.fill(c, t.radius_md, t.accent_bg);
    }
    hit(ui, "aliases", c, tr("Aliases"), Msg::Open(PanelKind::Aliases));
    if row {
        ui.glyph('\u{E712}', c, t.icon);
    } else {
        lucide::draw(ui, Icon::Zap, c, 20.0, data.ink(PanelKind::Aliases, t));
    }
}

/// A transport button of the music card.
fn transport(ui: &mut Ui<Msg>, key: &str, r: Rect, icon: Icon, name: &str, command: MediaCommand, on: bool) {
    if on {
        hit(ui, key, r, name, msg(ActionMsg::Media(command)));
    }
    let t = ui.theme();
    let size = match icon {
        Icon::Pause | Icon::Play => 17.0,
        _ => 15.0,
    };
    lucide::draw(ui, icon, r, size, if on { t.text } else { t.text_faint });
}

/// Nothing plays: a button that opens the chosen player, or asks which one.
fn idle_music(ui: &mut Ui<Msg>, player: &PlayerCard, r: Rect) {
    let t = ui.theme();
    let name = idle_name(player.chosen.as_ref().map(|p| p.name.as_str()), player.starting, player.nothing);
    if player.nothing {
        // Not a button: only named and right-clickable.
        ui.block(r, &name);
        return lucide::draw(ui, Icon::Music, r, 20.0, t.icon);
    }
    let action = match player.chosen {
        Some(_) => Msg::Player(PlayerMsg::Open),
        None => Msg::Open(PanelKind::Player),
    };
    hit(ui, "open-player", r, &name, action);
    let picture = |ui: &mut Ui<Msg>| match player.icon.filter(|_| player.chosen.is_some()) {
        Some(id) => ui.image(id, Rect::new(r.x + (r.w - 24.0) / 2.0, r.y + (r.h - 24.0) / 2.0, 24.0, 24.0)),
        None => lucide::draw(ui, Icon::Music, r, 20.0, t.icon),
    };
    if player.starting {
        ui.opacity(0.45, picture);
    } else {
        picture(ui);
    }
}

fn music(ui: &mut Ui<Msg>, data: &ActionsData, item: &ActionItem, r: Rect, small: bool) {
    let t = ui.theme();
    data.music_at.set(Some(r));
    let Some(m) = &data.music else { return idle_music(ui, &data.player, r) };
    let cover = |ui: &mut Ui<Msg>, c: Rect| match m.cover {
        Some(id) => ui.clip(c, 6.0, |ui| ui.image(id, c)),
        None => {
            ui.fill(c, 6.0, t.accent_bg);
            ui.glyph('\u{E8D6}', c, t.icon);
        }
    };
    let name = if m.playing { tr("Pause") } else { tr("Play") };
    let toggle = if m.playing { Icon::Pause } else { Icon::Play };
    if small {
        // One square: the cover, click opens the player popup.
        hit(ui, "music", r, &format!("{}: {}", tr("Music"), m.title), Msg::Open(PanelKind::Music));
        cover(ui, Rect::new(r.x + (r.w - 26.0) / 2.0, r.y + (r.h - 26.0) / 2.0, 26.0, 26.0));
        return;
    }
    let mini = item.variant == "mini";
    ui.fill(r, CARD_RADIUS, t.widget_bg);
    ui.stroke(r, CARD_RADIUS, 1.0, t.line);
    if let Some(done) = m.progress {
        data.progress_drawn.set(true);
        ui.clip(r, CARD_RADIUS, |ui| {
            let track = Rect::new(r.x, r.bottom() - 3.0, r.w, 3.0);
            ui.fill(track, 0.0, t.hover);
            ui.fill(Rect::new(track.x, track.y, track.w * done.clamp(0.0, 1.0), track.h), 0.0, t.icon);
        });
    }
    let button_w = if mini { 18.0 } else { 26.0 };
    let buttons = if mini { 1.0 } else { 3.0 };
    let step = button_w + 2.0;
    let art = Rect::new(r.x + 6.0, r.y + (r.h - 2.0 - 30.0) / 2.0, 30.0, 30.0);
    let controls = r.right() - 6.0 - buttons * step + 2.0;
    let meta = Rect::new(r.x, r.y, controls - r.x, r.h);
    hit(ui, "player", meta, tr("Show player window"), msg(ActionMsg::ActivatePlayer));
    cover(ui, art);
    let x = art.right() + 7.0;
    let width = (controls - x - 4.0).max(0.0);
    let line = |ui: &mut Ui<Msg>, s: &str, rect: Rect, size: f32, color| {
        ui.draw_text(s, rect, &TextStyle::new(size, 400), color, TextOpts { align: TextAlign::Start, ellipsis: true });
    };
    if !mini {
        let mid = r.y + (r.h - 2.0) / 2.0;
        line(ui, &m.title, Rect::new(x, mid - 16.0, width, 17.0), 12.0, t.text);
        line(ui, &m.artist, Rect::new(x, mid + 1.0, width, 15.0), 10.0, t.text_dim);
    }
    let at = |i: f32| Rect::new(controls + i * step, r.y + (r.h - 2.0 - 30.0) / 2.0, button_w, 30.0);
    // Above the buttons, so the whole line can be clicked.
    let line_hit = Rect::new(r.x + 6.0, r.bottom() - 7.0, r.w - 12.0, 7.0);
    let seek = |ui: &mut Ui<Msg>| {
        if m.can_seek {
            if let Some(done) = m.progress {
                seek_line(ui, line_hit, done, m.duration_ms);
            }
        }
    };
    if mini {
        transport(ui, "play", at(0.0), toggle, name, MediaCommand::PlayPause, m.can_play_pause);
        seek(ui);
        return;
    }
    transport(ui, "prev", at(0.0), Icon::SkipBack, tr("Previous track"), MediaCommand::Previous, m.can_prev);
    transport(ui, "play", at(1.0), toggle, name, MediaCommand::PlayPause, m.can_play_pause);
    transport(ui, "next", at(2.0), Icon::SkipForward, tr("Next track"), MediaCommand::Next, m.can_next);
    seek(ui);
}

/// The hit area of a progress line that can be dragged; `Screen` turns the pointer into a time.
pub(super) fn seek_line(ui: &mut Ui<Msg>, r: Rect, done: f32, duration_ms: u64) {
    let id = ui.make_id("seek");
    let at = (done.clamp(0.0, 1.0) * duration_ms as f32).round();
    let mut spec: Spec<Msg> = Spec::focusable(Role::Slider, tr("Playback position"));
    spec.action = Some(msg(ActionMsg::SeekLine(duration_ms)));
    spec.draggable = true;
    spec.value = Some(format!("{} / {}", core::track_time(at as u64), core::track_time(duration_ms)));
    spec.range = Some((0.0, duration_ms as f32, at));
    spec.cursor = echo_ui::Cursor::Hand;
    let response = ui.widget(id, r, spec);
    if response.focus_visible {
        let t = ui.theme();
        ui.stroke(r, 3.0, 2.0, t.accent);
    }
}

/// A made-up track and its artist, for every picture with music.
pub fn track() -> [&'static str; 2] {
    match echo_core::i18n::language() {
        echo_core::i18n::Language::Uk => ["Паперовий маяк", "Північні сови"],
        _ => ["Paper Lighthouse", "The Northbound Owls"],
    }
}

/// Titles of the made-up recordings.
pub fn recording_titles() -> [&'static str; 2] {
    match echo_core::i18n::language() {
        echo_core::i18n::Language::Uk => ["Ранкова зустріч", "Огляд плану"],
        _ => ["Morning meeting", "Plan review"],
    }
}

/// Fake data for `--render`: a playing track, a running pomodoro, a shortcut and aliases.
pub fn sample(data: &mut super::view::BarData) {
    let cover = ImageId(0x8000_0000);
    data.images.insert(cover, super::sample_icons::cover());
    let [title, artist] = track();
    let recorded = recording_titles();
    let item = |kind, variant: &str| ActionItem { kind, variant: variant.into() };
    let items = vec![
        item(ActionKind::Music, "full"),
        item(ActionKind::Start, ""),
        item(ActionKind::Files, ""),
        item(ActionKind::Terminal, ""),
        item(ActionKind::Aliases, "button"),
        item(ActionKind::Shortcut(0), ""),
        item(ActionKind::Recorder, "chip"),
        item(ActionKind::Timer, "pomodoro"),
    ];
    let pomodoro = PomodoroStatus {
        phase: Phase::Work,
        next_phase: Phase::ShortBreak,
        remaining_ms: 1_122_000,
        completed: 2,
        paused: false,
    };
    let alias = |name: &str, slash: &str, guarded, icon: &str| AliasButton {
        name: name.into(),
        slash: slash.into(),
        guarded,
        icon: icon.into(),
    };
    data.actions = ActionsData {
        items,
        shortcuts: vec![(CoreShortcut { name: "Notes.md".into(), path: "Notes.md".into() }, None)],
        aliases: vec![
            alias("Visual Studio Code", "code", false, "code"),
            alias("Downloads", "dl", false, "folder"),
            alias("Clean temp", "clean", true, "terminal"),
        ],
        confirm: Some(2),
        music: Some(MusicView {
            title: title.into(),
            artist: artist.into(),
            playing: true,
            can_play_pause: true,
            can_prev: true,
            can_next: true,
            cover: Some(cover),
            progress: Some(0.27),
            duration_ms: 214_000,
            can_seek: true,
        }),
        timer: TimerView {
            chip: Some(core::countdown(pomodoro.remaining_ms)),
            pomodoro: Some(pomodoro),
            pomodoro_time: core::countdown(pomodoro.remaining_ms),
            completed: 2,
            long_break_every: 4,
            auto_advance: true,
            timers: vec![(format!("5 {}", tr("min")), "03:12".into())],
        },
        recorder: RecorderChip::Recording { secs: 754 },
        recorder_view: RecorderView {
            system_audio: true,
            recent: vec![
                RecentRecordingView {
                    id: "20260401-101500-a1b2".into(),
                    title: recorded[0].into(),
                    duration: "04:12".into(),
                    status: Status::Done,
                },
                RecentRecordingView {
                    id: "20260331-163000-c3d4".into(),
                    title: recorded[1].into(),
                    duration: "18:40".into(),
                    status: Status::Done,
                },
            ],
            ..RecorderView::default()
        },
        ..ActionsData::default()
    };
    use echo_core::workflows::{StepType, WorkflowAlias, WorkflowStep};
    data.actions.aliases_panel.set_workflows(vec![
        WorkflowAlias {
            id: "s1".into(),
            name: "Visual Studio Code".into(),
            alias: "code".into(),
            icon: "code".into(),
            steps: vec![WorkflowStep { kind: StepType::App, target: "code".into(), ..Default::default() }],
            ..Default::default()
        },
        WorkflowAlias {
            id: "s2".into(),
            name: "Downloads".into(),
            alias: "dl".into(),
            icon: "folder".into(),
            steps: vec![WorkflowStep {
                kind: StepType::Folder,
                target: r"C:\Users\you\Downloads".into(),
                ..Default::default()
            }],
            ..Default::default()
        },
        WorkflowAlias {
            id: "s3".into(),
            name: "Clean temp".into(),
            alias: "clean".into(),
            icon: "terminal".into(),
            steps: vec![WorkflowStep { kind: StepType::Command, target: "git status".into(), ..Default::default() }],
            ..Default::default()
        },
    ]);
}

fn recorder_chip_view(ui: &mut Ui<Msg>, data: &ActionsData, item: &ActionItem, r: Rect, compact: bool) {
    let t = ui.theme();
    let chip = data.recorder;
    let dark = t.kind != ThemeKind::Light;
    let show_text = !compact && item.variant != "icon";
    if let Some(s) = chip.text().filter(|_| show_text) {
        let pill = Rect::new(r.x + 1.0, r.y + (r.h - 26.0) / 2.0, (r.w - 2.0).max(12.0), 26.0);
        let (bg, border, fg) = match chip {
            RecorderChip::Recording { .. } => (
                t.danger.with_alpha(0.16),
                t.danger.with_alpha(0.35),
                if dark { Color::hex(0xfda4af, 1.0) } else { t.danger },
            ),
            RecorderChip::Paused { .. } => (
                t.warn.with_alpha(0.14),
                t.warn.with_alpha(0.35),
                if dark { Color::hex(0xf5cd6c, 1.0) } else { t.warn },
            ),
            RecorderChip::Transcribing { .. } => (t.accent.with_alpha(0.14), t.accent.with_alpha(0.35), t.accent),
            RecorderChip::Done => (t.ok.with_alpha(0.14), t.ok.with_alpha(0.35), t.ok),
            RecorderChip::Idle => (t.fill, t.border, t.text),
        };
        ui.fill(pill, 10.0, bg);
        ui.stroke(pill, 10.0, 1.0, border);
        hit(ui, "recorder", r, &chip.name(), Msg::Open(PanelKind::Recorder));
        let icon_r = Rect::new(pill.x + 6.0, pill.y + (pill.h - 12.0) / 2.0, 12.0, 12.0);
        match chip {
            RecorderChip::Recording { .. } => {
                ui.fill(Rect::new(pill.x + 8.0, pill.y + (pill.h - 7.0) / 2.0, 7.0, 7.0), 3.5, t.danger);
            }
            RecorderChip::Paused { .. } => lucide::draw(ui, Icon::Pause, icon_r, 12.0, t.warn),
            RecorderChip::Transcribing { .. } => lucide::spinner(ui, data.spinner.angle, icon_r, 12.0, t.accent),
            RecorderChip::Done => lucide::draw(ui, Icon::Check, icon_r, 12.0, t.ok),
            RecorderChip::Idle => lucide::draw(ui, Icon::CircleDot, icon_r, 12.0, t.icon),
        }
        ui.draw_text(
            &s,
            Rect::new(pill.x + 17.0, pill.y, (pill.w - 20.0).max(0.0), pill.h),
            &TextStyle::new(11.5, 600),
            fg,
            TextOpts { align: TextAlign::Center, ellipsis: true },
        );
    } else {
        hit(ui, "recorder", r, &chip.name(), Msg::Open(PanelKind::Recorder));
        match chip {
            RecorderChip::Idle => lucide::draw(ui, Icon::CircleDot, r, 17.0, data.ink(PanelKind::Recorder, t)),
            RecorderChip::Recording { .. } => {
                ui.fill(Rect::new(r.x + (r.w - 8.0) / 2.0, r.y + (r.h - 8.0) / 2.0, 8.0, 8.0), 4.0, t.danger);
            }
            RecorderChip::Paused { .. } => lucide::draw(ui, Icon::Pause, r, 16.0, t.warn),
            RecorderChip::Transcribing { .. } => lucide::spinner(ui, data.spinner.angle, r, 16.0, t.accent),
            RecorderChip::Done => lucide::draw(ui, Icon::Check, r, 16.0, t.ok),
        }
    }
}

pub fn aliases_panel_mut(ui: &mut Ui<Msg>, data: &mut ActionsData, r: Rect) -> bool {
    data.aliases_panel.paint(ui, r, msg(ActionMsg::AliasInside))
}

pub fn aliases_panel(ui: &mut Ui<Msg>, data: &ActionsData, r: Rect) {
    text(ui, tr("Aliases"), Rect::new(r.x + 16.0, r.y + 10.0, r.w - 32.0, 26.0), true, TextAlign::Start);
    if data.aliases.is_empty() {
        text(ui, tr("No aliases yet"), Rect::new(r.x + 16.0, r.y + 60.0, r.w - 32.0, 30.0), false, TextAlign::Center);
    }
    for (i, a) in data.aliases.iter().take(7).enumerate() {
        let line = Rect::new(r.x + 10.0, r.y + 40.0 + i as f32 * 31.0, r.w - 20.0, 29.0);
        ui.with_id(&i, |ui| {
            let confirm = data.confirm == Some(i);
            hit(ui, "alias", line, &a.name, msg(ActionMsg::RunAlias(i)));
            if confirm {
                ui.stroke(line, ui.theme().radius_md, 1.0, ui.theme().warn);
            }
            let name = Rect::new(line.x + 8.0, line.y, line.w * 0.6, line.h);
            text(ui, &a.name, name, true, TextAlign::Start);
            let hint = if confirm { tr("Click again to run").to_string() } else { format!("/{}", a.slash) };
            let tail = Rect::new(name.right(), line.y, line.right() - name.right() - 8.0, line.h);
            text(ui, &hint, tail, false, TextAlign::End);
        });
    }
}
