//! Echo bar and popup views shared by the live shell and offscreen renders.
use super::actions_view::{self, ActionMsg, ActionsData};
use super::feature_marks as marks;
use super::lucide::{self, Icon};
use super::popups::{self, CalendarMsg, CalendarState, PasswordMsg};
use super::quick_view::{self, QuickData, QuickMsg};
use echo_core::{
    bar_edit::edit::{EditMsg, EditState},
    bar_faces::Readings,
    bar_menu::MenuOf,
    i18n::tr,
    password_popup::PasswordPopup,
    pill::{pill_state, PillInputs, PillView},
    pill_input::inline::FieldView,
    settings::BarLayout,
    textbox::TextBox,
};
use echo_platform::system_widgets::Snapshot;
use echo_ui::TextStyle;
use echo_ui::{ImageId, Point, Rect, Role, SliderSpec, Spec, TextAlign, TextOpts, Ui};
use std::cell::Cell;
use std::collections::HashMap;
use std::time::Duration;

/// The volume popup ends under its mute button.
pub const VOLUME_SIZE_DIP: (i32, i32) = (320, 194);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelKind {
    Calculator,
    IpCalc,
    Projects,
    Downloads,
    Calendar,
    Volume,
    /// The music player chooser.
    Player,
    /// CPU, memory, GPU and drives.
    SystemLoad,
    Keyboard,
    Echo,
    App(usize),
    AppMenu(usize),
    Network,
    Weather,
    Battery,
    Timer,
    Password,
    Aliases,
    Recorder,
    Quick,
    Gallery,
    Tray,
    /// Right click on the bar; some widgets have more lines, and so has an update that waits.
    BarMenu(MenuOf, bool),
    /// Claude, ChatGPT, Gemini.
    Quota(u8),
    /// The newest copy, larger; opens under the pointer.
    Card,
    /// What a new version brings, and its installation.
    Update,
    /// Windows toast notifications from the bell beside the pill.
    Notifications,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Open(PanelKind),
    RadioPage(super::quick_view::View),
    Tool(super::bar_tools::ToolMsg),
    Speed(popups::SpeedMsg),
    Activate(usize),
    Window(u64),
    /// App buttons: right click, a menu row, a preview's close button, middle click, drag.
    AppMenu(usize),
    MenuItem(usize),
    BarMenu(echo_core::bar_menu::BarMenuAction),
    CloseWindow(u64),
    MiddleClick(usize),
    Reorder {
        from: usize,
        to: usize,
    },
    AppDrag(Option<echo_core::bar_edit::place::AppSlot>),
    Unpin(usize),
    SetVolume(u8),
    VolumeDragEnd,
    ToggleMute,
    Layout(u64),
    VolumeStep(i32),
    Action(ActionMsg),
    Quick(QuickMsg),
    Edit(EditMsg),
    Calendar(CalendarMsg),
    PasswordPopup(PasswordMsg),
    Quota(super::quota_view::QuotaMsg),
    Weather(popups::WeatherMsg),
    /// The idle music widget and its chooser.
    Player(popups::PlayerMsg),
    AskChat(String),
    /// The Echo pill's menu.
    OpenChat,
    OpenSettings,
    OpenPowerSettings,
    /// A click on the pill's field, `x` in bar DIPs.
    PillClick(i32),
    /// The pill's microphone.
    PillVoice,
    /// A button of the tray popup.
    Tray(usize),
    /// The same with where the icon is, in screen pixels.
    TrayClick {
        index: usize,
        at: echo_core::screen_side::Rect,
        right: bool,
    },
    TrayMenu(super::bar_tray::MenuAction),
    /// The newest copy, shown on the pill.
    Card(super::clip::pill::CardMsg),
    /// The clipboard or the shelf button.
    Clipboard {
        shelf: bool,
    },
    /// The search button on the bar.
    Spotlight,
    /// Opens the update card.
    OpenUpdate,
    Update(popups::update::UpdateMsg),
    Notif(popups::NotifMsg),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppDropPreview {
    pub slot: echo_core::bar_edit::place::AppSlot,
    pub icon: Option<ImageId>,
    pub name: String,
}
#[derive(Clone, Debug)]
pub struct AppButton {
    pub key: String,
    pub name: String,
    pub icon: Option<ImageId>,
    pub pinned: bool,
    pub active: bool,
    pub running: bool,
    pub attention: bool,
    pub windows: Vec<(u64, String)>,
}
pub struct BarData {
    pub tools: super::bar_tools::ToolsData,
    pub clock: String,
    pub system: Snapshot,
    pub apps: Vec<AppButton>,
    pub images: HashMap<ImageId, echo_gfx::Image>,
    pub pill: PillInputs,
    pub volume_motion: super::pill_volume::VolumeMotion,
    pub now: Duration,
    pub layout: BarLayout,
    /// Set while the bar is being edited.
    pub edit: Option<EditState>,
    pub weather: Option<String>,
    /// Second line of the detailed weather face.
    pub weather_detail: Option<String>,
    /// Hover tooltip (`city, conditions`).
    pub weather_tooltip: Option<String>,
    /// The weather popup.
    pub weather_card: popups::weather::Card,
    pub readings: Readings,
    /// The network popup and its speed test.
    pub speed: popups::SpeedCard,
    /// The quota popup.
    pub quota: super::quota_view::QuotaCard,
    pub tray: Vec<super::bar_tray::TrayButton>,
    /// Our own menu for a tray program that does not answer.
    pub tray_menu: Option<super::bar_tray::TrayMenu>,
    pub actions: ActionsData,
    pub quick: QuickData,
    pub calendar: CalendarState,
    pub timer_custom: TextBox,
    pub password: PasswordPopup,
    pub menu: Option<super::app_buttons::AppMenu>,
    pub app_drop: Option<AppDropPreview>,
    pub media_window: Option<u64>,
    /// The pill's field as typed on the bar.
    pub ask: FieldView,
    /// Where the field's text starts and where its caret is, bar DIPs; set while drawing.
    pub ask_at: Cell<(f32, f32)>,
    pub clip: super::clip::BarClip,
    pub hub_notes: Vec<String>,
    /// Set while the pill shows a new copy.
    pub clip_card: Option<super::clip::pill::BarCard>,
    pub update: popups::update::UpdateCard,
    /// The notice about Echo itself, in two lines, and what a click on it opens.
    pub news: Option<(String, popups::update::Shown)>,
    /// The one about the clipboard history.
    pub clip_news: Option<String>,
    pub notifications: popups::NotificationsCard,
}

impl BarData {
    /// The pill shows that notice now.
    pub fn news_shown(&self) -> Option<popups::update::Shown> {
        let (text, shown) = self.news.as_ref()?;
        self.notice_shown(text).then_some(*shown)
    }

    pub fn clip_news_shown(&self) -> bool {
        self.clip_news.as_ref().is_some_and(|text| self.notice_shown(text))
    }

    fn notice_shown(&self, text: &str) -> bool {
        matches!(pill_state(&self.pill, self.now), PillView::Notification { text: t } if t == text)
    }
}
impl Default for BarData {
    fn default() -> Self {
        Self {
            tools: Default::default(),
            clock: String::new(),
            system: Snapshot::default(),
            apps: Vec::new(),
            images: HashMap::new(),
            pill: PillInputs::default(),
            volume_motion: Default::default(),
            now: Duration::ZERO,
            layout: BarLayout::default(),
            edit: None,
            weather: None,
            weather_detail: None,
            weather_tooltip: None,
            weather_card: Default::default(),
            readings: Readings::default(),
            speed: Default::default(),
            quota: Default::default(),
            tray: Vec::new(),
            tray_menu: None,
            actions: ActionsData::default(),
            quick: QuickData::default(),
            calendar: CalendarState::default(),
            timer_custom: TextBox::default(),
            password: PasswordPopup::default(),
            menu: None,
            app_drop: None,
            media_window: None,
            ask: FieldView::default(),
            ask_at: Cell::default(),
            clip: Default::default(),
            hub_notes: Vec::new(),
            clip_card: None,
            update: Default::default(),
            news: None,
            clip_news: None,
            notifications: Default::default(),
        }
    }
}

fn hit(ui: &mut Ui<Msg>, key: &str, r: Rect, name: &str, action: Msg) {
    let id = ui.make_id(key);
    let response = ui.widget(id, r, Spec::clickable(Role::Button, name, action));
    if response.hovered || response.pressed {
        ui.fill(r, ui.theme().radius_md, if response.pressed { ui.theme().surface_pressed } else { ui.theme().hover });
    }
}
pub(super) fn label(ui: &mut Ui<Msg>, text: &str, r: Rect, strong: bool) {
    let t = ui.theme();
    ui.draw_text(
        text,
        r,
        if strong { &t.font_label } else { &t.font_caption },
        t.text,
        TextOpts { align: TextAlign::Center, ellipsis: true },
    );
}
pub(super) fn widget(ui: &mut Ui<Msg>, r: Rect, key: &str, glyph: char, text: &str, action: Msg, vertical: bool) {
    hit(ui, key, r, text, action);
    if vertical || text.is_empty() {
        ui.glyph(glyph, r, ui.theme().icon);
    } else {
        ui.glyph(glyph, Rect::new(r.x + 4.0, r.y, 26.0, r.h), ui.theme().icon);
        label(ui, text, Rect::new(r.x + 29.0, r.y, r.w - 33.0, r.h), false);
    }
}
pub(super) fn pill_label(pill: PillView) -> String {
    match pill {
        PillView::Idle { .. } => tr("Echo").into(),
        PillView::Listening { .. } => tr("Listening").into(),
        PillView::Thinking => tr("Thinking").into(),
        PillView::Speaking => tr("Speaking").into(),
        PillView::Answering { text } | PillView::Notification { text } => text,
        PillView::Error { message } => message,
        PillView::Recording { elapsed, .. } => {
            format!("{} {}:{:02}", tr("Recording"), elapsed.as_secs() / 60, elapsed.as_secs() % 60)
        }
        PillView::Volume { value } => format!("{} {:.0}%", tr("Volume"), value * 100.0),
        PillView::Timer { remaining, .. } | PillView::TimerFinishing { remaining, .. } => {
            format!("{}:{:02}", remaining.as_secs() / 60, remaining.as_secs() % 60)
        }
        PillView::Update => tr("Update available").into(),
    }
}

/// The pill's state in words. A volume also says when it is muted.
pub(super) fn pill_status(data: &BarData) -> String {
    match pill_state(&data.pill, data.now) {
        PillView::Volume { value } => echo_core::a11y_names::volume(Some(value), data.system.muted),
        state => pill_label(state).replace('\n', ". "),
    }
}

/// Someone is typing into the pill, or has left a draft there.
fn drafting(data: &BarData) -> bool {
    data.ask.focused || data.ask.preedit.is_some() || !data.ask.text.is_empty()
}

fn voice_shown(state: &PillView) -> bool {
    matches!(state, PillView::Listening { .. } | PillView::Thinking | PillView::Speaking | PillView::Error { .. })
}

/// The pill has something that a new copy does not cover.
pub fn pill_taken(data: &BarData) -> bool {
    drafting(data) || echo_core::clip::card::gives_way(pill_state(&data.pill, data.now).kind())
}

pub(super) fn draw_pill(ui: &mut Ui<Msg>, r: Rect, data: &BarData, compact: bool) {
    let t = ui.theme().clone();
    let radius = r.h.min(r.w) / 2.0;
    let state = pill_state(&data.pill, data.now);
    let voice = voice_shown(&state);
    // The compact pill has no field, so no draft to keep in sight.
    let draft = !compact && !voice && drafting(data);
    if let Some(card) = data.clip_card.as_ref().filter(|c| c.landed && data.clip.over.is_none() && !pill_taken(data)) {
        return super::clip::pill::draw(ui, r, card, compact);
    }
    let volume = !draft && matches!(state, PillView::Volume { .. });
    let mark = Rect::new(r.x, r.y, 43.0, r.h);
    let mic = Rect::new(r.right() - 39.0, r.y + (r.h - 32.0) / 2.0, 32.0, 32.0);
    let news = !draft && (data.news_shown().is_some() || data.clip_news_shown());
    let sign = (!compact && !draft && has_sign(data, &state)).then(|| Rect::new(mic.x - 31.0, mic.y, 32.0, 32.0));
    let area = |ui: &mut Ui<Msg>, key: &str, rect: Rect, name: &str, action: Msg| {
        let id = ui.make_id(key);
        ui.widget(id, rect, Spec::clickable(Role::Button, name, action)).hovered
    };
    // The sparkle and the microphone lie on top of the field, so they are registered after it.
    let name = if news { pill_status(data) } else { tr("Echo").into() };
    let mut hovered = area(ui, "echo-pill", r, &name, Msg::Open(PanelKind::Echo));
    let (mut on_mic, focused) = (false, data.ask.focused && !compact && !voice);
    if !compact {
        // All of a notice but the microphone opens what it is about.
        if !news && !voice {
            hovered |= area(ui, "echo-mark", mark, tr("Open assistant"), Msg::OpenChat);
        }
        if let Some(sign) = sign {
            let id = ui.make_id("echo-update");
            let mut spec = Spec::clickable(Role::Button, tr("Update available"), Msg::OpenUpdate);
            spec.tooltip = Some(tr("Update available").into());
            hovered |= ui.widget(id, sign, spec).hovered;
        }
        // Not while the volume number is in its place.
        if !volume {
            on_mic = area(ui, "echo-mic", mic, tr("Voice mode"), Msg::PillVoice);
            hovered |= on_mic;
        }
    }
    ui.fill(r, radius, if hovered { t.accent_line } else { t.accent_bg });
    if let Some(on_it) = data.clip.over {
        return pill_accepts(ui, r, on_it, compact);
    }
    if focused {
        ui.stroke(r.inflate(1.0), radius + 1.0, 2.0, t.accent_bg);
    }
    let border = match (focused, hovered) {
        (true, _) => t.icon,
        (false, true) => t.accent_line_strong,
        (false, false) => t.accent_line,
    };
    ui.stroke(r, radius, 1.0, border);
    // How much of the volume display covers the ordinary pill.
    let shown = if draft || voice { 0.0 } else { data.volume_motion.opacity(data.now) as f32 };
    if shown < 1.0 {
        let under =
            if volume { pill_state(&PillInputs { volume: None, ..data.pill.clone() }, data.now) } else { state };
        faded(ui, 1.0 - shown, |ui| {
            pill_content(ui, r, mic, on_mic, data, under, sign.is_some(), compact);
            if let Some(sign) = sign {
                lucide::draw(ui, Icon::ArrowUpCircle, sign, 18.0, t.accent);
            } else if compact && data.pill.update_available {
                marks::dot(ui, r.right() - 9.0, r.y + 9.0, marks::Tone::Updated);
            }
        });
    }
    if shown > 0.0 {
        faded(ui, shown, |ui| super::pill_volume::draw(ui, r, data, compact));
    }
}

/// The quiet sign that an update waits, while the pill has nothing else to say.
fn has_sign(data: &BarData, state: &PillView) -> bool {
    data.pill.update_available && matches!(state, PillView::Idle { .. } | PillView::Update | PillView::Timer { .. })
}

/// Something is being dragged over the bar: the pill says that it takes it.
fn pill_accepts(ui: &mut Ui<Msg>, r: Rect, on_it: bool, compact: bool) {
    let t = ui.theme().clone();
    let radius = r.h.min(r.w) / 2.0;
    if on_it {
        ui.fill(r, radius, t.accent);
    }
    ui.stroke(r.inflate(-0.5), radius, 1.5, t.accent);
    let ink = if on_it { t.on_accent } else { t.text };
    if compact {
        return lucide::draw(ui, Icon::Shelf, r, 22.0, ink);
    }
    lucide::draw(ui, Icon::Shelf, Rect::new(r.x + 9.0, r.y, 26.0, r.h), 22.0, ink);
    let at = Rect::new(r.x + 43.0, r.y, (r.w - 56.0).max(0.0), r.h);
    let opts = TextOpts { align: TextAlign::Start, ellipsis: true };
    ui.draw_text(tr("Put on the shelf"), at, &TextStyle::new(12.0, 600), ink, opts);
}

/// At rest the picture holds no opacity at all.
fn faded(ui: &mut Ui<Msg>, opacity: f32, f: impl FnOnce(&mut Ui<Msg>)) {
    if opacity < 1.0 {
        ui.opacity(opacity, f);
    } else {
        f(ui);
    }
}

/// Everything on the pill but the volume display.
#[allow(clippy::too_many_arguments)]
fn pill_content(
    ui: &mut Ui<Msg>,
    r: Rect,
    mic: Rect,
    on_mic: bool,
    data: &BarData,
    state: PillView,
    sign: bool,
    compact: bool,
) {
    let t = ui.theme().clone();
    let level = match &state {
        PillView::Listening { level } => Some(*level),
        PillView::Volume { value } => Some(if data.system.muted { 0.0 } else { *value }),
        PillView::Recording { mic, .. } => Some(*mic),
        _ => None,
    };
    if compact {
        lucide::draw(ui, Icon::Sparkles, r, 22.0, t.icon);
    } else {
        lucide::draw(ui, Icon::Sparkles, Rect::new(r.x + 9.0, r.y, 26.0, r.h), 26.0, t.icon);
        let right = if sign { 74.0 } else { 47.0 };
        pill_field(ui, Rect::new(r.x + 43.0, r.y, (r.w - 43.0 - right).max(0.0), r.h), data, state);
        if on_mic {
            ui.fill(mic, mic.h / 2.0, t.accent_bg);
        }
        lucide::draw(ui, Icon::Mic, mic, 18.0, if on_mic { t.text } else { t.icon });
    }
    if let Some(level) = level {
        ui.fill(Rect::new(r.x + 16.0, r.bottom() - 5.0, (r.w - 32.0) * level, 2.0), 1.0, t.accent);
    }
}

/// The draft (or the placeholder or state), with selection, IME underline and caret.
fn pill_field(ui: &mut Ui<Msg>, at: Rect, data: &BarData, state: PillView) {
    let t = ui.theme().clone();
    let style = TextStyle::new(12.0, 400);
    let ask = &data.ask;
    let width = |ui: &mut Ui<Msg>, chars: usize| {
        let end = echo_core::textbox::char_to_byte(&ask.text, chars);
        ui.measure(&ask.text[..end], &style).x
    };
    let caret_x = width(ui, ask.caret);
    // A long draft scrolls so that the caret stays in sight.
    let shift = if ask.focused { (caret_x - at.w).max(0.0) } else { 0.0 };
    let origin = at.x - shift;
    data.ask_at.set((origin, origin + caret_x));
    let line_h = ui.measure("Ag", &style).y;
    let top = at.y + (at.h - line_h) / 2.0;
    let ellipsis = TextOpts { align: TextAlign::Start, ellipsis: true };
    // One px past the field so a caret after the last character is not cut.
    ui.clip(Rect::new(at.x, at.y, at.w + 1.5, at.h), 0.0, |ui| {
        if voice_shown(&state) {
            return ui.draw_text(&pill_label(state), at, &style, t.text, ellipsis);
        }
        if !ask.selection.is_empty() && ask.focused {
            let (a, b) = (width(ui, ask.selection.start), width(ui, ask.selection.end));
            ui.fill(Rect::new(origin + a, top, b - a, line_h), 2.0, t.selection);
        }
        if !ask.text.is_empty() {
            let w = ui.measure(&ask.text, &style).x.max(at.w) + 2.0;
            let clip = if ask.focused { Rect::new(origin, at.y, w, at.h) } else { at };
            let opts = if ask.focused { TextOpts { ellipsis: false, ..TextOpts::default() } } else { ellipsis };
            ui.draw_text(&ask.text, clip, &style, t.text, opts);
        } else {
            // Beside a focused field the volume is only a line.
            let idle = matches!(state, PillView::Idle { .. } | PillView::Volume { .. } | PillView::Update);
            if let (false, PillView::Notification { text }) = (ask.busy, &state) {
                if let Some((title, detail)) = text.split_once('\n') {
                    let half = Rect::new(at.x, at.y + 4.0, at.w, (at.h - 8.0) / 2.0);
                    ui.draw_text(title, half, &TextStyle::new(12.0, 600), t.text_strong, ellipsis);
                    let half = Rect::new(half.x, half.bottom(), half.w, half.h);
                    return ui.draw_text(detail, half, &TextStyle::new(11.0, 400), t.text_dim, ellipsis);
                }
            }
            let (text, color) = if ask.busy {
                (tr("Thinking… Type next prompt").into(), t.text_dim)
            } else if idle {
                (tr("Ask Echo…").into(), t.text_dim)
            } else {
                (pill_label(state), t.text)
            };
            ui.draw_text(&text, at, &style, color, ellipsis);
        }
        if let Some(range) = &ask.preedit {
            let (a, b) = (width(ui, range.start), width(ui, range.end));
            ui.line(Point::new(origin + a, top + line_h), Point::new(origin + b, top + line_h), 1.0, t.text);
        }
        if ask.focused {
            ui.fill(Rect::new(origin + caret_x, top, 1.5, line_h), 0.0, t.text);
        }
    });
}
pub fn pill(ui: &mut Ui<Msg>, data: &BarData) {
    draw_pill(ui, ui.remaining(), data, false);
}

pub fn bar(ui: &mut Ui<Msg>, data: &BarData, vertical: bool, scroll: f64, pos: f32) -> (usize, f32) {
    data.actions.progress_drawn.set(false);
    data.actions.music_at.set(None);
    super::bar_layout_view::bar(ui, data, vertical, scroll, pos)
}

/// Card size of the bar's menu, DIPs.
pub fn bar_menu_size(of: MenuOf, update: bool) -> (i32, i32) {
    use echo_core::bar_menu;
    let (w, h) = bar_menu::size(bar_menu::menu(of, false, false, update).len());
    (if of == MenuOf::Music { bar_menu::MUSIC_WIDTH } else { w }.ceil() as i32, h.ceil() as i32)
}

fn bar_menu(ui: &mut Ui<Msg>, data: &BarData, of: MenuOf, update: bool, r: Rect) {
    use echo_core::bar_menu;
    let t = ui.theme();
    let hides = echo_core::music_player::hides_idle(&data.layout);
    let items = bar_menu::menu(of, hides, data.speed.stage.is_running(), update);
    let row_w = (r.w - 2.0 * bar_menu::PAD).max(0.0);
    ui.focus_group("bar-menu", |ui| {
        for (i, item) in items.iter().enumerate() {
            let row = Rect::new(r.x + bar_menu::PAD, r.y + bar_menu::row_y(i), row_w, bar_menu::ROW_HEIGHT);
            let text = Rect::new(row.x + 10.0, row.y, (row.w - 20.0).max(0.0), row.h);
            ui.with_id(&i, |ui| {
                let id = ui.make_id("item");
                let mut spec = Spec::clickable(Role::MenuItem, &item.label, Msg::BarMenu(item.action));
                if let bar_menu::BarMenuAction::HideIdleMusic(on) = item.action {
                    spec.checked = Some(on);
                    if on {
                        let at = Rect::new(row.right() - 26.0, row.y, 16.0, row.h);
                        lucide::draw(ui, lucide::Icon::Check, at, 16.0, t.accent);
                    }
                }
                let state = ui.widget(id, row, spec);
                if state.hovered || state.pressed || state.focus_visible {
                    ui.fill(row, t.radius_md, if state.pressed { t.surface_pressed } else { t.hover });
                }
                ui.draw_text(
                    &item.label,
                    text,
                    &t.font_body,
                    t.text,
                    TextOpts { align: TextAlign::Start, ellipsis: true },
                );
                let dot_tone = match item.action {
                    bar_menu::BarMenuAction::Widgets => {
                        match (marks::prefix_tone("bar:"), marks::prefix_tone("gallery:")) {
                            (Some(marks::Tone::New), _) | (_, Some(marks::Tone::New)) => Some(marks::Tone::New),
                            (Some(t), _) | (_, Some(t)) => Some(t),
                            (None, None) => None,
                        }
                    }
                    bar_menu::BarMenuAction::Settings => {
                        marks::prefix_tone("settings:").or_else(|| update.then_some(marks::Tone::Updated))
                    }
                    bar_menu::BarMenuAction::Update if update => Some(marks::Tone::Updated),
                    _ => None,
                };
                if let Some(tone) = dot_tone {
                    marks::dot(ui, row.right() - 14.0, row.center().y, tone);
                }
            });
        }
    });
}

fn panel_chrome(ui: &mut Ui<Msg>, kind: PanelKind) -> Rect {
    let r = ui.remaining();
    let t = ui.theme();
    ui.block(
        r,
        tr(match kind {
            PanelKind::BarMenu { .. } => "Bar menu",
            PanelKind::Notifications => "Notifications",
            _ => "Panel",
        }),
    );
    let styled_popup = matches!(kind, PanelKind::BarMenu { .. }) || popups::is_popup(kind);
    let quick = matches!(kind, PanelKind::Quick | PanelKind::Keyboard);
    let radius = if styled_popup {
        popups::RADIUS
    } else if quick {
        16.0
    } else {
        t.radius_lg
    };
    ui.fill(r, radius, t.popup_bg);
    ui.stroke(r, radius, 1.0, t.line);
    r
}

pub fn panel(ui: &mut Ui<Msg>, data: &BarData, kind: PanelKind) {
    let r = panel_chrome(ui, kind);
    panel_body(ui, data, kind, r);
}

fn panel_body(ui: &mut Ui<Msg>, data: &BarData, kind: PanelKind, r: Rect) {
    let title = Rect::new(r.x + 16.0, r.y + 12.0, r.w - 32.0, 30.0);
    match kind {
        PanelKind::Calculator | PanelKind::IpCalc | PanelKind::Projects => popups::tools_panel(ui, data, kind, r),
        PanelKind::Calendar => popups::calendar_panel(ui, data, r),
        PanelKind::Volume => {
            label(ui, tr("Volume"), title, true);
            let muted = data.system.muted;
            let level = data.system.volume.map_or_else(
                || tr("Unavailable").into(),
                |v| {
                    let level = format!("{:.0}%", v * 100.0);
                    if muted {
                        format!("{level} · {}", tr("Muted"))
                    } else {
                        level
                    }
                },
            );
            label(ui, &level, Rect::new(r.x + 16.0, r.y + 56.0, r.w - 32.0, 30.0), true);
            ui.slider_at(
                Rect::new(r.x + 24.0, r.y + 100.0, r.w - 48.0, 32.0),
                tr("Volume"),
                data.system.volume.unwrap_or(0.0) * 100.0,
                SliderSpec::PERCENT,
            );
            if data.system.volume.is_some() {
                let name = if muted { tr("Unmute") } else { tr("Mute") };
                ui.button_at(Rect::new(r.x + 24.0, r.y + 146.0, r.w - 48.0, 32.0), name, Msg::ToggleMute);
            }
        }
        PanelKind::App(index) => super::app_buttons::previews(ui, data, index, r),
        PanelKind::AppMenu(_) => super::app_buttons::menu(ui, data, r),
        PanelKind::Keyboard => quick_view::keyboard_panel(ui, data, r),
        PanelKind::Echo => {
            label(ui, tr("Echo"), title, true);
            label(ui, &pill_status(data), Rect::new(r.x + 16.0, r.y + 60.0, r.w - 32.0, 40.0), true);
            let first = if data.pill.update_available { 142.0 } else { 110.0 };
            let at = |y: f32| Rect::new(r.x + 12.0, r.y + y, r.w - 24.0, 28.0);
            if data.pill.update_available {
                ui.button_kind_at(at(110.0), tr("Update Echo"), echo_ui::ButtonKind::Primary, Msg::OpenUpdate);
            }
            ui.button_at(at(first), tr("Open chat"), Msg::OpenChat);
            ui.button_at(at(first + 32.0), tr("Settings"), Msg::OpenSettings);
        }
        PanelKind::Network => popups::network_panel(ui, data, r),
        PanelKind::Battery => popups::battery_panel(ui, data, r),
        PanelKind::Player => popups::player_panel(ui, data, r),
        PanelKind::SystemLoad => popups::system_load_panel(ui, data, r),
        PanelKind::Quick => quick_view::panel(ui, data, r),
        PanelKind::Gallery => super::gallery_view::panel(ui, data, r),
        PanelKind::Tray => super::bar_tray::panel(ui, data, r),
        PanelKind::BarMenu(of, update) => bar_menu(ui, data, of, update, r),
        // Drawn by `panel_mut`, which can scroll it.
        PanelKind::Update => {}
        PanelKind::Notifications => {}
        PanelKind::Downloads => popups::downloads_panel(ui, data, r),
        PanelKind::Card => super::clip::pill::panel(ui, data, r),
        PanelKind::Timer => popups::timer_panel(ui, data, r),
        PanelKind::Password => popups::password_panel(ui, data, r),
        PanelKind::Aliases => actions_view::aliases_panel(ui, &data.actions, r),
        PanelKind::Recorder => actions_view::recorder_panel(ui, &data.actions, r),
        PanelKind::Weather => popups::weather_panel(ui, data, r),
        PanelKind::Quota(i) => super::quota_view::panel(ui, data, i, r),
    }
}

pub fn panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, kind: PanelKind) -> bool {
    let r = panel_chrome(ui, kind);
    match kind {
        PanelKind::Aliases => actions_view::aliases_panel_mut(ui, &mut data.actions, r),
        PanelKind::Calendar => popups::calendar_panel_mut(ui, data, r),
        PanelKind::IpCalc => popups::ipcalc_panel_mut(ui, data, r),
        PanelKind::Update => {
            popups::update::card(ui, &mut data.update, r, Msg::Update);
            false
        }
        PanelKind::Notifications => {
            popups::notifications_panel_mut(ui, data, r);
            false
        }
        PanelKind::Downloads => {
            popups::downloads_panel_mut(ui, data, r);
            false
        }
        PanelKind::Calculator => {
            popups::calculator_mut(ui, data, r);
            false
        }
        PanelKind::Timer => {
            popups::timer_panel_mut(ui, data, r);
            false
        }
        PanelKind::Player => {
            popups::player_panel_mut(ui, data, r);
            false
        }
        PanelKind::Weather => {
            popups::weather_panel_mut(ui, data, r);
            false
        }
        _ => {
            panel_body(ui, data, kind, r);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};
    fn frame(data: &BarData, width: f32) -> (echo_ui::Frame<Msg>, Vec<DrawOp>) {
        let mut canvas = RecordingCanvas::new();
        let mut session = Session::new();
        session.paint(
            &mut canvas,
            &Theme::dark(),
            1.0,
            &Input::default(),
            &[],
            Rect::new(0.0, 0.0, width, 40.0),
            |ui| {
                bar(ui, data, false, 0.0, 0.0);
            },
        );
        (session.frame().clone(), canvas.ops)
    }
    #[test]
    fn gallery_drag_draws_an_absent_widgets_face_only_over_the_bar_in_both_orientations() {
        use echo_core::bar_edit::{edit::EditState, release::Release};
        let mut data = super::super::render::sample_data();
        data.layout.entries.retain(|e| e.id != "cpu");
        for vertical in [false, true] {
            for aim in [Release::OnBar, Release::Cancel, Release::Screen(0)] {
                data.edit = Some(EditState {
                    drag: Some(("cpu".into(), 200.0)),
                    gallery: Some("bars".into()),
                    grab: (20.0, 40.0),
                    aim,
                    ..Default::default()
                });
                let mut canvas = RecordingCanvas::new();
                let mut session = Session::new();
                let bounds =
                    if vertical { Rect::new(0.0, 0.0, 64.0, 1000.0) } else { Rect::new(0.0, 0.0, 1000.0, 64.0) };
                session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
                    bar(ui, &data, vertical, 0.0, 0.0);
                });
                assert_eq!(canvas.ops.contains(&DrawOp::PushOpacity(0.7)), aim == Release::OnBar);
            }
        }
    }
    #[test]
    fn weather_without_data_still_opens_its_popup() {
        let mut data = super::super::render::sample_data();
        data.weather = None;
        data.layout.entries.retain(|e| e.id == "weather");
        if data.layout.entries.is_empty() {
            data.layout.entries.push(echo_core::settings::BarEntry {
                id: "weather".into(),
                r#type: "widget".into(),
                ..Default::default()
            });
        }
        let (f, _) = frame(&data, 650.0);
        assert!(f.hits.iter().any(|h| h.action == Some(Msg::Open(PanelKind::Weather))));
    }
    #[test]
    fn battery_requires_hardware_and_widgets_stay_in_short_bar() {
        let mut data = super::super::render::sample_data();
        let battery = |f: &echo_ui::Frame<Msg>| f.hits.iter().any(|h| h.action == Some(Msg::Open(PanelKind::Battery)));
        let (with, _) = frame(&data, 650.0);
        assert!(battery(&with));
        assert!(with.hits.iter().all(|h| h.rect.right() <= 650.0));
        data.system.battery = None;
        assert!(!battery(&frame(&data, 650.0).0));
    }
    #[test]
    fn variants_of_live_widgets_look_different() {
        let mut data = super::super::render::sample_data();
        data.readings.cpu = Some(37.0);
        data.weather_detail = Some("↓−5° ↑1°".into());
        for id in ["cpu", "clock", "battery", "weather", "volume"] {
            let pictures: Vec<_> = echo_core::settings::variants(id)
                .iter()
                .map(|variant| {
                    data.layout.entries = vec![echo_core::settings::BarEntry {
                        id: id.into(),
                        r#type: "widget".into(),
                        variant: (*variant).into(),
                        ..Default::default()
                    }];
                    frame(&data, 1100.0).1
                })
                .collect();
            for (i, a) in pictures.iter().enumerate() {
                assert!(pictures[i + 1..].iter().all(|b| a != b), "{id}");
            }
        }
    }
    #[test]
    fn battery_chip_has_no_text_and_details_keeps_text() {
        let mut data = super::super::render::sample_data();
        let entry = |variant: &str| {
            vec![echo_core::settings::BarEntry {
                id: "battery".into(),
                r#type: "widget".into(),
                variant: variant.into(),
                ..Default::default()
            }]
        };
        let texts = |ops: &[DrawOp]| -> Vec<String> {
            ops.iter()
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        let status = data.system.battery_status();
        let expected_tip = status.tooltip();
        for variant in ["chip", ""] {
            data.layout.entries = entry(variant);
            for width in [1100.0, 650.0] {
                let (f, ops) = frame(&data, width);
                assert!(texts(&ops).is_empty(), "{variant} @ {width}: {:?}", texts(&ops));
                let hit = f.hits.iter().find(|h| h.action == Some(Msg::Open(PanelKind::Battery))).unwrap();
                assert_eq!(hit.name, expected_tip);
                assert_eq!(hit.tooltip.as_deref(), Some(expected_tip.as_str()));
            }
        }
        data.layout.entries = entry("details");
        let expected_details = status.chip_text(true);
        assert!(expected_details.contains("82%"));
        let (_, full_ops) = frame(&data, 1100.0);
        assert_eq!(texts(&full_ops), vec![expected_details]);
        let (_, compact_ops) = frame(&data, 650.0);
        assert!(texts(&compact_ops).is_empty());
    }
    #[test]
    fn battery_chip_icon_reflects_actual_percent() {
        let mut data = super::super::render::sample_data();
        data.layout.entries = vec![echo_core::settings::BarEntry {
            id: "battery".into(),
            r#type: "widget".into(),
            variant: "chip".into(),
            ..Default::default()
        }];
        data.system.battery = Some(50);
        data.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, 50, 0, 3600));
        let (_, ops_50) = frame(&data, 1100.0);
        data.system.battery = Some(75);
        data.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, 75, 0, 5400));
        let (_, ops_75) = frame(&data, 1100.0);
        assert_ne!(ops_50, ops_75);
    }
    #[test]
    fn edit_mode_covers_every_widget_and_both_handles() {
        let mut data = super::super::render::sample_data();
        data.edit = Some(Default::default());
        let (f, _) = frame(&data, 1100.0);
        let has = |a: Msg| f.hits.iter().any(|h| h.action == Some(a.clone()));
        for e in data.layout.entries.iter().filter(|e| e.r#type == "widget") {
            assert!(has(Msg::Edit(EditMsg::Select(e.id.clone()))), "{}", e.id);
        }
        assert!(has(Msg::Edit(EditMsg::Handle(false))) && has(Msg::Edit(EditMsg::Handle(true))));
        // As the old bar: no Done button and no screen switcher at the end.
        assert!(!has(Msg::Edit(EditMsg::Toggle)));
        assert!(!f.hits.iter().any(|h| matches!(h.action, Some(Msg::Edit(EditMsg::ToScreen(..))))));
    }
    #[test]
    fn edit_menu_offers_the_group_position_and_undo_shows_after_a_change() {
        use echo_core::bar_edit::edit::{apply, EditState};
        let mut data = super::super::render::sample_data();
        let gallery = |data: &BarData| {
            let mut canvas = RecordingCanvas::new();
            let mut session = Session::<Msg>::new();
            let bounds = Rect::new(0.0, 0.0, 1120.0, 700.0);
            session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
                panel(ui, data, PanelKind::Gallery);
            });
            session.frame().hits.clone()
        };
        let mut state = EditState::default();
        data.edit = Some(state.clone());
        assert!(!gallery(&data).iter().any(|h| h.action == Some(Msg::Edit(EditMsg::Undo))));
        apply(&mut data.layout, &mut state, &EditMsg::Mode("autohide"));
        data.edit = Some(state.clone());
        assert!(gallery(&data).iter().any(|h| h.action == Some(Msg::Edit(EditMsg::Undo))));

        let id = data.layout.entries.iter().find(|e| e.r#type == "widget" && !e.page).unwrap().id.clone();
        apply(&mut data.layout, &mut state, &EditMsg::OpenMenu(id.clone(), 0.5));
        data.edit = Some(state);
        let hits = gallery(&data);
        for at in [0.0, 0.5, 1.0] {
            let want = Msg::Edit(EditMsg::GroupAt(id.clone(), at));
            let row = hits.iter().find(|h| h.action == Some(want.clone())).expect("a position row");
            assert_eq!(row.role, Role::MenuItem);
        }
        assert!(hits.iter().any(|h| h.action == Some(Msg::Edit(EditMsg::CloseMenu))));
    }
    #[test]
    fn bar_is_deterministic_and_volume_changes_picture() {
        let mut data = super::super::render::sample_data();
        let (_, a) = frame(&data, 1100.0);
        let (_, b) = frame(&data, 1100.0);
        assert_eq!(a, b);
        data.system.volume = Some(0.12);
        let (_, changed) = frame(&data, 1100.0);
        assert_ne!(a, changed);
    }
    #[test]
    fn bar_menu_renders_four_rows_and_clicks_emit_expected_actions() {
        use echo_core::bar_menu::{self, BarMenuAction};
        use echo_ui::{Button, Event, Point};
        let data = super::super::render::sample_data();
        let (w, h) = bar_menu::size(bar_menu::items().len());
        let bounds = Rect::new(0.0, 0.0, w, h);
        let mut session = Session::new();
        let mut canvas = RecordingCanvas::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            panel(ui, &data, PanelKind::BarMenu(MenuOf::Bar, false));
        });
        let hits: Vec<_> =
            session.frame().hits.iter().filter(|hit| matches!(hit.action, Some(Msg::BarMenu(_)))).cloned().collect();
        assert_eq!(hits.len(), 4);
        let expected = [
            ("Widgets…", BarMenuAction::Widgets),
            ("Settings", BarMenuAction::Settings),
            ("Task Manager", BarMenuAction::TaskManager),
            ("Quit Echo", BarMenuAction::Quit),
        ];
        for (hit, (label, action)) in hits.iter().zip(expected) {
            assert_eq!(hit.name, label);
            assert_eq!(hit.role, Role::MenuItem);
            assert_eq!(hit.action, Some(Msg::BarMenu(action)));
            let center = Point::new(hit.rect.x + hit.rect.w / 2.0, hit.rect.y + hit.rect.h / 2.0);
            let _ = session.step(&Input::at(center).press(Button::Left));
            let events = session.step(&Input::at(center).release(Button::Left));
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Click { action: Some(Msg::BarMenu(got)), button: Button::Left, .. } if *got == action
            )));
        }
    }
    #[test]
    fn voice_on_the_pill_beats_draft_and_restores_it_afterwards() {
        let mut data = super::super::render::sample_data();
        data.layout.entries =
            vec![echo_core::settings::BarEntry { id: "echo".into(), r#type: "widget".into(), ..Default::default() }];
        data.ask = FieldView::of(&TextBox::from_text("weather"), false, true);
        let texts = |ops: &[DrawOp]| -> Vec<String> {
            ops.iter()
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        let pill_only = |data: &BarData| {
            let mut canvas = RecordingCanvas::new();
            let mut session = Session::new();
            session.paint(
                &mut canvas,
                &Theme::dark(),
                1.0,
                &Input::default(),
                &[],
                Rect::new(0.0, 0.0, 236.0, 44.0),
                |ui| {
                    let r = ui.remaining();
                    draw_pill(ui, r, data, false);
                },
            );
            (session.frame().clone(), canvas.ops)
        };

        data.pill.listening = Some(0.6);
        let (f, ops) = pill_only(&data);
        assert_eq!(texts(&ops), vec![tr("Listening")]);
        assert!(ops.iter().any(|op| matches!(op, DrawOp::FillRRect { rect, .. } if rect.h == 2.0 && rect.w > 0.0)));
        assert!(f.hits.iter().any(|h| h.action == Some(Msg::PillVoice)));
        assert!(!f.hits.iter().any(|h| h.action == Some(Msg::OpenChat)));

        data.pill.listening = None;
        data.pill.thinking = true;
        assert_eq!(texts(&pill_only(&data).1), vec![tr("Thinking")]);

        data.pill.thinking = false;
        data.pill.speaking = true;
        assert_eq!(texts(&pill_only(&data).1), vec![tr("Speaking")]);

        data.pill.speaking = false;
        data.pill.error = Some("No mic".into());
        let (_, ops) = pill_only(&data);
        assert_eq!(texts(&ops), vec!["No mic"]);
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Text { opts, .. } if opts.ellipsis)));

        data.pill.error = None;
        assert_eq!(texts(&pill_only(&data).1), vec!["weather"]);
    }

    #[test]
    fn search_button_toggles_spotlight_with_search_labels() {
        let mut data = super::super::render::sample_data();
        data.layout.entries = vec![echo_core::settings::BarEntry {
            id: "filesearch".into(),
            r#type: "widget".into(),
            ..Default::default()
        }];
        let (f, _) = frame(&data, 1100.0);
        let hit = f.hits.iter().find(|h| h.action == Some(Msg::Spotlight)).unwrap();
        assert_eq!(hit.name, "Search");
        assert_eq!(hit.tooltip.as_deref(), Some("Search"));
    }
    #[test]
    fn focused_pill_field_keeps_caret_past_trailing_space_without_ellipsis() {
        let gfx = echo_gfx::Gfx::new().expect("gfx");
        let mut data = super::super::render::sample_data();
        let mut paint = |text: &str| {
            data.ask = FieldView::of(&TextBox::from_text(text), true, false);
            let mut canvas = super::super::canvas::MeasuredCanvas::new(&gfx);
            let mut session = Session::new();
            session.paint(
                &mut canvas,
                &Theme::dark(),
                1.0,
                &Input::default(),
                &[],
                Rect::new(0.0, 0.0, 236.0, 44.0),
                |ui| {
                    let r = ui.remaining();
                    draw_pill(ui, r, &data, false);
                },
            );
            (data.ask_at.get().1, canvas.rec.ops)
        };
        let (caret_a, ops) = paint("hello");
        let (caret_b, _) = paint("hello ");
        assert!(caret_b > caret_a);
        assert!(ops
            .iter()
            .any(|op| matches!(op, DrawOp::Text { text, opts, .. } if text == "hello" && !opts.ellipsis)));
    }

    #[test]
    fn notifications_bell_is_drawn_only_by_its_widget() {
        let mut data = super::super::render::sample_data();
        data.notifications.unread = 2;
        data.layout.entries =
            vec![echo_core::settings::BarEntry { id: "echo".into(), r#type: "widget".into(), ..Default::default() }];
        let (without, _) = frame(&data, 1100.0);
        assert!(!without.hits.iter().any(|h| h.action == Some(Msg::Open(PanelKind::Notifications))));

        data.layout.entries.push(echo_core::settings::BarEntry {
            id: "notifications".into(),
            r#type: "widget".into(),
            ..Default::default()
        });
        let (with, _) = frame(&data, 1100.0);
        let bell = with.hits.iter().find(|h| h.action == Some(Msg::Open(PanelKind::Notifications))).unwrap();
        assert_eq!(bell.name, "Notifications (2 unread)");
    }
}
