//! The "Widgets" page above the bar: dock controls, the categorised gallery with
//! live previews, and the bar's screens.

use std::hash::{DefaultHasher, Hash, Hasher};

use echo_core::{
    bar_actions::RecorderChip,
    bar_edit::{
        catalog::{self, Widget, FAMILIES},
        edit::{EditMsg, EditState},
        group,
        place::{self, Content},
        release::{self, Release},
    },
    bar_faces::{Crypto, Readings},
    bar_mode::BarMode,
    i18n::{tr, tr_in},
    quota_view::{Quota, Window},
    settings::{variants, BarEntry, BarLayout},
};
use echo_ui::{Color, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, Theme, ThemeKind, Ui};

use super::actions_view::{ActionsData, MusicView};
use super::edit_menu;
use super::feature_marks as marks;
use super::gallery_icons::{self as icons, Mark};
use super::lucide::{self, Icon};
use super::scroll_layer::ScrollSpec;
use super::view::{BarData, Msg};

/// The size on a large monitor; the screen shrinks it to the work area.
pub const SIZE_DIP: (i32, i32) = (1120, 860);

const TOP: f32 = 67.0;
const SIDE: f32 = 232.0;
const HEADER: f32 = 55.0;
const STRIP: f32 = 98.0;
/// The strip without screen cards.
const STRIP_ONE: f32 = 50.0;
const PAD: f32 = 20.0;
const TILE_H: f32 = 72.0;
const TILE_PAD: f32 = 14.0;
/// Head, description, tiles and captions of one widget.
const BLOCK_H: f32 = 18.0 + 6.0 + 16.0 + 6.0 + TILE_H + 5.0 + 14.0;

fn msg(m: EditMsg) -> Msg {
    Msg::Edit(m)
}

fn put(ui: &mut Ui<Msg>, s: &str, r: Rect, size: f32, weight: u16, color: Color, align: TextAlign) {
    ui.draw_text(s, r, &TextStyle::new(size, weight), color, TextOpts { align, ellipsis: true });
}

fn width(ui: &mut Ui<Msg>, s: &str, size: f32, weight: u16) -> f32 {
    ui.measure(s, &TextStyle::new(size, weight)).x.ceil() + 1.0
}

/// An invisible button over `r`; true while the pointer is on it.
fn hot(ui: &mut Ui<Msg>, key: impl std::hash::Hash, r: Rect, name: &str, m: EditMsg) -> bool {
    let id = ui.make_id(&key);
    let response = ui.widget(id, r, Spec::clickable(Role::Button, name, msg(m)));
    response.hovered || response.pressed
}

/// A bordered choice of a segmented row.
fn choice(ui: &mut Ui<Msg>, r: Rect, text: &str, size: f32, on: bool, m: EditMsg) {
    let t = ui.theme();
    let hover = hot(ui, ("choice", text), r, text, m);
    ui.fill(
        r,
        6.0,
        if on {
            t.accent_bg
        } else if hover {
            t.fill_hover
        } else {
            t.fill
        },
    );
    ui.stroke(r, 6.0, 1.0, if on { t.accent_line } else { t.line });
    put(ui, text, r, size, 400, t.text, TextAlign::Center);
}

type Tip = Option<(Rect, String)>;

fn top(ui: &mut Ui<Msg>, layout: &BarLayout, r: Rect) {
    let t = ui.theme();
    let caption = |ui: &mut Ui<Msg>, s: &str, x: f32, y: f32| {
        put(ui, s, Rect::new(r.x + x, r.y + y, 170.0, 16.0), 12.0, 400, t.text_dim, TextAlign::Start);
    };
    caption(ui, tr("Align bar"), 8.0, 6.0);
    caption(ui, tr("Bar position"), 182.0, 2.0);
    let row = |ui: &mut Ui<Msg>, x: f32, gap: f32, pad: f32, list: &[(&str, bool, EditMsg)]| {
        let mut x = r.x + x;
        for (text, on, m) in list {
            let w = (width(ui, text, 16.0, 400) + pad).max(44.0);
            choice(ui, Rect::new(x, r.y + 27.0, w, 33.0), text, 16.0, *on, m.clone());
            x += w + gap;
        }
        x - r.x
    };
    let mode = BarMode::parse(&layout.mode);
    let align = |a: &'static str, name| (name, layout.align == a, EditMsg::Align(a));
    let end = row(
        ui,
        5.0,
        4.0,
        16.0,
        &[align("start", tr_in("align", "Start")), align("center", tr("Center")), align("end", tr("End"))],
    );
    let dock = |d: &'static str, name| (name, layout.dock == d, EditMsg::Dock(d));
    let docks =
        [dock("top", tr("Top")), dock("bottom", tr("Bottom")), dock("left", tr("Left")), dock("right", tr("Right"))];
    let end = row(ui, end + 12.0, 6.0, 26.0, &docks);
    caption(ui, tr("Bar mode"), end + 12.0, 2.0);
    let pick = |m: BarMode, name| (name, mode == m, EditMsg::Mode(m.as_str()));
    let modes = [pick(BarMode::Reserve, tr("Reserve space")), pick(BarMode::AutoHide, tr("Auto-hide"))];
    row(ui, end + 12.0, 6.0, 26.0, &modes);
}

fn sidebar(ui: &mut Ui<Msg>, edit: &EditState, counts: &[usize; 8], active: usize, r: Rect) {
    let t = ui.theme();
    let ground = match t.kind {
        ThemeKind::Dark | ThemeKind::Midnight => Color::hex(0x12_1214, 0.4),
        ThemeKind::Light | ThemeKind::HighContrast => t.bg,
    };
    ui.fill(r, 0.0, ground);
    ui.fill(Rect::new(r.right() - 1.0, r.y, 1.0, r.h), 0.0, t.line);

    let search = Rect::new(r.x + 13.0, r.y + 15.0, r.w - 25.0, 35.0);
    hot(ui, "search", search, tr("Search widgets"), EditMsg::FocusSearch);
    ui.fill(search, 8.0, t.fill);
    ui.stroke(search, 8.0, 1.0, t.line);
    icons::draw(ui, Mark::Search, Rect::new(search.x + 10.0, search.y, 14.0, search.h), 14.0, t.text_dim);
    let typed = Rect::new(search.x + 30.0, search.y, search.w - 36.0, search.h);
    if edit.query.is_empty() {
        put(ui, tr("Search widgets…"), typed, 13.0, 400, t.text_dim, TextAlign::Start);
    } else {
        put(ui, &edit.query, typed, 13.0, 400, t.text, TextAlign::Start);
    }

    let mut y = r.y + 62.0;
    for (i, name) in FAMILIES.iter().enumerate() {
        let at = Rect::new(search.x, y, search.w, 35.5);
        let on = i == active && counts[i] > 0;
        let hover = counts[i] > 0 && hot(ui, ("family", i), at, tr(name), EditMsg::Family(i));
        if on || hover {
            ui.fill(at, 8.0, if on { t.accent_bg } else { t.hover });
        }
        let ink = if on || hover { t.text } else { t.text_dim };
        let ink = if counts[i] == 0 { ink.mul_alpha(0.4) } else { ink };
        let mark = Rect::new(at.x + 10.0, at.y, 15.0, at.h);
        icons::draw(ui, icons::FAMILY[i], mark, 15.0, if on { t.icon } else { ink });
        put(ui, tr(name), Rect::new(at.x + 34.0, at.y, at.w - 62.0, at.h), 13.0, 400, ink, TextAlign::Start);
        let count = Rect::new(at.right() - 34.0, at.y, 24.0, at.h);
        put(ui, &counts[i].to_string(), count, 11.0, 400, if on { t.icon } else { t.text_faint }, TextAlign::End);
        let family_tone = catalog::family(i).fold(None, |acc, w| match (acc, marks::tone(&format!("bar:{}", w.id))) {
            (Some(marks::Tone::New), _) | (_, Some(marks::Tone::New)) => Some(marks::Tone::New),
            (Some(t), _) | (_, Some(t)) => Some(t),
            (None, None) => None,
        });
        if let Some(tone) = family_tone {
            marks::dot(ui, at.right() - 34.0, at.center().y, tone);
        }
        y += 37.4;
    }

    let line = r.bottom() - 59.0;
    ui.fill(Rect::new(search.x, line, search.w, 1.0), 0.0, t.line);
    let help = Rect::new(search.x, line + 9.0, search.w, 34.0);
    let help_hover = hot(ui, "how", help, tr("How it works"), EditMsg::Help);
    if help_hover || edit.help {
        marks::mark(&["gallery:drag"]);
        ui.fill(help, 8.0, if edit.help { t.accent_bg } else { t.hover });
    } else if let Some(tone) = marks::tone("gallery:drag") {
        marks::dot(ui, help.right() - 14.0, help.center().y, tone);
    }
    icons::draw(ui, Mark::Help, Rect::new(help.x + 10.0, help.y, 15.0, help.h), 15.0, t.text_dim);
    put(
        ui,
        tr("How it works"),
        Rect::new(help.x + 34.0, help.y, 160.0, help.h),
        13.0,
        400,
        t.text_dim,
        TextAlign::Start,
    );
}

fn header(ui: &mut Ui<Msg>, edit: &EditState, total: usize, on_bar: usize, hint: bool, r: Rect) {
    let t = ui.theme();
    let title = tr("Widgets");
    let w = width(ui, title, 15.0, 600);
    let mid = r.y + 29.0;
    put(ui, title, Rect::new(r.x + 18.0, mid - 11.0, w, 22.0), 15.0, 600, t.text, TextAlign::Start);
    let text = format!("{total} · {on_bar} {}", tr("on bar"));
    let chip = Rect::new(r.x + 28.0 + w, mid - 11.0, width(ui, &text, 11.0, 400) + 17.0, 22.0);
    ui.fill(chip, 11.0, t.accent_bg);
    put(ui, &text, chip, 11.0, 400, t.icon, TextAlign::Center);
    let help = Rect::new(r.right() - 81.0, mid - 14.0, 28.0, 28.0);
    if hint {
        let text = tr("Drop here to remove it from the bar");
        let w = width(ui, text, 12.0, 400).min(help.x - chip.right() - 40.0);
        let at = Rect::new(help.x - 12.0 - w, mid - 11.0, w, 22.0);
        ui.glyph(edit_menu::BIN, Rect::new(at.x - 20.0, at.y, 14.0, at.h), t.text_dim);
        put(ui, text, at, 12.0, 400, t.text_dim, TextAlign::Start);
    }
    if hot(ui, "help", help, tr("How it works"), EditMsg::Help) || edit.help {
        ui.fill(help, 8.0, if edit.help { t.accent_bg } else { t.hover });
    }
    put(ui, "?", help, 14.0, 600, if edit.help { t.icon } else { t.text_dim }, TextAlign::Center);
    let close = Rect::new(r.right() - 47.0, mid - 13.0, 28.0, 28.0);
    if hot(ui, "close", close, tr("Close"), EditMsg::Toggle) {
        ui.fill(close, 8.0, t.hover);
    }
    put(ui, "×", Rect::new(close.x, close.y - 2.0, close.w, close.h), 22.0, 400, t.text_dim, TextAlign::Center);
    ui.fill(Rect::new(r.x, r.bottom() - 1.0, r.w, 1.0), 0.0, t.line);
}

/// Readings that make every face show something.
pub(super) fn sample(data: &BarData) -> BarData {
    let mut s = BarData { clock: "21:34".into(), ..BarData::default() };
    s.system.date = (2026, 12, 26, 6);
    s.system.volume = Some(0.6);
    s.system.battery = Some(80);
    s.system.battery_state = Some(echo_core::battery::from_power_status(0, 0, 80, 0, 8100));
    s.system.network = true;
    s.system.wifi = true;
    s.system.layout = data.system.layout.clone();
    s.weather = Some("☁️ -1° · Kyiv".into());
    s.weather_detail = Some("↓−5° ↑1°".into());
    s.weather_card.now = Some(super::popups::weather::sample_now());
    s.speed = super::popups::speed_sample("face");
    s.readings = Readings {
        cpu: Some(37.0),
        ram: Some(68.0),
        gpu: Some(12.0),
        down: Some(3.4 * 1024.0 * 1024.0),
        up: Some(120.0 * 1024.0),
        ping_ms: Some(24),
        quota: sample_quota(),
        rate: Some(("USD".into(), 41.5, "UAH".into())),
        crypto: Some(Crypto { coin: "ETH".into(), price: 1575.0, quote: "USD".into(), change: 0.2 }),
        ..Readings::default()
    };
    s.actions = ActionsData {
        aliases: data.actions.aliases.clone(),
        music: Some(MusicView {
            title: "Paper Lighthouse".into(),
            artist: "The Northbound Owls".into(),
            playing: true,
            can_play_pause: true,
            can_prev: true,
            can_next: true,
            cover: None,
            duration_ms: 0,
            can_seek: false,
            progress: Some(0.3),
        }),
        ..ActionsData::default()
    };
    super::bar_tools::sample(&mut s);
    s
}

/// Made-up limits, so the quota tiles show what the looks do.
fn sample_quota() -> [Quota; 3] {
    let window = |id: &str, remaining| Window { id: id.into(), remaining, ..Window::default() };
    let quota = |windows| Quota { available: true, windows, ..Quota::default() };
    [
        quota(vec![window("five_hour", 38.0), window("seven_day", 72.0)]),
        quota(vec![window("primary", 66.0), window("secondary", 31.0)]),
        Quota::default(),
    ]
}

/// Variant ids of a widget's tiles; widgets without variants have one unnamed tile.
fn tiles(id: &str) -> &'static [&'static str] {
    match variants(id) {
        [] => &[""],
        v => v,
    }
}

/// The width of a face as the bar would give it.
pub(super) fn face_width(id: &str, variant: &str) -> f32 {
    match (id, variant) {
        ("echo", _) => 77.0,
        ("weather", "day") => 160.0,
        ("weather", "week") => 200.0,
        ("pinned", _) => 4.0 * 36.0 + 9.0,
        ("clock", "date") => 111.0,
        ("aliases", "row") => 44.0,
        _ => {
            let entry = BarEntry { id: id.into(), variant: variant.into(), ..BarEntry::default() };
            let c = Content { battery: true, editing: true, ..Content::default() };
            place::widget_width(&entry, c).max(44.0)
        }
    }
}

fn tile_width(id: &str, variant: &str) -> f32 {
    (face_width(id, variant) + 2.0 * TILE_PAD).min(340.0)
}

fn tiles_width(id: &str) -> f32 {
    let list = tiles(id);
    list.iter().map(|v| tile_width(id, v)).sum::<f32>() + 10.0 * (list.len() - 1) as f32
}

fn head_width(ui: &mut Ui<Msg>, w: &Widget, on: bool) -> f32 {
    let mut out = width(ui, w.title(), 13.0, 600);
    if on {
        out += 6.0 + width(ui, &format!("✓ {}", tr("On bar")), 11.0, 400);
    }
    if w.id == "echo" {
        out += 6.0 + width(ui, tr("Required"), 10.0, 400) + 12.0;
    }
    out
}

struct Page<'d> {
    data: &'d BarData,
    sample: BarData,
}

/// The face of one tile, drawn by the bar's own code.
fn face(ui: &mut Ui<Msg>, page: &mut Page<'_>, id: &str, variant: &str, tile: Rect) {
    let t = ui.theme();
    let w = tile.w - 2.0 * TILE_PAD;
    let r = Rect::new(tile.x + TILE_PAD, tile.y + TILE_PAD, w, tile.h - 2.0 * TILE_PAD);
    match id {
        "echo" => {
            let chip = Rect::new(r.x, tile.y + 19.0, r.w, 34.0);
            ui.fill(chip, 17.0, t.accent_bg);
            ui.stroke(chip, 17.0, 1.0, t.accent_line);
            lucide::draw(ui, Icon::Sparkles, Rect::new(chip.x + 12.0, chip.y, 18.0, chip.h), 18.0, t.icon);
            let label = Rect::new(chip.x + 38.0, chip.y, chip.w - 42.0, chip.h);
            put(ui, tr("Echo"), label, 12.0, 400, t.text, TextAlign::Start);
        }
        "pinned" => {
            let icons = page.data.apps.iter().filter_map(|a| a.icon).take(4);
            let mut x = r.x;
            for icon in icons {
                ui.image(icon, Rect::new(x + 6.0, r.y + (r.h - 24.0) / 2.0, 24.0, 24.0));
                x += 39.0;
            }
            if x == r.x {
                ui.glyph('\u{E71D}', r, t.icon);
            }
        }
        _ => {
            // The row keeps its dots at the right end of four cells: centre that cell.
            let r = match (id, variant) {
                ("aliases", "row") if page.sample.actions.aliases.is_empty() => {
                    Rect::new(tile.x + tile.w / 2.0 - 98.0, r.y, 112.0, r.h)
                }
                _ => r,
            };
            page.sample.actions.recorder =
                if variant == "chip" { RecorderChip::Recording { secs: 12 } } else { RecorderChip::Idle };
            page.sample.layout.entries = vec![BarEntry {
                id: id.into(),
                r#type: "widget".into(),
                variant: variant.into(),
                ..BarEntry::default()
            }];
            let sample = &page.sample;
            ui.clip(tile, 0.0, |ui| super::bar_layout_view::preview(ui, sample, 0, r));
        }
    }
}

fn block(ui: &mut Ui<Msg>, page: &mut Page<'_>, w: &Widget, at: Rect, shown: Rect, tip: &mut Tip) {
    let t = ui.theme();
    let entry = page.data.layout.entries.iter().find(|e| e.id == w.id);
    let on = entry.is_some();
    let active = entry.map(|e| match e.variant.as_str() {
        "" => tiles(w.id)[0],
        v => v,
    });
    let pointer = ui.input().pointer.filter(|p| shown.contains(*p));
    let name_w = width(ui, w.title(), 13.0, 600);
    let name = Rect::new(at.x, at.y, name_w, 18.0);
    put(ui, w.title(), name, 13.0, 600, t.text, TextAlign::Start);
    let mut x = name.right() + 6.0;
    // Pointing at the widget is enough to have seen it.
    let feature = format!("bar:{}", w.id);
    if pointer.is_some_and(|p| at.contains(p)) {
        marks::mark(&[&feature]);
    } else if let Some(tone) = marks::tone(&feature) {
        marks::dot(ui, x + 4.0, name.center().y, tone);
        x += 14.0;
    }
    if on {
        let text = format!("✓ {}", tr("On bar"));
        let tw = width(ui, &text, 11.0, 400);
        put(ui, &text, Rect::new(x, at.y + 1.0, tw, 16.0), 11.0, 400, t.accent, TextAlign::Start);
        x += tw + 6.0;
    }
    if w.id == "echo" {
        let badge = Rect::new(x, at.y + 1.0, width(ui, tr("Required"), 10.0, 400) + 12.0, 16.0);
        ui.fill(badge, 8.0, t.fill);
        put(ui, tr("Required"), badge, 10.0, 400, t.text_dim, TextAlign::Center);
    }
    let text = tr(w.description);
    let desc = Rect::new(at.x, at.y + 24.0, width(ui, text, 11.0, 400).min(340.0), 16.0);
    put(ui, text, desc, 11.0, 400, t.text_dim, TextAlign::Start);
    // A new hover repaints, so the tooltip follows the pointer.
    ui.block(name, w.title());
    ui.block(desc, text);
    if pointer.is_some_and(|p| name.contains(p)) {
        *tip = Some((name, w.title().into()));
    } else if pointer.is_some_and(|p| desc.contains(p)) && desc.w >= 340.0 {
        *tip = Some((desc, text.into()));
    }

    let mut x = at.x;
    for v in tiles(w.id) {
        let tile = Rect::new(x, at.y + 46.0, tile_width(w.id, v), TILE_H);
        let pressed = active.is_some_and(|a| a == *v);
        let dragging = page
            .data
            .edit
            .as_ref()
            .is_some_and(|e| e.drag.as_ref().is_some_and(|(id, _)| id == w.id) && e.gallery.as_deref() == Some(*v));
        let hover = pointer.is_some_and(|p| tile.contains(p));
        ui.fill(
            tile,
            14.0,
            if pressed || dragging {
                t.accent_bg
            } else if hover {
                t.fill_hover
            } else {
                t.fill
            },
        );
        ui.with_id(&(w.id, *v), |ui| {
            face(ui, page, w.id, v, tile);
            // On top of the face, so the face's own buttons stay out of reach.
            let label = if v.is_empty() {
                w.title().to_string()
            } else {
                format!("{}: {}", w.title(), tr(catalog::tile_label(w.id, v)))
            };
            let action = match () {
                () if w.id == "echo" => EditMsg::Select(w.id.into()),
                () if pressed => EditMsg::Remove(w.id.into()),
                () => EditMsg::Add { id: w.id.into(), variant: (*v).into(), screen: 0 },
            };
            hot(ui, "tile", tile, &label, EditMsg::Tile(w.id.into(), (*v).into(), Box::new(action)));
        });
        let line = if pressed || dragging {
            t.accent
        } else if hover {
            t.accent_line
        } else {
            t.line
        };
        ui.stroke(tile, 14.0, 1.0, line);
        if hover {
            *tip = Some((tile, w.title().into()));
        }
        if tiles(w.id).len() > 1 {
            let caption = Rect::new(tile.x - 5.0, tile.bottom() + 5.0, tile.w + 10.0, 14.0);
            let label = tr(catalog::tile_label(w.id, v));
            put(ui, label, caption, 11.0, 400, t.text_dim, TextAlign::Center);
            if w.id == "weather" && matches!(*v, "day" | "week") {
                if let Some(tone) = marks::tone("bar:weather") {
                    let lw = width(ui, label, 11.0, 400);
                    marks::dot(ui, caption.center().x + lw / 2.0 + 8.0, caption.center().y, tone);
                }
            }
        }
        x += tile.w + 10.0;
    }
}

const HELP: [(&str, &str); 4] = [
    (
        "Add and remove",
        "Click or drag a preview onto the bar to add it. Click the highlighted one or drag it off to remove it.",
    ),
    (
        "Groups",
        "Drop a widget onto another to make a capsule. Alt-drag, or pull the grip over a group, to move it whole.",
    ),
    (
        "Screens",
        "Bar-width pages, up to 9. Switch by wheel, swipe, or PageUp/PageDown. The ★ star marks the main screen.",
    ),
    ("Layout", "A widget stays where you drop it, relative to bar width. Groups snap to edges, center, and thirds."),
];

/// The help card; returns its height.
fn help(ui: &mut Ui<Msg>, r: Rect) -> f32 {
    let t = ui.theme();
    let h = 46.0 + HELP.len() as f32 * 42.0;
    let card = Rect::new(r.x, r.y, r.w, h);
    ui.fill(card, 8.0, t.fill);
    ui.stroke(card, 8.0, 1.0, t.accent_line);
    let at = |y: f32, h: f32| Rect::new(r.x + 16.0, r.y + y, r.w - 32.0, h);
    put(ui, tr("How it works"), at(14.0, 20.0), 14.0, 600, t.text, TextAlign::Start);
    for (i, (title, text)) in HELP.iter().enumerate() {
        let y = 42.0 + i as f32 * 42.0;
        put(ui, tr(title), at(y, 16.0), 12.0, 600, t.icon, TextAlign::Start);
        put(ui, tr(text), at(y + 18.0, 16.0), 12.0, 400, t.text_dim, TextAlign::Start);
    }
    h
}

/// The scrolling list of categories; returns the category at the top.
fn list(ui: &mut Ui<Msg>, data: &BarData, edit: &EditState, r: Rect, tip: &mut Tip) -> usize {
    let t = ui.theme();
    let mut page = Page { data, sample: sample(data) };
    // Positions in content coordinates.
    let inner = r.w - 2.0 * PAD;
    let mut y = 16.0;
    let help_at = y;
    if edit.help {
        y += 46.0 + HELP.len() as f32 * 42.0 + 24.0;
    }
    let mut titles: Vec<(usize, f32)> = Vec::new();
    let mut blocks: Vec<(&Widget, f32, f32, f32)> = Vec::new();
    for (family, _) in FAMILIES.iter().enumerate() {
        let found: Vec<&Widget> = catalog::family(family).filter(|w| found(w, &edit.query)).collect();
        if found.is_empty() {
            continue;
        }
        titles.push((family, y));
        y += 32.0;
        let mut x = 0.0;
        for w in found {
            let on = data.layout.entries.iter().any(|e| e.id == w.id);
            let desc = width(ui, tr(w.description), 11.0, 400).min(340.0);
            let bw = head_width(ui, w, on).max(desc).max(tiles_width(w.id));
            if x > 0.0 && x + bw > inner {
                x = 0.0;
                y += BLOCK_H + 16.0;
            }
            blocks.push((w, x, y, bw));
            x += bw + 20.0;
        }
        y += BLOCK_H + 24.0;
    }
    edit.scroll_max.set((y - r.h).max(0.0));
    if edit.jump.take() {
        if let Some((_, at)) = titles.iter().find(|s| s.0 == edit.family) {
            edit.scroll.set(at - 16.0);
        }
    }
    let scroll = edit.scroll.get().clamp(0.0, edit.scroll_max.get());
    edit.scroll.set(scroll);

    ui.clip(r, 0.0, |ui| {
        let (left, top) = (r.x + PAD, r.y - scroll);
        if edit.help {
            help(ui, Rect::new(left, top + help_at, inner, 0.0));
        }
        for &(family, y) in &titles {
            let at = Rect::new(left, top + y, inner, 20.0);
            icons::draw(ui, icons::FAMILY[family], Rect::new(at.x, at.y, 15.0, at.h), 15.0, t.icon);
            let name = Rect::new(at.x + 23.0, at.y, inner - 23.0, at.h);
            put(ui, tr(FAMILIES[family]), name, 13.0, 600, t.text_dim, TextAlign::Start);
        }
        for &(w, x, y, bw) in &blocks {
            let at = Rect::new(left + x, top + y, bw, BLOCK_H);
            block(ui, &mut page, w, at, r, tip);
        }
        if titles.is_empty() {
            let at = Rect::new(left, top + 48.0, inner, 20.0);
            put(ui, tr("Nothing found. Try another name"), at, 13.0, 400, t.text_dim, TextAlign::Center);
        }
    });
    if let Some(bar) = still_bar(edit, r) {
        ui.fill(bar, 2.5, t.scroll_thumb);
    }
    let end = scroll > 0.0 && scroll >= edit.scroll_max.get() - 2.0;
    let current = titles.iter().rev().find(|s| s.1 - scroll <= 24.0);
    let current = if end { titles.last() } else { current.or(titles.first()) };
    current.map_or(0, |s| s.0)
}

/// The scroll bar of an offline picture; the window's scroll layer draws its own.
fn still_bar(edit: &EditState, r: Rect) -> Option<Rect> {
    let max = edit.scroll_max.get();
    (max > 0.0).then(|| {
        let h = (r.h * r.h / (r.h + max)).max(32.0);
        Rect::new(r.right() - 7.0, r.y + (r.h - h) * edit.scroll.get() / max, 5.0, h)
    })
}

/// English and translated names both find a widget.
fn found(w: &Widget, query: &str) -> bool {
    catalog::matches(w.name, w.description, query) || catalog::matches(w.title(), tr(w.description), query)
}

fn strip(ui: &mut Ui<Msg>, data: &BarData, edit: &EditState, r: Rect, tip: &mut Tip) {
    let t = ui.theme();
    let layout = &data.layout;
    ui.fill(Rect::new(r.x, r.y, r.w, 1.0), 0.0, t.line);
    let ranges = place::screens(&layout.entries);
    let multi = ranges.len() > 1;
    let title = tr("Bar screens");
    let tw = width(ui, title, 12.0, 600);
    put(ui, title, Rect::new(r.x + 16.0, r.y + 17.0, tw, 16.0), 12.0, 600, t.text, TextAlign::Start);

    let mut x = r.x + tw + 26.0;
    let single = width(ui, tr("Single row"), 12.0, 400) + 20.0;
    let many = width(ui, tr("Multiple screens"), 12.0, 400) + 20.0;
    let mode = Rect::new(x, r.y + 11.0, single + many + 6.0, 28.0);
    ui.fill(mode, 8.0, t.fill);
    ui.stroke(mode, 8.0, 1.0, t.line);
    x += 2.0;
    for (i, (text, w)) in [(tr("Single row"), single), (tr("Multiple screens"), many)].into_iter().enumerate() {
        let at = Rect::new(x, mode.y + 2.0, w, 24.0);
        let on = multi == (i == 1);
        let action = match (on, i) {
            (true, _) => EditMsg::Select(String::new()),
            (false, 0) => EditMsg::SingleScreen,
            (false, _) => EditMsg::AddScreen,
        };
        let hover = hot(ui, ("mode", i), at, text, action);
        if on {
            ui.fill(at, 6.0, t.accent_bg);
            ui.stroke(at, 6.0, 1.0, t.accent_line);
        }
        put(ui, text, at, 12.0, 400, if on || hover { t.text } else { t.text_dim }, TextAlign::Center);
        x += w + 2.0;
    }

    let more = tr("Learn more");
    let mw = width(ui, more, 11.0, 400);
    let link = Rect::new(r.right() - 16.0 - mw, r.y + 17.0, mw, 16.0);
    let mut hint_end = link.x;
    if !edit.history.is_empty() {
        let undo = tr("Undo");
        let uw = width(ui, undo, 12.0, 400) + 20.0;
        let at = Rect::new(link.x - uw - 12.0, r.y + 11.0, uw, 28.0);
        let hover = hot(ui, "undo", at, tr("Undo (Ctrl+Z)"), EditMsg::Undo);
        ui.fill(at, 8.0, if hover { t.fill_hover } else { t.fill });
        ui.stroke(at, 8.0, 1.0, t.accent_line);
        put(ui, undo, at, 12.0, 400, t.text, TextAlign::Center);
        hint_end = at.x;
    }
    hot(ui, "more", link, more, EditMsg::Help);
    put(ui, more, link, 11.0, 400, t.icon, TextAlign::Start);
    ui.fill(Rect::new(link.x, link.bottom() - 2.0, mw - 1.0, 1.0), 0.0, t.icon);
    let hint = tr(if multi {
        "Each screen is as wide as the bar. Switch by wheel, swipe, or PageUp/PageDown. Widgets that do not fit move automatically to the next screen with space"
    } else {
        "All widgets stay in a single row, as many as you want. Scroll the bar with the mouse wheel if needed"
    });
    let at = Rect::new(mode.right() + 10.0, r.y + 17.0, hint_end - mode.right() - 20.0, 16.0);
    put(ui, hint, at, 11.0, 400, t.text_dim, TextAlign::Start);
    if ui.input().pointer.is_some_and(|p| at.contains(p)) {
        *tip = Some((at, hint.into()));
    }
    if !multi {
        return;
    }

    let content = Content {
        apps: data.apps.len(),
        pinned_apps: data.apps.iter().take_while(|a| a.pinned).count(),
        battery: data.system.battery.is_some(),
        ticker: data.readings.crypto.as_ref().map_or(0.0, echo_core::bar_faces::ticker_width),
        compact: false,
        editing: false,
        // As much as it takes once something plays.
        music: Default::default(),
        app_slot: None,
    };
    let room = if edit.bar_length > 0.0 { edit.bar_length } else { 1100.0 } - 20.0;
    let fills = place::fills(layout, content, room);
    let count = ranges.len();
    let current = edit.page.min(count - 1);
    let mut x = r.x + 16.0;
    // Nine cards share the row.
    let cw = ((r.w - 110.0) / count as f32 - 8.0).min(161.0);
    for i in 0..count {
        let card = Rect::new(x, r.y + 49.0, cw, 43.0);
        let k = cw / 161.0;
        let main = layout.main_screen.max(0) as usize == i;
        ui.fill(card, 8.0, if i == current { t.accent_bg } else { t.fill });
        ui.stroke(card, 8.0, 1.0, if i == current { t.accent_line_strong } else { t.line });
        ui.with_id(&("card", i), |ui| {
            if edit.drag.is_some() && edit.aim == Release::Screen(i) {
                ui.stroke(card, 8.0, 2.0, t.accent);
            }
            // Under the buttons: a click shows the screen, a dragged widget drops onto it.
            hot(ui, "card", card, tr("Screen"), EditMsg::ToScreen(String::new(), i));
            let name = format!("{} {}", tr("Screen"), i + 1);
            let at = Rect::new(card.x + 6.0, card.y + 5.0, 62.0 * k, 22.0);
            hot(ui, "go", at, &name, EditMsg::ToScreen(String::new(), i));
            put(ui, &name, Rect::new(at.x + 4.0, at.y, at.w, at.h), 12.0, 400, t.text, TextAlign::Start);
            let mut mark = |key: &str, x: f32, text: &str, size: f32, hint: &str, m: Option<EditMsg>| {
                let at = Rect::new(card.x + x * k, card.y + 5.0, 22.0 * k, 22.0);
                let off = m.is_none();
                // While a widget is dragged the whole card is one target.
                if let Some(m) = m.filter(|_| edit.drag.is_none()) {
                    if hot(ui, key, at, hint, m) {
                        ui.fill(at, 5.0, t.hover);
                        *tip = Some((at, hint.into()));
                    }
                }
                let color = if off { t.text.mul_alpha(0.35) } else { t.text };
                put(ui, text, at, size, 400, color, TextAlign::Center);
            };
            let star = if main { "★" } else { "☆" };
            mark("star", 61.0, star, 13.0, tr("Main screen: bar opens on this screen"), Some(EditMsg::SetMain(i)));
            let left = (i > 0).then_some(EditMsg::MoveScreen(i, -1));
            mark("left", 85.0, "‹", 15.0, tr("Move left"), left);
            let right = (i + 1 < count).then_some(EditMsg::MoveScreen(i, 1));
            mark("right", 108.0, "›", 15.0, tr("Move right"), right);
            let gone = Some(EditMsg::RemoveScreen(i));
            mark("remove", 133.0, "−", 14.0, tr("Delete screen (widgets move to neighboring screen)"), gone);
        });
        let fill = fills.get(i).copied().unwrap_or(0);
        let color = if fill > 100 { t.warn } else { t.accent };
        let track = Rect::new(card.x + 9.0, card.y + 33.0, card.w - 48.0, 3.0);
        ui.fill(track, 1.5, t.track);
        ui.fill(Rect::new(track.x, track.y, track.w * (fill.min(100) as f32 / 100.0), 3.0), 1.5, color);
        let pct = Rect::new(track.right() + 4.0, card.y + 28.0, 31.0, 13.0);
        put(ui, &format!("{fill}%"), pct, 10.0, 400, t.text_dim, TextAlign::End);
        x += cw + 9.0;
    }
    let add = tr("+ Screen");
    let at = Rect::new(x, r.y + 56.0, width(ui, add, 12.0, 400) + 30.0, 28.0);
    if hot(ui, "add-screen", at, add, EditMsg::AddScreen) {
        ui.fill(at, 6.0, t.hover);
    }
    ui.stroke(at, 6.0, 1.0, t.accent_line);
    put(ui, add, at, 12.0, 400, t.icon, TextAlign::Center);
}

/// The part of the panel `r` under the list's header, between sidebar and screens.
fn list_rect(data: &BarData, r: Rect) -> Rect {
    let strip = if data.layout.entries.iter().any(|e| e.page) { STRIP } else { STRIP_ONE };
    Rect::new(r.x + SIDE, r.y + TOP + HEADER, r.w - SIDE, r.h - TOP - strip - HEADER)
}

/// The list as the screen's scroll layer needs it, after the panel `r` was painted.
pub fn scroll_spec(data: &BarData, r: Rect, theme: &Theme) -> Option<ScrollSpec> {
    // A layer would lie over the menu or the removal overlay.
    let edit = data.edit.as_ref().filter(|e| !edit_menu::open(data, e) && !removing(e))?;
    let viewport = list_rect(data, r);
    let mut key = DefaultHasher::new();
    edit.query.hash(&mut key);
    marks::generation().hash(&mut key);
    Some(ScrollSpec {
        viewport,
        scroll: edit.scroll.get(),
        content_h: viewport.h + edit.scroll_max.get(),
        bar: still_bar(edit, viewport),
        thumb: theme.scroll_thumb,
        background: theme.popup_solid,
        calm: data.actions.motion.calm,
        key: key.finish(),
    })
}

/// A release of the dragged widget would now take it off the bar, or try to.
fn removing(edit: &EditState) -> bool {
    edit.gallery.is_none() && edit.drag.is_some() && matches!(edit.aim, Release::Remove | Release::Cancel)
}

/// The widgets in the air, by id.
fn held(data: &BarData, edit: &EditState) -> Vec<String> {
    match &edit.drag {
        Some((id, _)) if edit.group => group::members(&data.layout, id),
        Some((id, _)) => vec![id.clone()],
        None => Vec::new(),
    }
}

/// Over everything but the screen cards: what letting go does.
fn remove_overlay(ui: &mut Ui<Msg>, data: &BarData, edit: &EditState, r: Rect) {
    let t = ui.theme();
    let ids = held(data, edit);
    let pill = ids.iter().any(|id| id == "echo");
    let text = match () {
        () if !release::removable(&ids) => tr("The Echo pill can't be removed").to_string(),
        () if ids.len() > 1 && pill => tr("Release to remove the group (the Echo pill stays)").to_string(),
        () if ids.len() > 1 => tr("Release to remove the group").to_string(),
        () => {
            let id = ids.first().map_or("", String::as_str);
            tr("Release to remove {name}").replace("{name}", catalog::widget(id).map_or(id, |w| w.title()))
        }
    };
    ui.fill(r, 16.0, t.popup_solid.mul_alpha(0.94));
    let card = r.inflate(-12.0);
    ui.fill(card, 12.0, t.danger_bg);
    ui.stroke(card, 12.0, 2.0, t.danger);
    let mid = card.center().y;
    ui.glyph(edit_menu::BIN, Rect::new(card.x, mid - 52.0, card.w, 44.0), t.danger);
    let at = Rect::new(card.x + 16.0, mid + 4.0, card.w - 32.0, 26.0);
    put(ui, &text, at, 18.0, 600, t.danger, TextAlign::Center);
}

pub fn panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let Some(edit) = &data.edit else { return };
    let t = ui.theme();
    ui.fill(r, 16.0, t.popup_solid);
    let multi = data.layout.entries.iter().any(|e| e.page);
    let strip_h = if multi { STRIP } else { STRIP_ONE };
    let body = Rect::new(r.x, r.y + TOP, r.w, r.h - TOP - strip_h);
    let main = Rect::new(body.x + SIDE, body.y, body.w - SIDE, body.h);
    let scroll = list_rect(data, r);
    let mut tip = None;

    top(ui, &data.layout, Rect::new(r.x, r.y, r.w, TOP));
    let mut counts = [0usize; 8];
    for w in catalog::WIDGETS.iter().filter(|w| found(w, &edit.query)) {
        counts[w.family] += 1;
    }
    let on_bar = data.layout.entries.iter().filter(|e| e.r#type == "widget").count();
    let hint = edit.gallery.is_none() && release::removable(&held(data, edit));
    header(ui, edit, catalog::WIDGETS.len(), on_bar, hint, Rect::new(main.x, main.y, main.w, HEADER));
    let active = list(ui, data, edit, scroll, &mut tip);
    sidebar(ui, edit, &counts, active, Rect::new(body.x, body.y, SIDE, body.h));
    strip(ui, data, edit, Rect::new(r.x, body.bottom(), r.w, strip_h), &mut tip);
    ui.stroke(r, 16.0, 1.0, t.border);
    if edit_menu::open(data, edit) {
        edit_menu::draw(ui, data, edit, r);
        return;
    }
    if removing(edit) {
        remove_overlay(ui, data, edit, Rect::new(r.x, r.y, r.w, body.bottom() - r.y));
    }
    // No tooltips under a drag.
    if edit.drag.is_some() {
        return;
    }

    if let Some((anchor, text)) = tip {
        let size = ui.tooltip_size(&text);
        let x = (anchor.x + (anchor.w - size.x) / 2.0).min(r.right() - size.x - 4.0).max(r.x + 4.0);
        let above = anchor.y - size.y - 4.0;
        let y = if above > r.y { above } else { anchor.bottom() + 4.0 };
        ui.tooltip_bubble(Rect::new(x, y, size.x, size.y), &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session};

    #[test]
    fn gallery_drag_keeps_the_scroll_layer_and_never_shows_removal_ui() {
        let mut data = super::super::render::sample_data();
        let bounds = Rect::new(0.0, 0.0, 1120.0, 860.0);
        let theme = Theme::dark();
        for aim in [Release::Cancel, Release::OnBar, Release::Screen(0)] {
            data.edit = Some(EditState {
                drag: Some(("cpu".into(), 200.0)),
                gallery: Some("bars".into()),
                query: "cpu".into(),
                aim,
                ..Default::default()
            });
            let mut canvas = RecordingCanvas::new();
            let mut session = Session::new();
            session.paint(&mut canvas, &theme, 1.0, &Input::default(), &[], bounds, |ui| panel(ui, &data, bounds));
            assert!(scroll_spec(&data, bounds, &theme).is_some());
            assert!(!removing(data.edit.as_ref().unwrap()));
            let tile = session.frame().hits.iter().find(|h| {
                matches!(&h.action, Some(Msg::Edit(EditMsg::Tile(id, variant, _))) if id == "cpu" && variant == "bars")
            }).expect("source tile");
            assert!(canvas.ops.iter().any(|op| {
                matches!(op, DrawOp::FillRRect { rect, color, .. } if *rect == tile.rect && *color == theme.accent_bg)
            }));
            assert!(!canvas.ops.iter().any(|op| {
                matches!(op, DrawOp::Text { text, .. } if text == tr("Drop here to remove it from the bar"))
            }));
        }
    }
}
