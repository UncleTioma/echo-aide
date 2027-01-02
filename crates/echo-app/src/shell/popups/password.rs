//! Password generator popup of the key widget.

use echo_core::{
    i18n::{self, tr, Language},
    password_popup::{Toggle, HISTORY_ROWS},
    widgets::password::{PassMode, PassPreset},
};
use echo_platform::warn;
use echo_platform::{bar_metrics, screen::set_private_text};
use echo_ui::{Color, Cursor, Rect, Role, Spec, TextAlign, TextStyle, ThemeKind, Ui};

use super::{button, check_box, ghost, lucide, text, tool_header, BarData, Icon, Msg};

const WIDTH: i32 = 560;

#[derive(Clone, Debug, PartialEq)]
pub enum PasswordMsg {
    Close,
    Mode(PassMode),
    Refresh,
    Copy,
    CopyHistory(usize),
    Preset(PassPreset),
    Toggle(Toggle),
    /// Where the slider was dragged to, thousandths of its track.
    Slide(u16),
    NextSeparator,
}

/// The slider drag under `frac` of the track, when `name` is this popup's slider.
pub fn slider_msg(name: &str, frac: f32) -> Option<Msg> {
    (name == tr("Password length:") || name == tr("Word count:"))
        .then(|| Msg::PasswordPopup(PasswordMsg::Slide((frac.clamp(0.0, 1.0) * 1000.0).round() as u16)))
}

pub fn regenerate(data: &mut BarData) {
    generate(data, false);
}

fn generate(data: &mut BarData, sliding: bool) {
    match bar_metrics::random_bytes::<256>() {
        Some(bytes) if sliding => data.password.regenerate_sliding(&bytes),
        Some(bytes) => data.password.regenerate(&bytes),
        None => warn!("password: no system randomness"),
    }
}

/// Returns true when something was copied.
pub fn apply(msg: PasswordMsg, data: &mut BarData) -> bool {
    let p = &mut data.password;
    let mut sliding = false;
    match msg {
        PasswordMsg::Copy => return copy(data, None),
        PasswordMsg::CopyHistory(i) => return copy(data, Some(i)),
        // The screen closes the panel.
        PasswordMsg::Close => return false,
        PasswordMsg::Mode(mode) if p.mode == mode => return false,
        PasswordMsg::Mode(mode) => p.mode = mode,
        PasswordMsg::Refresh => {}
        PasswordMsg::Preset(preset) => p.preset(preset),
        PasswordMsg::Toggle(what) => p.toggle(what),
        PasswordMsg::Slide(at) => {
            if !p.slide(f32::from(at) / 1000.0) {
                return false;
            }
            sliding = true;
        }
        PasswordMsg::NextSeparator => p.next_separator(),
    }
    generate(data, sliding);
    false
}

fn copy(data: &mut BarData, history: Option<usize>) -> bool {
    let p = &mut data.password;
    let value = match history {
        Some(i) => p.history.get(i),
        None => Some(&p.current),
    };
    let Some(value) = value.filter(|v| !v.is_empty()) else { return false };
    if std::env::var_os("ECHO_TEST").is_none() {
        if let Err(e) = set_private_text(value) {
            warn!("password: {e}");
            return false;
        }
    }
    p.mark_copied();
    true
}

pub fn size(data: &BarData) -> (i32, i32) {
    let base = match data.password.mode {
        PassMode::Password => 443,
        PassMode::Passphrase => 355,
    };
    (WIDTH, base + 48 + HISTORY_ROWS as i32 * 26)
}

/// Colours the old popup had beyond the theme's.
struct Ink {
    sunken: Color,
    cyan: Color,
    result: Color,
}

pub fn password_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let t = ui.theme();
    let light = t.kind == ThemeKind::Light;
    let ink = Ink {
        sunken: if light { t.bg } else { Color::rgba(0.0, 0.0, 0.0, 0.3) },
        cyan: Color::hex(0x22d3ee, 1.0),
        result: if light { t.ok } else { Color::hex(0x6ee7b7, 1.0) },
    };
    let close = Msg::PasswordPopup(PasswordMsg::Close);
    let body = tool_header(ui, r, Icon::Key, tr("Password Generator"), close);
    let x = body.x + 17.0;
    let w = body.w - 34.0;
    let top = body.y + 15.0;
    tabs(ui, data, &ink, Rect::new(x, top, w, 38.0));
    result(ui, data, &ink, Rect::new(x, top + 54.0, w, 61.0));
    let mut y = top + 131.0;
    if data.password.mode == PassMode::Password {
        presets(ui, &ink, Rect::new(x, y, w, 52.0));
        y += 68.0;
        characters(ui, data, &ink, Rect::new(x, y, w, 158.0));
        y += 174.0;
    } else {
        words(ui, data, &ink, Rect::new(x, y, w, 136.0));
        y += 152.0;
    }
    history(ui, data, &ink, Rect::new(x, y, w, 32.0 + HISTORY_ROWS as f32 * 26.0));
}

fn card(ui: &mut Ui<Msg>, r: Rect, radius: f32, fill: Color) {
    let t = ui.theme();
    ui.fill(r, radius, fill);
    ui.stroke(r, radius, 1.0, t.line);
}

fn tabs(ui: &mut Ui<Msg>, data: &BarData, ink: &Ink, r: Rect) {
    let t = ui.theme();
    // Not a `tr` key: "Characters" already counts characters elsewhere.
    let chars = if i18n::language() == Language::Uk { "Символьний" } else { "Characters" };
    let phrase = tr("Passphrase");
    let style = TextStyle::new(12.0, 500);
    let first = ui.measure(chars, &style).x + 44.0;
    let second = ui.measure(phrase, &style).x + 44.0;
    card(ui, Rect::new(r.x, r.y, first + second + 16.0, r.h), 12.0, ink.sunken);
    let tabs = [
        (PassMode::Password, chars, Rect::new(r.x + 5.0, r.y + 5.0, first, 28.0)),
        (PassMode::Passphrase, phrase, Rect::new(r.x + first + 11.0, r.y + 5.0, second, 28.0)),
    ];
    for (i, (mode, label, tab)) in tabs.into_iter().enumerate() {
        let active = data.password.mode == mode;
        ui.with_id(&("tab", i), |ui| {
            let id = ui.make_id("mode");
            let action = Msg::PasswordPopup(PasswordMsg::Mode(mode));
            let resp = ui.widget(id, tab, Spec::clickable(Role::Tab, label, action));
            if active {
                card(ui, tab, 8.0, t.fill_hover);
            }
            if resp.focus_visible {
                ui.stroke(tab, 8.0, 2.0, t.accent);
            }
            let icon = Rect::new(tab.x + 12.0, tab.y + 7.0, 14.0, 14.0);
            if mode == PassMode::Password {
                lucide::draw(ui, Icon::Key, icon, 14.0, t.ok);
            } else {
                text(ui, "T", icon, 15.0, 400, ink.cyan, TextAlign::Center);
            }
            let color = if active || resp.hovered { t.text } else { t.text_dim };
            let label_r = Rect::new(tab.x + 32.0, tab.y, tab.w - 34.0, tab.h);
            text(ui, label, label_r, 12.0, 500, color, TextAlign::Start);
        });
    }

    let badge_text = "Windows CNG";
    let width = ui.measure(badge_text, &TextStyle::new(11.0, 400)).x + 34.0;
    let badge = Rect::new(r.right() - width, r.y + 6.5, width, 25.0);
    ui.fill(badge, 8.0, t.ok.with_alpha(0.10));
    ui.stroke(badge, 8.0, 1.0, t.ok.with_alpha(0.20));
    lucide::draw(ui, Icon::ShieldCheck, Rect::new(badge.x + 9.0, badge.y + 5.5, 14.0, 14.0), 14.0, t.ok);
    let label_r = Rect::new(badge.x + 26.0, badge.y, width - 28.0, badge.h);
    text(ui, badge_text, label_r, 11.0, 400, t.ok, TextAlign::Start);
}

/// The password with refresh and copy.
fn result(ui: &mut Ui<Msg>, data: &BarData, ink: &Ink, r: Rect) {
    let t = ui.theme();
    let copied = data.password.copied;
    card(ui, r, 12.0, ink.sunken);
    let label = if copied { tr("Copied!") } else { tr("Copy") };
    let width = ui.measure(label, &TextStyle::new(12.0, 600)).x + 43.0;
    let copy = Rect::new(r.right() - 15.0 - width, r.y + 16.0, width, 29.0);
    let refresh = Rect::new(copy.x - 36.0, r.y + 15.0, 32.0, 31.0);
    let style = TextStyle { size: 16.0, weight: 600, mono: true };
    let shown = Rect::new(r.x + 15.0, r.y, refresh.x - r.x - 23.0, r.h);
    ui.draw_text(&data.password.current, shown, &style, ink.result, Default::default());
    let hovered = ghost(ui, "refresh", refresh, tr("Generate new"), Msg::PasswordPopup(PasswordMsg::Refresh));
    lucide::draw(ui, Icon::RefreshCw, refresh, 16.0, if hovered { t.text } else { t.text_dim });

    let hovered = button(ui, "copy", copy, label, Msg::PasswordPopup(PasswordMsg::Copy));
    let solid = copied || hovered;
    ui.fill(copy, 8.0, Color::hex(0x059669, if solid { 1.0 } else { 0.3 }));
    if !solid {
        ui.stroke(copy, 8.0, 1.0, Color::hex(0x10b981, 0.4));
    }
    let color = match () {
        _ if solid => Color::hex(0xffffff, 1.0),
        _ if t.kind == ThemeKind::Light => t.text,
        _ => Color::hex(0xa7f3d0, 1.0),
    };
    let icon = if copied { Icon::Check } else { Icon::Copy };
    lucide::draw(ui, icon, Rect::new(copy.x + 13.0, copy.y + 7.5, 14.0, 14.0), 14.0, color);
    let label_r = Rect::new(copy.x + 32.0, copy.y, copy.w - 32.0, copy.h);
    text(ui, label, label_r, 12.0, 600, color, TextAlign::Start);
}

fn presets(ui: &mut Ui<Msg>, ink: &Ink, r: Rect) {
    let t = ui.theme();
    lucide::draw(ui, Icon::Sparkles, Rect::new(r.x, r.y + 3.0, 12.0, 12.0), 12.0, t.warn);
    let title = Rect::new(r.x + 16.0, r.y, r.w - 16.0, 18.0);
    text(ui, tr("Quick presets:"), title, 11.0, 600, t.text_dim, TextAlign::Start);
    let chips = [
        (PassPreset::Pin, tr("PIN (6 digits)")),
        (PassPreset::Readable, tr("No similar (16)")),
        (PassPreset::Balanced, tr("Letters + digits (16)")),
        (PassPreset::Secure, tr("Maximum (24)")),
    ];
    let width = (r.w - 18.0) / 4.0;
    for (i, (preset, label)) in chips.into_iter().enumerate() {
        let chip = Rect::new(r.x + i as f32 * (width + 6.0), r.y + 22.0, width, 30.0);
        ui.with_id(&("preset", i), |ui| {
            let hovered = button(ui, "chip", chip, label, Msg::PasswordPopup(PasswordMsg::Preset(preset)));
            card(ui, chip, 8.0, if hovered { t.surface } else { ink.sunken });
            text(ui, label, chip, 11.0, 500, t.text, TextAlign::Center);
        });
    }
}

/// Label, value badge, slider and the divider below them.
fn amount(ui: &mut Ui<Msg>, data: &BarData, r: Rect, label: &str, unit: &str, color: Color) {
    let t = ui.theme();
    let value = format!("{} {unit}", data.password.amount());
    let style = TextStyle { size: 11.0, weight: 700, mono: true };
    let width = ui.measure(&value, &style).x + 17.0;
    let badge = Rect::new(r.right() - width, r.y, width, 21.0);
    ui.fill(badge, 4.0, color.with_alpha(0.10));
    ui.stroke(badge, 4.0, 1.0, color.with_alpha(0.20));
    ui.draw_text(&value, Rect::new(badge.x + 8.5, badge.y, width - 8.0, badge.h), &style, color, Default::default());
    let label_r = Rect::new(r.x, r.y + 2.0, r.w - width - 8.0, 21.0);
    text(ui, label, label_r, 11.0, 600, t.text, TextAlign::Start);

    let (min, max) = data.password.range();
    let (min, max, now) = (min as f32, max as f32, data.password.amount() as f32);
    let hit = Rect::new(r.x, r.y + 26.0, r.w, 20.0);
    let id = ui.make_id(label);
    let mut spec: Spec<Msg> = Spec::focusable(Role::Slider, label);
    spec.draggable = true;
    spec.value = Some(value);
    spec.range = Some((min, max, now));
    spec.cursor = Cursor::Hand;
    ui.widget(id, hit, spec);
    let cy = hit.center().y;
    let knob_x = hit.x + 7.0 + (hit.w - 14.0) * (now - min) / (max - min);
    ui.fill(Rect::new(hit.x, cy - 4.0, hit.w, 8.0), 4.0, t.track);
    ui.fill(Rect::new(hit.x, cy - 4.0, knob_x - hit.x, 8.0), 4.0, color);
    ui.fill(Rect::new(knob_x - 8.0, cy - 8.0, 16.0, 16.0), 8.0, color);
    ui.fill(Rect::new(r.x, r.y + 55.0, r.w, 1.0), 0.0, t.fill);
}

fn characters(ui: &mut Ui<Msg>, data: &BarData, ink: &Ink, r: Rect) {
    let t = ui.theme();
    card(ui, r, 12.0, ink.sunken);
    let c = Rect::new(r.x + 15.0, r.y + 15.0, r.w - 30.0, r.h - 30.0);
    amount(ui, data, c, tr("Password length:"), tr("chars"), Color::hex(0x10b981, 1.0));
    let o = &data.password.pass;
    let half = (c.w - 12.0) / 2.0;
    let boxes = [
        (0.0, 0.0, tr("Uppercase (A-Z)"), o.uppercase, Toggle::Upper),
        (1.0, 0.0, tr("Lowercase (a-z)"), o.lowercase, Toggle::Lower),
        (0.0, 1.0, tr("Digits (0-9)"), o.numbers, Toggle::Digits),
        (1.0, 1.0, tr("Symbols (!@#$)"), o.symbols, Toggle::Symbols),
    ];
    for (col, row, label, on, what) in boxes {
        let at = Rect::new(c.x + col * (half + 12.0), r.y + 71.0 + row * 24.0, half, 22.0);
        check_box(ui, at, label, on, Msg::PasswordPopup(PasswordMsg::Toggle(what)), t.text);
    }
    ui.fill(Rect::new(c.x, r.y + 122.0, c.w, 1.0), 0.0, t.fill);
    check_box(
        ui,
        Rect::new(c.x, r.y + 124.0, c.w, 22.0),
        tr("Exclude similar characters (1, l, I, 0, O, o)"),
        o.no_ambiguous,
        Msg::PasswordPopup(PasswordMsg::Toggle(Toggle::Similar)),
        t.text,
    );
}

fn words(ui: &mut Ui<Msg>, data: &BarData, ink: &Ink, r: Rect) {
    let t = ui.theme();
    card(ui, r, 12.0, ink.sunken);
    let c = Rect::new(r.x + 15.0, r.y + 15.0, r.w - 30.0, r.h - 30.0);
    amount(ui, data, c, tr("Word count:"), tr("words"), ink.cyan);
    let half = (c.w - 12.0) / 2.0;
    let title = Rect::new(c.x, r.y + 76.0, half, 16.0);
    text(ui, tr("Separator"), title, 11.0, 500, t.text_dim, TextAlign::Start);
    let select = Rect::new(c.x, r.y + 94.0, half, 28.0);
    let label = tr(data.password.separator_label());
    let hovered = button(ui, "separator", select, label, Msg::PasswordPopup(PasswordMsg::NextSeparator));
    card(ui, select, 6.0, if hovered { t.surface } else { t.input_bg });
    text(ui, label, Rect::new(select.x + 10.0, select.y, half - 20.0, select.h), 12.0, 400, t.text, TextAlign::Start);
    let boxes = [
        (76.0, tr("Capitalize"), data.password.phrase.capitalize, Toggle::Capitalize),
        (100.0, tr("Append number"), data.password.phrase.include_number, Toggle::Number),
    ];
    for (y, label, on, what) in boxes {
        let at = Rect::new(c.x + half + 12.0, r.y + y, half, 22.0);
        check_box(ui, at, label, on, Msg::PasswordPopup(PasswordMsg::Toggle(what)), t.text);
    }
}

fn history(ui: &mut Ui<Msg>, data: &BarData, ink: &Ink, r: Rect) {
    let t = ui.theme();
    card(ui, r, 12.0, ink.sunken);
    let title = Rect::new(r.x + 12.0, r.y + 7.0, r.w - 24.0, 16.0);
    let label = tr("Recently generated:");
    text(ui, label, title, 10.0, 600, t.text_dim, TextAlign::Start);
    if ui.input().pointer.is_some_and(|p| r.contains(p)) {
        crate::shell::feature_marks::mark(&["popup:password.history"]);
    } else if let Some(tone) = crate::shell::feature_marks::tone("popup:password.history") {
        let tw = ui.measure(label, &TextStyle::new(10.0, 600)).x.ceil();
        crate::shell::feature_marks::dot(ui, (title.x + tw + 8.0).min(title.right() - 6.0), title.center().y, tone);
    }
    let style = TextStyle { size: 11.0, weight: 400, mono: true };
    for i in 1..=HISTORY_ROWS {
        let row = Rect::new(r.x + 12.0, r.y + 26.0 + (i - 1) as f32 * 26.0, r.w - 24.0, 22.0);
        ui.fill(row, 4.0, t.fill);
        let Some(item) = data.password.history.get(i) else { continue };
        ui.with_id(&("history", i), |ui| {
            let item_r = Rect::new(row.x + 8.0, row.y, row.w - 34.0, row.h);
            ui.draw_text(item, item_r, &style, t.text_dim, Default::default());
            let at = Rect::new(row.right() - 22.0, row.y + 1.0, 20.0, 20.0);
            let hovered = ghost(ui, "copy", at, tr("Copy"), Msg::PasswordPopup(PasswordMsg::CopyHistory(i)));
            lucide::draw(ui, Icon::Copy, at, 12.0, if hovered { t.ok } else { t.text_dim });
        });
    }
}
