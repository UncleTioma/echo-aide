//! The bar as the saved layout describes it, plus the edit-mode overlay.

use echo_core::{
    bar_actions::{ActionItem, ActionKind},
    bar_edit::{
        catalog,
        drag::{self, Held, Label, Plan, Track},
        edit::{EditMsg, EditState, Slot},
        group,
        place::{self, AppSlot, Content, Part, Placement, Unit},
        release::Release,
    },
    bar_tooltip,
    i18n::tr,
    music_player::{hides_idle, room},
    pill::{pill_state, PillView},
    settings::{groupable, BarLayout},
    speedtest::face::WIDGET,
    volume_look,
};
use echo_ui::{Color, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, Ui};

use super::actions_view;
use super::lucide::{self, Icon};
use super::view::{self, BarData, Msg, PanelKind};

/// Free space at both ends of the bar.
const EDGE: f32 = 10.0;
const END: f32 = 17.0;
pub const HANDLE: f32 = 8.0;
/// What the old bar kept free at both ends while being edited.
const EDIT_EDGE: f32 = HANDLE + 4.0;

struct Axis {
    bar: Rect,
    vertical: bool,
}

impl Axis {
    fn at(&self, x: f32, w: f32) -> Rect {
        let r = self.bar;
        if self.vertical {
            Rect::new(r.x, r.y + x, r.w, w)
        } else {
            Rect::new(r.x + x, r.y, w, r.h)
        }
    }
}

/// Widgets on the shown page as extents along the bar, `shift` added.
fn slots(layout: &BarLayout, p: &Placement, page: usize, shift: f32) -> Vec<Slot> {
    let mut out: Vec<Slot> = Vec::new();
    for item in p.items.iter().filter(|i| i.page == page) {
        let e = &layout.entries[item.unit.entry];
        let (start, end) = (item.x + shift, item.x + shift + item.unit.width);
        match out.last_mut().filter(|s| s.id == e.id) {
            Some(s) => s.end = end,
            None => out.push(Slot { id: e.id.clone(), start, end, groupable: groupable(e) }),
        }
    }
    out
}

/// The stretch widgets are placed in, for a bar `length` long.
fn track(length: f32, page: usize) -> Track {
    Track { lead: EDIT_EDGE, room: (length - 2.0 * EDIT_EDGE).max(0.0), screen: page }
}

/// Where the dragged widget would land, from the slots of the shown screen.
pub fn drag_plan(layout: &BarLayout, edit: &EditState, slots: &[Slot], length: f32, page: usize) -> Option<Plan> {
    let (id, pos) = edit.drag.as_ref()?;
    let held = Held { id, pos: *pos, grab: edit.grab.0, width: edit.grab.1, group: edit.group };
    Some(match &edit.gallery {
        Some(variant) => drag::gallery_plan(layout, slots, held, track(length, page), variant),
        None => drag::plan(layout, slots, held, track(length, page)),
    })
}

/// A dashed box; corners are left open.
fn dashed(ui: &mut Ui<Msg>, r: Rect, width: f32, color: Color) {
    const DASH: f32 = 4.0;
    const STEP: f32 = 7.0;
    let mut x = r.x + 4.0;
    while x < r.right() - 4.0 {
        let w = DASH.min(r.right() - 4.0 - x);
        ui.fill(Rect::new(x, r.y, w, width), 0.0, color);
        ui.fill(Rect::new(x, r.bottom() - width, w, width), 0.0, color);
        x += STEP;
    }
    let mut y = r.y + 4.0;
    while y < r.bottom() - 4.0 {
        let h = DASH.min(r.bottom() - 4.0 - y);
        ui.fill(Rect::new(r.x, y, width, h), 0.0, color);
        ui.fill(Rect::new(r.right() - width, y, width, h), 0.0, color);
        y += STEP;
    }
}

/// A small caption on its own background, centred on `x`, kept inside `bar`.
fn pill(ui: &mut Ui<Msg>, text: &str, x: f32, y: f32, bar: Rect) {
    let t = ui.theme();
    let style = TextStyle::new(10.0, 400);
    let w = ui.measure(text, &style).x.ceil() + 14.0;
    let left = (x - w / 2.0).min(bar.right() - w).max(bar.x);
    let at = Rect::new(left, y.min(bar.bottom() - 15.0).max(bar.y), w, 15.0);
    ui.fill(at, 7.5, t.popup_solid);
    ui.stroke(at, 7.5, 1.0, t.accent_line);
    ui.draw_text(text, at, &style, t.text, TextOpts { align: TextAlign::Center, ellipsis: false });
}

fn label(label: Label, vertical: bool) -> String {
    match label {
        Label::Join => tr("join").into(),
        Label::IntoGroup => tr("into group").into(),
        Label::NewGroup(None) => tr("new group").into(),
        Label::NewGroup(Some(i)) => {
            let names = if vertical {
                ["top edge", "¼", "⅓", "center", "⅔", "¾", "bottom edge"]
            } else {
                ["left edge", "¼", "⅓", "center", "⅔", "¾", "right edge"]
            };
            format!("{} · {}", tr("new group"), tr(names[i.min(6)]))
        }
    }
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

fn app(ui: &mut Ui<Msg>, data: &BarData, index: usize, r: Rect) {
    let t = ui.theme();
    let a = &data.apps[index];
    let moving = matches!(data.app_drop.as_ref().map(|d| d.slot), Some(AppSlot::Move { from, .. }) if from == index);
    if moving {
        let id = ui.make_id("app");
        ui.widget(id, r, Spec::clickable(Role::Button, &a.name, Msg::Activate(index)));
    } else {
        hit(ui, "app", r, &a.name, Msg::Activate(index));
    }
    let icon = Rect::new(r.x + (r.w - 24.0) / 2.0, r.y + (r.h - 24.0) / 2.0, 24.0, 24.0);
    let draw = |ui: &mut Ui<Msg>| match a.icon {
        Some(id) => ui.image(id, icon),
        None => ui.glyph('\u{E8A5}', icon, t.icon),
    };
    if moving {
        ui.opacity(0.55, draw);
    } else {
        draw(ui);
    }
    if a.running {
        let color = if a.attention {
            t.warn
        } else if a.active {
            t.accent
        } else {
            t.text_faint
        };
        ui.fill(Rect::new(r.x + r.w / 2.0 - 6.0, r.bottom() - 3.0, 12.0, 2.0), 1.0, color);
    }
}

fn drop_slot_face(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let icon = Rect::new(r.x + (r.w - 24.0) / 2.0, r.y + (r.h - 24.0) / 2.0, 24.0, 24.0);
    ui.opacity(0.55, |ui| match data.app_drop.as_ref().and_then(|d| d.icon) {
        Some(id) => ui.image(id, icon),
        None => ui.glyph('\u{E8A5}', icon, t.icon),
    });
}

fn network_glyph(data: &BarData) -> char {
    match (data.system.wifi, data.system.network) {
        (true, _) => '\u{E701}',
        (false, true) => '\u{E839}',
        (false, false) => '\u{E871}',
    }
}

fn volume_glyph(data: &BarData) -> char {
    if volume_look::silent(data.system.volume.unwrap_or(0.0), data.system.muted) {
        '\u{E74F}'
    } else {
        '\u{E767}'
    }
}

/// Network, volume and battery in one button.
fn quick_status(ui: &mut Ui<Msg>, data: &BarData, r: Rect, compact: bool) {
    let color = data.actions.ink(PanelKind::Quick, ui.theme());
    let network = |ui: &mut Ui<Msg>, at: Rect| {
        if data.system.wifi {
            lucide::draw(ui, Icon::Wifi, at, 18.0, color);
        } else {
            ui.glyph(network_glyph(data), at, color);
        }
    };
    if compact {
        return network(ui, r);
    }
    let level = data.system.volume.unwrap_or(0.0);
    let volume = if volume_look::silent(level, data.system.muted) {
        Icon::VolumeOff
    } else {
        Icon::Speaker(volume_look::waves(volume_look::percent(level)))
    };
    let status = data.system.battery_status();
    let battery = data.system.battery.map(|_| super::bar_faces_view::battery_icon(&status));
    let count = 2.0 + f32::from(u8::from(battery.is_some()));
    let x = r.x + (r.w - 18.0 * count - 6.0 * (count - 1.0)) / 2.0;
    let cell = |i: f32| Rect::new(x + i * 24.0, r.y, 18.0, r.h);
    network(ui, cell(0.0));
    lucide::draw(ui, volume, cell(1.0), 18.0, color);
    if let Some(icon) = battery {
        lucide::draw(ui, icon, cell(2.0), 18.0, color);
    }
}

/// `UK` is the Windows name; the bar writes it as the old one did.
pub(super) fn layout_label(code: &str) -> &str {
    match code {
        "UK" => "УКР",
        "EN" => "ENG",
        other => other,
    }
}

/// The hover text of one unit of the bar.
fn tooltip(data: &BarData, u: Unit) -> Option<String> {
    let e = &data.layout.entries[u.entry];
    match u.part {
        Part::App(i) => return data.apps.get(i).map(|a| a.name.clone()),
        Part::Shortcut(i) => return data.actions.shortcuts.get(i).map(|s| s.0.name.clone()),
        Part::DropSlot => return None,
        _ if e.id == "notifications" => {
            let unread = data.notifications.unread;
            return Some(if unread > 0 {
                tr("Notifications ({n} unread)").replace("{n}", &unread.to_string())
            } else {
                tr("Notifications").into()
            });
        }
        _ if e.id == WIDGET => return Some(data.speed.face().text()),
        _ => {}
    }
    let voice = match pill_state(&data.pill, data.now) {
        PillView::Listening { .. } => tr("Listening"),
        PillView::Thinking => tr("Thinking"),
        PillView::Speaking => tr("Speaking"),
        _ => tr("Ready"),
    };
    let timer = &data.actions.timer;
    let facts = bar_tooltip::Facts {
        battery: data.system.battery.map(|level| (level, data.system.charging)),
        battery_status: Some(data.system.battery_status()),
        volume: data.system.volume.map(|v| (v, data.system.muted)),
        weather: data.weather_tooltip.as_deref().or(data.weather.as_deref()),
        readings: Some(&data.readings),
        quota_window: &e.window,
        voice,
        track: data.actions.music.as_ref().map(|m| m.title.as_str()),
        player: Some(&data.actions.player.choice),
        player_starting: data.actions.player.starting,
        recorder: data.actions.recorder,
        timers: timer.timers.len(),
        timer_title: timer.timers.first().map(|t| t.0.as_str()),
        phase: timer.pomodoro.as_ref().map(|p| p.phase),
        pomodoros: timer.completed,
        downloads_newest: data.tools.downloads.files.first().map(|f| f.name.as_str()),
    };
    bar_tooltip::text(&e.id, &e.variant, &facts)
}

/// Whether widget `id` is the button of the open popup.
fn opens(kind: PanelKind, id: &str) -> bool {
    match kind {
        PanelKind::Password => id == "password",
        PanelKind::Recorder => id == "recorder",
        PanelKind::Tray => id == "tray",
        PanelKind::Notifications => id == "notifications",
        PanelKind::Downloads => id == "downloads",
        PanelKind::Volume => id == "volume",
        PanelKind::Player => id == "music",
        PanelKind::SystemLoad => matches!(id, "cpu" | "ram" | "gpu" | "network" | "ping" | "hardware"),
        PanelKind::Battery => id == "battery",
        PanelKind::Network => id == WIDGET,
        PanelKind::Quota(i) => echo_core::quota_view::IDS.get(usize::from(i)) == Some(&id),
        PanelKind::Quick => matches!(id, "quick_panel" | "quick_settings"),
        // The aliases widget lights its own button; the old timer chip was never lit.
        _ => false,
    }
}

fn bar_mark(id: &str, data: &BarData) -> Option<&'static str> {
    match id {
        "notifications" => Some("bar:notifications"),
        "downloads" => Some("bar:downloads"),
        "clock" => Some("bar:clock"),
        "weather" => Some("bar:weather"),
        "password" => Some("bar:password"),
        "filesearch" => Some("bar:filesearch"),
        "music"
            if data.actions.music.is_some()
                || !matches!(data.actions.player.choice, echo_core::hub::PlayerChoice::Nothing) =>
        {
            Some("bar:music")
        }
        _ => None,
    }
}

/// One widget with its tooltip, highlighted while its popup is open.
fn unit(ui: &mut Ui<Msg>, data: &BarData, u: Unit, r: Rect, compact: bool, vertical: bool) {
    draw_unit(ui, data, u, r, compact, vertical, true);
}

fn draw_unit(ui: &mut Ui<Msg>, data: &BarData, u: Unit, r: Rect, compact: bool, vertical: bool, show_marks: bool) {
    let id = &data.layout.entries[u.entry].id;
    if data.actions.open.is_some_and(|k| opens(k, id)) {
        let t = ui.theme();
        ui.fill(r, t.radius_md, t.accent_bg);
    }
    ui.tooltip_over(tooltip(data, u), |ui| face(ui, data, u, r, compact, vertical));
    if show_marks && data.edit.is_none() && matches!(u.part, Part::Whole) {
        if let Some(tone) = bar_mark(id, data).and_then(super::feature_marks::tone) {
            super::feature_marks::dot(ui, r.right() - 7.0, r.y + 7.0, tone);
        }
    }
}

fn face(ui: &mut Ui<Msg>, data: &BarData, u: Unit, r: Rect, compact: bool, vertical: bool) {
    let e = &data.layout.entries[u.entry];
    let t = ui.theme();
    let action = |kind| ActionItem { kind, variant: e.variant.clone() };
    let kind = match e.id.as_str() {
        "music" => Some(ActionKind::Music),
        "start" => Some(ActionKind::Start),
        "filesearch" => Some(ActionKind::Files),
        "terminal" => Some(ActionKind::Terminal),
        "aliases" => Some(ActionKind::Aliases),
        "recorder" => Some(ActionKind::Recorder),
        "timer" => Some(ActionKind::Timer),
        _ => None,
    };
    if let Some(kind) = kind {
        return actions_view::draw(ui, &data.actions, &action(kind), r, compact, vertical);
    }
    if super::bar_tools::draw(ui, data, &e.id, &e.variant, r, compact, vertical) {
        return;
    }
    if super::bar_faces_view::draw(ui, data, &e.id, &e.variant, r, compact) {
        return;
    }
    match (e.id.as_str(), u.part) {
        ("pinned", Part::Shortcut(i)) => {
            actions_view::draw(ui, &data.actions, &action(ActionKind::Shortcut(i)), r, compact, vertical)
        }
        ("pinned", Part::App(i)) => app(ui, data, i, r),
        ("pinned", Part::DropSlot) => drop_slot_face(ui, data, r),
        ("notifications", _) => bell_face(ui, data, r),
        ("echo", _) => view::draw_pill(ui, r, data, compact),
        ("clock", _) => {
            hit(ui, "clock", r, tr("Calendar"), Msg::Open(PanelKind::Calendar));
            view::label(ui, &data.clock, r, true);
        }
        ("volume", _) => {
            let text = data.system.volume.map_or_else(|| tr("Unavailable").into(), |v| format!("{:.0}%", v * 100.0));
            let icon = compact || e.variant == "icon";
            view::widget(ui, r, "volume", volume_glyph(data), &text, Msg::Open(PanelKind::Volume), icon);
        }
        ("weather", _) => {
            let full = data.weather.as_deref().unwrap_or(tr("Weather unavailable"));
            hit(ui, "weather", r, full, Msg::Open(PanelKind::Weather));
            super::bar_faces_view::weather(ui, data.weather.as_deref().unwrap_or("—"), "", r);
        }
        ("layout", _) => {
            hit(ui, "keyboard", r, tr("Keyboard layout"), Msg::Open(PanelKind::Keyboard));
            let opts = TextOpts { align: TextAlign::Center, ellipsis: false };
            ui.draw_text(layout_label(&data.system.layout), r, &TextStyle::new(14.0, 600), t.icon, opts);
        }
        ("quick_panel" | "quick_settings", _) => {
            hit(ui, "quick", r, tr("Quick panel"), Msg::Open(PanelKind::Quick));
            quick_status(ui, data, r, compact);
        }
        (id, _) => {
            // Widgets without their own face yet show their gallery glyph.
            let Some(w) = catalog::widget(id) else { return };
            if matches!(id, "wifi" | "bluetooth" | "quick_toggles" | "hotspot" | "airplane") {
                hit(ui, "toggle", r, w.title(), Msg::Open(PanelKind::Quick));
            } else {
                ui.block(r, w.title());
            }
            ui.glyph(w.glyph, r, t.icon);
        }
    }
}

fn bell_face(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let unread = data.notifications.unread;
    let label = if unread > 0 {
        tr("Notifications ({n} unread)").replace("{n}", &unread.to_string())
    } else {
        tr("Notifications").into()
    };
    hit(ui, "notif-bell", r, &label, Msg::Open(PanelKind::Notifications));
    let icon_color = if data.notifications.access_denied { t.warn } else { t.icon };
    let bell_r = Rect::new(r.center().x - 12.0, r.center().y - 12.0, 24.0, 24.0);
    ui.clip(bell_r, 0.0, |ui| lucide::draw(ui, Icon::Bell, bell_r, 20.0, icon_color));
    if unread > 0 {
        let text = if unread > 99 { "99+".into() } else { unread.to_string() };
        let style = TextStyle::new(10.0, 700);
        let w = (ui.measure(&text, &style).x + 7.0).max(15.0);
        let dot = Rect::new(r.x + r.w / 2.0 + 3.0, r.y + r.h / 2.0 + 1.0, w, 15.0);
        ui.fill(dot, 7.5, t.accent);
        ui.draw_text(&text, dot, &style, t.on_accent, TextOpts { align: TextAlign::Center, ellipsis: false });
    }
}

/// One widget drawn as on the bar, for the gallery tiles.
pub(super) fn preview(ui: &mut Ui<Msg>, data: &BarData, entry: usize, r: Rect) {
    draw_unit(ui, data, Unit { entry, part: Part::Whole, width: r.w, divided: false }, r, false, false, false);
}

/// The thin line between the pinned buttons and the running ones; `slot` spans the bar's row.
fn app_divider(ui: &mut Ui<Msg>, slot: Rect, vertical: bool) {
    const LENGTH: f32 = 24.0;
    let line = if vertical {
        Rect::new(slot.x + (slot.w - LENGTH) / 2.0, slot.y, LENGTH, slot.h)
    } else {
        Rect::new(slot.x, slot.y + (slot.h - LENGTH) / 2.0, slot.w, LENGTH)
    };
    let color = ui.theme().divider;
    ui.fill(line, 0.5, color);
}

/// No visible box: a clear full-height fill marks the island the motion layers move.
fn card(ui: &mut Ui<Msg>, r: Rect) {
    ui.fill(r, 0.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 });
}

/// The row the widgets sit in, centred across the bar.
pub(super) fn row(r: Rect, vertical: bool) -> Rect {
    let cross = if vertical { r.w } else { r.h };
    let inset = ((cross - if vertical { 48.0 } else { 44.0 }) / 2.0).max(0.0);
    if vertical {
        Rect::new(r.x + inset, r.y, r.w - 2.0 * inset, r.h)
    } else {
        Rect::new(r.x, r.y + inset, r.w, r.h - 2.0 * inset)
    }
}

/// What does not scroll at the start and end of the bar.
pub fn insets(editing: bool) -> (f32, f32) {
    if editing {
        (EDIT_EDGE, EDIT_EDGE)
    } else {
        (EDGE, END)
    }
}

pub(super) fn content(data: &BarData, vertical: bool, length: f32) -> Content {
    Content {
        apps: data.apps.len(),
        pinned_apps: data.apps.iter().take_while(|a| a.pinned).count(),
        app_slot: data.app_drop.as_ref().map(|d| d.slot),
        battery: data.system.battery.is_some()
            || data.system.battery_state.is_some_and(|b| b.available && !b.has_battery),
        ticker: data.readings.crypto.as_ref().map_or(0.0, echo_core::bar_faces::ticker_width),
        compact: vertical || length < 700.0,
        editing: data.edit.is_some(),
        music: room(data.actions.music.is_some(), hides_idle(&data.layout), data.edit.is_some()),
    }
}

/// Where the pill stands, DIPs along the bar's room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillSpot {
    pub page: usize,
    pub x: f32,
    pub width: f32,
    pub room: f32,
    pub max_scroll: f32,
}

/// The pill on a bar `length` long, wherever the running buttons pushed it; `None` without one.
/// The one on `page` goes first.
pub fn pill_spot(data: &BarData, vertical: bool, length: f32, page: usize) -> Option<PillSpot> {
    let (lead, tail) = insets(data.edit.is_some());
    let room = (length - lead - tail).max(0.0);
    let p = place::place(&data.layout, content(data, vertical, length), room);
    let pills =
        || p.items.iter().filter(|i| data.layout.entries[i.unit.entry].id == "echo" && i.unit.part == Part::Whole);
    let item = pills().find(|i| i.page == page).or_else(|| pills().next())?;
    let max_scroll = if item.page + 1 == p.pages { p.last_scroll } else { 0.0 };
    Some(PillSpot { page: item.page, x: item.x, width: item.unit.width, room, max_scroll })
}

/// Draws the bar at screen position `pos` (between two while sliding); returns the number of screens.
pub fn bar(ui: &mut Ui<Msg>, data: &BarData, vertical: bool, scroll: f64, pos: f32) -> (usize, f32) {
    let r = ui.remaining();
    let t = ui.theme();
    let axis = Axis { bar: r, vertical };
    let inner = Axis { bar: row(r, vertical), vertical };
    let length = if vertical { r.h } else { r.w };
    let layout = &data.layout;
    let edit = data.edit.as_ref();
    let content = content(data, vertical, length);
    // Catches the right click that opens edit mode, and drops into free space.
    ui.block(r, tr("Bar"));
    if edit.is_some() {
        // One island for the whole bar, so that markers between the widgets show.
        ui.fill(r, 0.0, Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 });
    }
    let pages = place::screens(&layout.entries).len();
    let (lead, tail) = insets(edit.is_some());
    let room = (length - lead - tail).max(0.0);
    let p = place::place(layout, content, room);
    let pos = pos.clamp(0.0, (pages - 1) as f32);
    let page = pos.round() as usize;
    // Only the last screen can be too full; the others have spilled over already.
    let scrolled = |screen: usize| if screen + 1 == pages { (scroll as f32).min(p.last_scroll) } else { 0.0 };
    let shift = |screen: usize| lead + (screen as f32 - pos) * length - scrolled(screen);
    let visible = |screen: usize| (screen as f32 - pos).abs() < 1.0;
    let window = axis.at(lead, room);
    ui.clip(window, t.radius_lg, |ui| {
        for c in p.cards.iter().filter(|c| edit.is_none() && visible(c.page)) {
            card(ui, axis.at(c.x + shift(c.page), c.width));
        }
        let draw = |ui: &mut Ui<Msg>| {
            for (n, item) in p.items.iter().enumerate().filter(|(_, i)| visible(i.page)) {
                // Not drawn when the running buttons spilled to the next screen.
                if item.unit.divided && n > 0 && p.items[n - 1].page == item.page {
                    let x = item.x + shift(item.page) - (place::DIVIDER_GAP + 1.0) / 2.0;
                    app_divider(ui, inner.at(x, 1.0), vertical);
                }
                let at = inner.at(item.x + shift(item.page), item.unit.width);
                if at.intersect(&window).is_empty() {
                    continue;
                }
                let key = (item.unit.entry, format!("{:?}", item.unit.part));
                ui.with_id(&key, |ui| unit(ui, data, item.unit, at, content.compact, vertical));
            }
        };
        if edit.is_some() {
            ui.opacity(0.75, draw);
        } else {
            draw(ui);
        }
    });
    if let Some(edit) = edit {
        let view = EditView { data, edit, p: &p, axis, inner, length, content };
        edit_overlay(ui, &view, page, shift(page));
    }
    (pages, p.last_scroll)
}

struct EditView<'a> {
    data: &'a BarData,
    edit: &'a EditState,
    p: &'a Placement,
    axis: Axis,
    inner: Axis,
    length: f32,
    content: Content,
}

/// Everything edit mode adds: hover outlines, the drag markers and the length handles.
fn edit_overlay(ui: &mut Ui<Msg>, v: &EditView<'_>, page: usize, shift: f32) {
    let t = ui.theme();
    let EditView { data, edit, p, ref axis, ref inner, length, content } = *v;
    let layout = &data.layout;
    let vertical = axis.vertical;
    let bar = axis.bar;
    let list = slots(layout, p, page, shift);
    let mut hovered = None;
    for s in &list {
        let at = inner.at(s.start, s.end - s.start);
        let name = catalog::widget(&s.id).map_or(s.id.as_str(), |w| w.title());
        let id = ui.with_id(&("edit", &s.id), |ui| ui.make_id("slot"));
        let action = Msg::Edit(EditMsg::Select(s.id.clone()));
        if ui.widget(id, at, Spec::clickable(Role::Button, name, action)).hovered && edit.drag.is_none() {
            dashed(ui, at.inflate(2.0), 1.0, t.accent_line_strong);
            hovered = Some(s.id.clone());
        }
    }
    if list.is_empty() {
        let opts = TextOpts { align: TextAlign::Center, ellipsis: true };
        ui.draw_text(tr("Empty screen: drag widgets here"), bar, &t.font_caption, t.text_faint, opts);
    }
    let groups = drag::groups(layout, &list);
    group_grips(ui, v, &groups, hovered.as_deref());
    // The marker says where it lands, so it goes when a release would not land on the bar.
    if edit.aim != Release::OnBar {
        drag_image(ui, v);
    } else if let Some(plan) = drag_plan(layout, edit, &list, length, page) {
        let row = inner.bar;
        for g in &groups {
            let x = g.start + g.at * (g.end - g.start);
            let tick = if vertical {
                Rect::new(row.right() - 1.0, bar.y + x - 1.0, 6.0, 2.0)
            } else {
                Rect::new(bar.x + x - 1.0, row.bottom() - 1.0, 2.0, 6.0)
            };
            ui.fill(tick, 1.0, t.accent);
        }
        if let Some(x) = plan.snap_line {
            dashed(ui, axis.at(x - 0.5, 1.0), 1.0, t.accent);
        }
        if let Some((x, w)) = plan.ring {
            let at = inner.at(x, w);
            ui.fill(at, t.radius_lg, t.accent_bg);
            ui.stroke(at, t.radius_lg, 2.0, t.accent);
        }
        if let Some(x) = plan.line {
            let at = axis.at(x - 1.0, 2.0);
            let at = if vertical {
                Rect::new(at.x + 4.0, at.y, at.w - 8.0, 2.0)
            } else {
                Rect::new(at.x, at.y + 4.0, 2.0, at.h - 8.0)
            };
            ui.fill(at, 1.0, t.accent);
        }
        let ghost = plan.ghost.map(|(x, w)| {
            let at = axis.at(x, w);
            if vertical {
                Rect::new(at.x + 6.0, at.y, at.w - 12.0, at.h)
            } else {
                Rect::new(at.x, at.y + 6.0, at.w, at.h - 12.0)
            }
        });
        if let Some(at) = ghost {
            ui.fill(at, t.radius_lg, t.accent_bg);
            dashed(ui, at, 1.5, t.accent);
        }
        drag_image(ui, v);
        let text = label(plan.label, vertical);
        match ghost.or_else(|| plan.ring.map(|(x, w)| inner.at(x, w))) {
            Some(at) => pill(ui, &text, at.x + at.w / 2.0, at.bottom() - 9.0, bar),
            None => pill(ui, &text, bar.x + bar.w / 2.0, bar.y, bar),
        }
    }
    // The handles: short rounded bars at both ends.
    for (end, x) in [(false, 0.0), (true, length - HANDLE)] {
        let at = axis.at(x, HANDLE);
        hit(ui, if end { "length-end" } else { "length-start" }, at, tr("Bar length"), Msg::Edit(EditMsg::Handle(end)));
        let grip = if vertical {
            Rect::new(at.x + at.w * 0.2, at.y, at.w * 0.6, at.h)
        } else {
            Rect::new(at.x, at.y + at.h * 0.2, at.w, at.h * 0.6)
        };
        ui.fill(grip, 4.0, t.accent.mul_alpha(0.8));
    }
    if edit.resizing {
        let screens = place::screens(&layout.entries).len().max(place::place(layout, content, length).pages);
        pill(ui, &format!("{}: {screens}", tr("Screens")), bar.x + bar.w / 2.0, bar.y + 1.0, bar);
    }
}

/// Width of a group grip along the bar.
const GRIP: f32 = 32.0;

/// A grip at the near edge of every group of two or more: shown over its group, drags it whole.
/// It is there even while hidden, and its click names the members for Alt-drag.
fn group_grips(ui: &mut Ui<Msg>, v: &EditView<'_>, groups: &[drag::Group], hovered: Option<&str>) {
    let t = ui.theme();
    let (bar, row, vertical) = (v.axis.bar, v.inner.bar, v.axis.vertical);
    // The free margin beside the row of widgets.
    let depth = if vertical { row.x - bar.x } else { row.y - bar.y }.max(10.0);
    for g in groups {
        let members = g.members();
        if members.len() < 2 {
            continue;
        }
        let along = v.axis.at((g.start + g.end - GRIP) / 2.0, GRIP);
        let at = if vertical { Rect::new(bar.x, along.y, depth, GRIP) } else { Rect::new(along.x, bar.y, GRIP, depth) };
        let over = hovered.is_some_and(|h| members.iter().any(|m| m == h));
        let id = ui.with_id(&("grip", &members[0]), |ui| ui.make_id("grip"));
        let action = Msg::Edit(EditMsg::SelectGroup(members));
        let response = ui.widget(id, at, Spec::clickable(Role::Button, tr("Move group"), action));
        if v.edit.drag.is_some() || !(over || response.hovered) {
            continue;
        }
        let frame = v.inner.at(g.start - 5.0, g.end - g.start + 10.0).inflate(3.0);
        dashed(ui, frame, 1.0, t.accent_line);
        let mid = (at.x + at.w / 2.0, at.y + at.h / 2.0);
        let plate = if vertical {
            Rect::new(mid.0 - 4.0, mid.1 - 13.0, 8.0, 26.0)
        } else {
            Rect::new(mid.0 - 13.0, mid.1 - 4.0, 26.0, 8.0)
        };
        ui.fill(plate, 4.0, t.popup_solid);
        ui.stroke(plate, 4.0, 1.0, t.accent);
        for i in [-1.0, 0.0, 1.0] {
            let step = i * 5.0;
            let (x, y) = if vertical { (mid.0, mid.1 + step) } else { (mid.0 + step, mid.1) };
            ui.fill(Rect::new(x - 1.5, y - 1.5, 3.0, 3.0), 1.5, t.accent);
        }
    }
}

/// The dragged widget or group itself, half through, under the pointer.
fn drag_image(ui: &mut Ui<Msg>, v: &EditView<'_>) {
    let t = ui.theme();
    let Some((id, pos)) = &v.edit.drag else { return };
    if let Some(variant) = &v.edit.gallery {
        if v.edit.aim != Release::OnBar {
            return;
        }
        let mut data = super::gallery_view::sample(v.data);
        data.layout.entries = vec![echo_core::settings::BarEntry {
            id: id.clone(),
            r#type: "widget".into(),
            variant: variant.clone(),
            ..Default::default()
        }];
        let at = v.inner.at(pos - v.edit.grab.0, v.edit.grab.1);
        ui.fill(at, t.radius_lg, t.popup_solid.mul_alpha(0.85));
        ui.opacity(0.7, |ui| {
            ui.with_id(&"gallery-drag-image", |ui| {
                unit(
                    ui,
                    &data,
                    Unit { entry: 0, part: Part::Whole, width: at.w, divided: false },
                    at,
                    v.content.compact,
                    v.axis.vertical,
                );
            });
        });
        return;
    }
    let layout = &v.data.layout;
    let moving = if v.edit.group { group::members(layout, id) } else { vec![id.clone()] };
    let held = |i: &&place::Placed| moving.contains(&layout.entries[i.unit.entry].id);
    let Some(first) = v.p.items.iter().find(held) else { return };
    // Offsets only make sense within one screen.
    let items: Vec<_> = v.p.items.iter().filter(held).filter(|i| i.page == first.page).collect();
    let start = pos - v.edit.grab.0;
    ui.fill(v.inner.at(start, v.edit.grab.1), t.radius_lg, t.popup_solid.mul_alpha(0.85));
    ui.opacity(0.7, |ui| {
        ui.with_id(&"drag-image", |ui| {
            for item in &items {
                let at = v.inner.at(start + item.x - first.x, item.unit.width);
                let key = (item.unit.entry, format!("{:?}", item.unit.part));
                ui.with_id(&key, |ui| unit(ui, v.data, item.unit, at, v.content.compact, v.axis.vertical));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::render;
    use crate::shell::view::AppDropPreview;
    use echo_ui::{DrawOp, ImageId, Input, RecordingCanvas, Session, Theme};

    #[test]
    fn drop_slot_draws_faded_preview_without_accent_line() {
        let mut data = render::sample_data();
        let preview_id = ImageId(999);
        data.app_drop =
            Some(AppDropPreview { slot: AppSlot::Insert(0), icon: Some(preview_id), name: "Preview".into() });
        let mut canvas = RecordingCanvas::new();
        let bounds = Rect::new(0.0, 0.0, 1200.0, 64.0);
        let t = Theme::dark();
        Session::<Msg>::new().paint(&mut canvas, &t, 1.0, &Input::default(), &[], bounds, |ui| {
            bar(ui, &data, false, 0.0, 0.0);
        });
        assert!(canvas.ops.iter().any(|op| matches!(op, DrawOp::Image { id, .. } if *id == preview_id)));
        assert!(!canvas.ops.iter().any(|op| matches!(
            op,
            DrawOp::FillRRect { rect, color, .. }
                if *color == t.accent && (rect.w - 2.0).abs() < 0.1
        )));
    }
}
