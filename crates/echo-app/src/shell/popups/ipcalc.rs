//! IPv4 / CIDR subnet calculator popup matching the old Echo IPCalculatorTab.

use echo_core::{bar_tools::IpCalculator, chat::feed::wrap_plain, i18n::tr, widgets::ipcalc};
use echo_ui::{
    place_popup, Button, Color, Cursor, Event, Key, Point, PopupKind, PopupRequest, Rect, Role, ScrollModel,
    SelectState, Side, SliderSpec, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui,
};

use super::{button, lucide, text, tool_header, BarData, Icon, Msg};
use crate::shell::bar_tools::ToolMsg;

const WIDTH: i32 = 560;
const MAX_HEIGHT: i32 = 640;
const HEADER_H: f32 = 53.0;
const PAD: f32 = 16.0;
const GAP: f32 = 16.0;
const INPUT_CARD_H: f32 = 177.0;
const GRID_ROW_H: f32 = 56.0;
const GRID_GAP: f32 = 8.0;
const PILL_H: f32 = 26.0;
const SUB_ROW_H: f32 = 32.0;
const SUB_ROW_GAP: f32 = 4.0;
const SUB_MAX_H: f32 = 192.0;
const PAGER_H: f32 = 45.0;

#[derive(Debug, Default)]
pub struct IpCalcUi {
    pub outer_scroll: ScrollModel,
    pub inner_scroll: ScrollModel,
    pub prefix_select: SelectState,
    pub split_select: SelectState,
    pub jump_was_focused: bool,
}

impl IpCalcUi {
    pub fn is_scrolling(&self) -> bool {
        self.outer_scroll.is_moving() || self.inner_scroll.is_moving()
    }
}

struct Palette {
    sunken: Color,
    surface1: Color,
    surface2: Color,
    line1: Color,
    tint: Color,
    ink2: Color,
    ink3: Color,
    ink4: Color,
    ink5: Color,
    ink_strong: Color,
    accent: Color,
    ok: Color,
    warn: Color,
    indigo_300: Color,
    indigo_500: Color,
    rose_300: Color,
    rose_500: Color,
    emerald_300: Color,
    amber_300: Color,
    purple_300: Color,
    purple_500: Color,
}

impl Palette {
    fn of(ui: &Ui<'_, Msg>) -> Self {
        let t = ui.theme();
        if t.kind == ThemeKind::HighContrast {
            return Self {
                sunken: t.bg,
                surface1: t.surface,
                surface2: t.surface_hover,
                line1: t.border,
                tint: t.text,
                ink2: t.text,
                ink3: t.text,
                ink4: t.text_dim,
                ink5: t.text_dim,
                ink_strong: t.text_strong,
                accent: t.accent,
                ok: t.ok,
                warn: t.warn,
                indigo_300: t.accent,
                indigo_500: t.accent,
                rose_300: t.danger,
                rose_500: t.danger,
                emerald_300: t.ok,
                amber_300: t.warn,
                purple_300: t.accent,
                purple_500: t.accent,
            };
        }
        let light = t.kind == ThemeKind::Light;
        let [sunken, surface1, surface2, line1, tint, ink2, ink3, ink4, ink5] = match t.kind {
            ThemeKind::Light => {
                [0xe9e9e6, 0xf0f0ed, 0xe5e5e1, 0xd8d8d2, 0x18181b, 0x303034, 0x444448, 0x60605c, 0x6a6a65]
            }
            ThemeKind::Midnight => {
                [0x070d18, 0x101c2e, 0x19283e, 0x223752, 0xd8edff, 0xd0e4f5, 0xb8d0e5, 0x98b5d0, 0x7893af]
            }
            _ => [0x0a0a0a, 0x171717, 0x262626, 0x262626, 0xffffff, 0xe5e5e5, 0xd4d4d4, 0xa3a3a3, 0x737373],
        }
        .map(|hex| Color::hex(hex, 1.0));
        let shade = |d, l| Color::hex(if light { l } else { d }, 1.0);
        Self {
            sunken,
            surface1,
            surface2,
            line1,
            tint,
            ink2,
            ink3,
            ink4,
            ink5,
            ink_strong: t.text_strong,
            accent: t.accent,
            ok: t.ok,
            warn: t.warn,
            indigo_300: shade(0xa5b4fc, 0x4338ca),
            indigo_500: shade(0x6366f1, 0x4338ca),
            rose_300: shade(0xfda4af, 0xbe123c),
            rose_500: shade(0xf43f5e, 0xbe123c),
            emerald_300: shade(0x6ee7b7, 0x065f46),
            amber_300: shade(0xfcd34d, 0x92400e),
            purple_300: shade(0xd8b4fe, 0x7e22ce),
            purple_500: shade(0xa855f7, 0x7e22ce),
        }
    }
}

fn mono(size: f32, weight: u16) -> TextStyle {
    TextStyle { size, weight, mono: true }
}

fn draw_mono(ui: &mut Ui<Msg>, s: &str, r: Rect, size: f32, weight: u16, color: Color, align: TextAlign) {
    ui.draw_text(s, r, &mono(size, weight), color, TextOpts { align, ellipsis: true });
}

fn card(ui: &mut Ui<Msg>, r: Rect, radius: f32, fill: Color, border: Color) {
    ui.fill(r, radius, fill);
    ui.stroke(r, radius, 1.0, border);
}

fn subnet_list_height(items: usize) -> f32 {
    let n = items.max(1);
    (n as f32 * SUB_ROW_H + (n - 1) as f32 * SUB_ROW_GAP).min(SUB_MAX_H)
}

pub fn size(data: &BarData) -> (i32, i32) {
    let ip = &data.tools.ip;
    let mut h = HEADER_H + 2.0 * PAD + INPUT_CARD_H + GAP;
    match ip.subnet() {
        None => h += 64.0,
        Some(info) => {
            h += 4.0 * GRID_ROW_H + 3.0 * GRID_GAP + GAP + PILL_H;
            if info.cidr < 32 {
                if let Some(split) = ip.split() {
                    let pager_h = if split.total_pages > 1 { PAGER_H } else { 0.0 };
                    h += GAP + 46.0 + subnet_list_height(split.items.len()) + pager_h + 12.0;
                }
            }
        }
    }
    (WIDTH, (h.ceil() as i32).min(MAX_HEIGHT))
}

pub fn escape(data: &mut BarData) -> bool {
    let ui = &mut data.tools.ip_ui;
    let was_open = ui.prefix_select.open || ui.split_select.open;
    ui.prefix_select.close();
    ui.split_select.close();
    was_open
}

pub fn ipcalc_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let mut ip = data.tools.ip.clone();
    let mut ip_ui = IpCalcUi {
        outer_scroll: data.tools.ip_ui.outer_scroll,
        inner_scroll: data.tools.ip_ui.inner_scroll,
        prefix_select: SelectState::default(),
        split_select: SelectState::default(),
        jump_was_focused: data.tools.ip_ui.jump_was_focused,
    };
    let _ = paint_inner(ui, &mut ip, &mut ip_ui, r);
}

pub fn ipcalc_panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) -> bool {
    paint_inner(ui, &mut data.tools.ip, &mut data.tools.ip_ui, r)
}

fn paint_inner(ui: &mut Ui<Msg>, ip: &mut IpCalculator, ip_ui: &mut IpCalcUi, r: Rect) -> bool {
    ui.set_static_carets(true);
    let p = Palette::of(ui);
    let mut again = false;
    let body = tool_header(ui, r, Icon::Network, tr("IP Calculator"), Msg::Tool(ToolMsg::Close));
    let view = Rect::new(body.x + 1.0, body.y, (body.w - 2.0).max(0.0), (body.h - 1.0).max(0.0));

    let subnet = ip.subnet();
    let split = subnet.as_ref().filter(|s| s.cidr < 32).and_then(|_| ip.split());
    let inner_w = (view.w - 2.0 * PAD).max(0.0);
    let error_lines = if subnet.is_none() {
        let msg = tr("Invalid IP address format. Enter a valid address (e.g., 192.168.1.1/24)");
        let st = TextStyle::new(12.0, 400);
        wrap_plain(msg, (inner_w - 56.0).max(80.0), |s| ui.measure(s, &st).x)
    } else {
        Vec::new()
    };
    let error_h = (error_lines.len().max(1) as f32 * 18.0 + 32.0).max(50.0);

    let mut content_h = 2.0 * PAD + INPUT_CARD_H + GAP;
    if let Some(info) = &subnet {
        let w1 = pill_width(ui, &format!("{} {}", tr("Class"), tr(&info.ip_class)));
        let w2 = pill_width(ui, tr(&info.ip_type));
        let pills_h = if w1 + 8.0 + w2 > inner_w { PILL_H * 2.0 + 8.0 } else { PILL_H };
        content_h += 4.0 * GRID_ROW_H + 3.0 * GRID_GAP + GAP + pills_h;
        if let Some(sp) = &split {
            let pager_h = if sp.total_pages > 1 { PAGER_H } else { 0.0 };
            content_h += GAP + 46.0 + subnet_list_height(sp.items.len()) + pager_h + 12.0;
        }
    } else {
        content_h += error_h;
    }

    let col_w = inner_w - if content_h > view.h { 6.0 } else { 0.0 };
    let outer_id = ui.make_id("ipcalc-scroll");
    ip_ui.outer_scroll.set_extent(content_h, view.h);
    ui.scroll_events(outer_id, view, &mut ip_ui.outer_scroll, false);
    ui.widget(outer_id, view, Spec { scroll: true, ..Spec::new(Role::Pane, tr("IP Calculator")) });

    let prefix_options: Vec<String> = (1..=32).map(|c| format!("/{c}")).collect();
    let mut prefix_req: Option<PopupRequest> = None;
    let mut split_popup: Option<(PopupRequest, Vec<String>, usize)> = None;
    let focus_moved = ui.events().iter().any(|e| matches!(e, Event::FocusChanged { .. }));
    let mut focus_rect: Option<Rect> = None;

    let offset = ip_ui.outer_scroll.offset();
    ui.clip(r, super::RADIUS, |ui| {
        ui.clip(view, 0.0, |ui| {
            let x = view.x + PAD;
            let mut y = view.y + PAD - offset;
            let card_r = Rect::new(x, y, col_w, INPUT_CARD_H);
            prefix_req = paint_input_card(ui, ip, ip_ui, &p, card_r, &prefix_options, &mut focus_rect, &mut again);
            y += INPUT_CARD_H + GAP;

            if let Some(info) = &subnet {
                paint_result_grid(ui, ip, &p, info, x, y, col_w, &mut focus_rect);
                y += 4.0 * GRID_ROW_H + 3.0 * GRID_GAP + GAP;
                y = paint_pills(ui, &p, info, x, y, col_w);
                if let Some(sp) = &split {
                    split_popup = paint_subnetting(
                        ui,
                        ip,
                        ip_ui,
                        &p,
                        info.cidr,
                        sp,
                        Rect::new(x, y + GAP, col_w, 0.0),
                        &mut focus_rect,
                        &mut again,
                    );
                }
            } else {
                paint_error_card(ui, &p, &error_lines, Rect::new(x, y, col_w, error_h));
            }
        });
        ui.scroll_thumb(outer_id, view, &ip_ui.outer_scroll);
    });

    if focus_moved && !ip_ui.prefix_select.open && !ip_ui.split_select.open {
        if let Some(fr) = focus_rect {
            if fr.y < view.y {
                ip_ui.outer_scroll.scroll_to(offset - (view.y - fr.y) - 12.0);
                again = true;
            } else if fr.bottom() > view.bottom() {
                ip_ui.outer_scroll.scroll_to(offset + (fr.bottom() - view.bottom()) + 12.0);
                again = true;
            }
        }
    }

    if let Some(req) = prefix_req {
        ip_ui.split_select.close();
        let selected = usize::from(ip.cidr.saturating_sub(1)).min(31);
        if let Some(idx) = paint_select_popup(
            ui,
            r,
            req,
            &prefix_options,
            selected,
            &mut ip_ui.prefix_select,
            120.0,
            12.0,
            "ipcalc-prefix",
            &mut again,
        ) {
            ip.set_cidr((idx + 1) as u8);
            ip_ui.inner_scroll.scroll_to(0.0);
        }
    } else if let Some((req, opts, selected)) = split_popup {
        ip_ui.prefix_select.close();
        if let Some(idx) = paint_select_popup(
            ui,
            r,
            req,
            &opts,
            selected,
            &mut ip_ui.split_select,
            260.0,
            11.0,
            "ipcalc-split",
            &mut again,
        ) {
            if let Some(info) = &subnet {
                ip.set_split_prefix((info.cidr + 1 + idx as u8).min(32));
                ip_ui.inner_scroll.scroll_to(0.0);
            }
        }
    }

    again
}

#[allow(clippy::too_many_arguments)]
fn paint_select_popup(
    ui: &mut Ui<Msg>,
    bounds: Rect,
    req: PopupRequest,
    options: &[String],
    selected: usize,
    state: &mut SelectState,
    min_w: f32,
    font_size: f32,
    id_prefix: &'static str,
    again: &mut bool,
) -> Option<usize> {
    let size = Point::new(req.size.x.max(min_w).min(bounds.w - 16.0), req.size.y.min(bounds.h - 16.0));
    let popup_r = place_popup(req.anchor, size, bounds, Side::Below, 4.0);
    let outside = ui.input().pressed(Button::Left) && ui.input().pointer.is_some_and(|pt| !popup_r.contains(pt));
    ui.modal(bounds, id_prefix);
    ui.push_id(id_prefix);
    let chosen = ui.with_field_font(mono(font_size, 400), |ui| ui.select_popup(popup_r, options, selected, state));
    ui.pop_id();
    if outside {
        state.close();
    }
    if chosen.is_some() || !state.open {
        *again = true;
    }
    chosen
}

#[allow(clippy::too_many_arguments)]
fn paint_input_card(
    ui: &mut Ui<Msg>,
    ip: &mut IpCalculator,
    ip_ui: &mut IpCalcUi,
    p: &Palette,
    card_r: Rect,
    prefix_options: &[String],
    focus_rect: &mut Option<Rect>,
    again: &mut bool,
) -> Option<PopupRequest> {
    card(ui, card_r, 12.0, p.sunken.with_alpha(0.8), p.line1);
    let (ix, iw) = (card_r.x + 14.0, card_r.w - 28.0);
    let mut y = card_r.y + 14.0;

    let badge_text = format!("/{} ({})", ip.cidr, ipcalc::cidr_to_subnet_mask(ip.cidr));
    let badge_w = ui.measure(&badge_text, &mono(10.0, 400)).x.ceil() + 18.0;
    let badge_r = Rect::new(ix + iw - badge_w, y, badge_w, 20.0);
    card(ui, badge_r, 4.0, p.tint.with_alpha(0.05), p.tint.with_alpha(0.10));
    draw_mono(ui, &badge_text, badge_r, 10.0, 400, p.ink4, TextAlign::Center);
    lucide::draw(ui, Icon::Network, Rect::new(ix, y + 3.0, 14.0, 14.0), 14.0, p.accent);
    text(
        ui,
        tr("IPv4 address and CIDR prefix"),
        Rect::new(ix + 20.0, y, (badge_r.x - ix - 26.0).max(40.0), 20.0),
        12.0,
        600,
        p.ink3,
        TextAlign::Start,
    );
    y += 30.0;

    let select_w = 92.0;
    let input_r = Rect::new(ix, y, (iw - select_w - 8.0).max(80.0), 32.0);
    let select_r = Rect::new(input_r.right() + 8.0, y, select_w, 32.0);
    let field_resp = ui.with_field_font(mono(12.0, 400), |ui| {
        ui.text_field_at(input_r, tr("IPv4 address"), &mut ip.input, "192.168.1.1")
    });
    if field_resp.response.focused {
        *focus_rect = Some(card_r);
    }
    if field_resp.changed {
        ip.on_input_changed();
        ip_ui.inner_scroll.scroll_to(0.0);
        *again = true;
    }
    if let Some(copied) = field_resp.copied {
        if std::env::var_os("ECHO_TEST").is_none() {
            let _ = echo_platform::screen::set_clipboard_text(&copied);
        }
    }

    let was_open = ip_ui.prefix_select.open;
    let selected = usize::from(ip.cidr.saturating_sub(1)).min(31);
    let sr = ui.with_field_font(mono(12.0, 400), |ui| {
        ui.select_at(select_r, tr("CIDR prefix"), prefix_options, selected, &mut ip_ui.prefix_select)
    });
    if sr.response.focused {
        *focus_rect = Some(card_r);
    }
    if ip_ui.prefix_select.open != was_open {
        *again = true;
    }
    y += 42.0;

    let sl = ui.slider_at(
        Rect::new(ix, y, iw, 22.0),
        tr("CIDR prefix"),
        f32::from(ip.cidr),
        SliderSpec { min: 1.0, max: 32.0, step: 1.0 },
    );
    if sl.response.focused {
        *focus_rect = Some(card_r);
    }
    if sl.changed {
        ip.set_cidr(sl.value.round() as u8);
        ip_ui.inner_scroll.scroll_to(0.0);
        *again = true;
    }
    let marks_y = y + 24.0;
    for (i, mark) in ["/1", "/8", "/16", "/24", "/32"].iter().enumerate() {
        let (mr, align) = match i {
            0 => (Rect::new(ix, marks_y, 32.0, 14.0), TextAlign::Start),
            4 => (Rect::new(ix + iw - 32.0, marks_y, 32.0, 14.0), TextAlign::End),
            _ => (Rect::new(ix + iw * (i as f32 / 4.0) - 18.0, marks_y, 36.0, 14.0), TextAlign::Center),
        };
        draw_mono(ui, mark, mr, 10.0, 400, p.ink5, align);
    }
    y += 48.0;

    ui.fill(Rect::new(ix, y, iw, 1.0), 0.0, p.tint.with_alpha(0.05));
    y += 6.0;
    let lbl = tr("Presets:");
    let lbl_w = ui.measure(lbl, &TextStyle::new(10.0, 400)).x.ceil() + 2.0;
    text(ui, lbl, Rect::new(ix, y, lbl_w, 20.0), 10.0, 400, p.ink5, TextAlign::Start);

    let mut cx = ix + lbl_w + 6.0;
    let presets = [
        ("192.168.1.0/24", "192.168.1.1", 24u8),
        ("10.0.0.0/16", "10.0.0.1", 16u8),
        ("172.16.0.0/12", "172.16.0.1", 12u8),
        ("P2P /30", "10.10.10.1", 30u8),
    ];
    for (i, (label, preset_ip, preset_cidr)) in presets.into_iter().enumerate() {
        let cw = ui.measure(label, &mono(10.0, 400)).x.ceil() + 16.0;
        let chip_r = Rect::new(cx, y, cw, 20.0);
        ui.with_id(&("preset", i), |ui| {
            let hovered = button(ui, label, chip_r, label, Msg::Tool(ToolMsg::IpSetPreset(preset_ip, preset_cidr)));
            ui.fill(chip_r, 4.0, p.tint.with_alpha(if hovered { 0.10 } else { 0.05 }));
            draw_mono(ui, label, chip_r, 10.0, 400, p.ink3, TextAlign::Center);
        });
        cx += cw + 6.0;
    }

    sr.popup
}

#[allow(clippy::too_many_arguments)]
fn paint_result_grid(
    ui: &mut Ui<Msg>,
    ip: &IpCalculator,
    p: &Palette,
    info: &ipcalc::SubnetInfo,
    x: f32,
    y: f32,
    w: f32,
    focus_rect: &mut Option<Rect>,
) {
    let cell_w = (w - GRID_GAP) / 2.0;
    let (r0, r1, r2, r3) =
        (y, y + GRID_ROW_H + GRID_GAP, y + 2.0 * (GRID_ROW_H + GRID_GAP), y + 3.0 * (GRID_ROW_H + GRID_GAP));
    let range_display = format!("{} \u{2014} {}", info.first_usable_host, info.last_usable_host);
    let range_copy = format!("{} - {}", info.first_usable_host, info.last_usable_host);
    let copyable = [
        (
            Rect::new(x, r0, cell_w, GRID_ROW_H),
            "net",
            tr("Network Address"),
            info.network_address.as_str(),
            info.network_address.as_str(),
            p.indigo_300,
            700u16,
        ),
        (
            Rect::new(x + cell_w + GRID_GAP, r0, cell_w, GRID_ROW_H),
            "bcast",
            tr("Broadcast Address"),
            info.broadcast_address.as_str(),
            info.broadcast_address.as_str(),
            p.rose_300,
            700u16,
        ),
        (
            Rect::new(x, r1, w, GRID_ROW_H),
            "range",
            tr("Usable Host Range"),
            range_display.as_str(),
            range_copy.as_str(),
            p.emerald_300,
            700u16,
        ),
        (
            Rect::new(x, r2, cell_w, GRID_ROW_H),
            "mask",
            tr("Subnet Mask"),
            info.subnet_mask.as_str(),
            info.subnet_mask.as_str(),
            p.ink2,
            600u16,
        ),
        (
            Rect::new(x + cell_w + GRID_GAP, r2, cell_w, GRID_ROW_H),
            "wildcard",
            tr("Wildcard Mask"),
            info.wildcard_mask.as_str(),
            info.wildcard_mask.as_str(),
            p.ink2,
            600u16,
        ),
    ];
    for (rect, key, label, shown, copy_val, color, weight) in copyable {
        paint_copy_card(ui, ip, p, rect, key, label, shown, copy_val, color, weight, focus_rect);
    }

    let counts = [
        (Rect::new(x, r3, cell_w, GRID_ROW_H), tr("Usable Hosts"), ipcalc::format_count(info.usable_hosts), p.ok),
        (
            Rect::new(x + cell_w + GRID_GAP, r3, cell_w, GRID_ROW_H),
            tr("Total Addresses (2^(32-n))"),
            ipcalc::format_count(info.total_hosts),
            p.ink3,
        ),
    ];
    for (rect, label, value, color) in counts {
        card(ui, rect, 12.0, p.sunken.with_alpha(0.6), p.line1);
        text(
            ui,
            label,
            Rect::new(rect.x + 10.0, rect.y + 8.0, rect.w - 20.0, 14.0),
            10.0,
            500,
            p.ink4,
            TextAlign::Start,
        );
        draw_mono(
            ui,
            &value,
            Rect::new(rect.x + 10.0, rect.y + 24.0, rect.w - 20.0, 22.0),
            14.0,
            700,
            color,
            TextAlign::Start,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_copy_card(
    ui: &mut Ui<Msg>,
    ip: &IpCalculator,
    p: &Palette,
    rect: Rect,
    key: &'static str,
    label: &str,
    shown: &str,
    copy_value: &str,
    ink: Color,
    weight: u16,
    focus_rect: &mut Option<Rect>,
) {
    card(ui, rect, 12.0, p.sunken.with_alpha(0.6), p.line1);
    text(ui, label, Rect::new(rect.x + 10.0, rect.y + 8.0, rect.w - 20.0, 14.0), 10.0, 500, p.ink4, TextAlign::Start);
    draw_mono(
        ui,
        shown,
        Rect::new(rect.x + 10.0, rect.y + 26.0, rect.w - 44.0, 20.0),
        12.0,
        weight,
        ink,
        TextAlign::Start,
    );

    let copy_r = Rect::new(rect.right() - 30.0, rect.y + 24.0, 22.0, 22.0);
    let copied = ip.is_copied(key);
    let tip = tr(if copied { "Copied!" } else { "Copy result" });
    ui.with_id(&("copy", key), |ui| {
        let id = ui.make_id(key);
        let mut spec = Spec::clickable(Role::Button, tip, Msg::Tool(ToolMsg::IpCopy { key, value: copy_value.into() }));
        spec.tooltip = Some(tip.into());
        let resp = ui.widget(id, copy_r, spec);
        if resp.hovered || resp.pressed {
            ui.fill(copy_r, 6.0, ui.theme().hover);
        }
        if resp.focus_visible {
            ui.stroke(copy_r, 6.0, 2.0, ui.theme().focus_ring);
        }
        if resp.focused {
            *focus_rect = Some(rect);
        }
        let icon = if copied { Icon::Check } else { Icon::Copy };
        let color = if copied {
            p.ok
        } else if resp.hovered {
            p.ink_strong
        } else {
            p.ink5
        };
        lucide::draw(ui, icon, copy_r, 12.0, color);
    });
}

fn pill_width(ui: &mut Ui<Msg>, label: &str) -> f32 {
    ui.measure(label, &TextStyle::new(11.0, 500)).x.ceil() + 38.0
}

fn paint_pills(ui: &mut Ui<Msg>, p: &Palette, info: &ipcalc::SubnetInfo, x: f32, y: f32, w: f32) -> f32 {
    let class_lbl = format!("{} {}", tr("Class"), tr(&info.ip_class));
    let type_lbl = tr(&info.ip_type);
    let (w1, w2) = (pill_width(ui, &class_lbl), pill_width(ui, type_lbl).min(w));
    draw_pill(ui, Rect::new(x, y, w1, PILL_H), Icon::Server, &class_lbl, p.indigo_300, p.indigo_500);
    if w1 + 8.0 + w2 <= w {
        draw_pill(ui, Rect::new(x + w1 + 8.0, y, w2, PILL_H), Icon::Shield, type_lbl, p.purple_300, p.purple_500);
        y + PILL_H
    } else {
        let y2 = y + PILL_H + 8.0;
        draw_pill(ui, Rect::new(x, y2, w2, PILL_H), Icon::Shield, type_lbl, p.purple_300, p.purple_500);
        y2 + PILL_H
    }
}

fn draw_pill(ui: &mut Ui<Msg>, r: Rect, icon: Icon, label: &str, ink: Color, base: Color) {
    card(ui, r, 8.0, base.with_alpha(0.10), base.with_alpha(0.20));
    lucide::draw(ui, icon, Rect::new(r.x + 10.0, r.y + (r.h - 12.0) / 2.0, 12.0, 12.0), 12.0, ink);
    text(ui, label, Rect::new(r.x + 28.0, r.y, (r.w - 38.0).max(0.0), r.h), 11.0, 500, ink, TextAlign::Start);
}

#[allow(clippy::too_many_arguments)]
fn paint_subnetting(
    ui: &mut Ui<Msg>,
    ip: &mut IpCalculator,
    ip_ui: &mut IpCalcUi,
    p: &Palette,
    cidr: u8,
    split: &ipcalc::SubnetSplitResult,
    area: Rect,
    focus_rect: &mut Option<Rect>,
    again: &mut bool,
) -> Option<(PopupRequest, Vec<String>, usize)> {
    let list_h = subnet_list_height(split.items.len());
    let pager_h = if split.total_pages > 1 { PAGER_H } else { 0.0 };
    let card_r = Rect::new(area.x, area.y, area.w, 46.0 + list_h + pager_h + 12.0);
    card(ui, card_r, 12.0, p.sunken.with_alpha(0.6), p.line1);

    let (ix, iw) = (card_r.x + 12.0, card_r.w - 24.0);
    let mut cy = card_r.y + 12.0;

    let title_str = tr("Subnetting");
    let title_w = ui.measure(title_str, &TextStyle::new(11.0, 600)).x.ceil() + 22.0;
    lucide::draw(ui, Icon::Layers, Rect::new(ix, cy + 5.0, 14.0, 14.0), 14.0, p.warn);
    text(ui, title_str, Rect::new(ix + 20.0, cy, title_w, 24.0), 11.0, 600, p.ink3, TextAlign::Start);

    let options: Vec<String> = ((cidr + 1)..=32)
        .map(|c| {
            let subnets = ipcalc::format_count(1u64 << (c - cidr));
            let hosts = ipcalc::format_count((1u64 << (32 - c)).saturating_sub(2));
            format!("/{c} ({subnets} {} {hosts} {})", tr("subnets ×"), tr("hosts"))
        })
        .collect();
    let target = ip.split_prefix.max((cidr + 1).min(32));
    let selected = usize::from(target.saturating_sub(cidr + 1)).min(options.len().saturating_sub(1));
    let current = options.get(selected).map_or("", String::as_str);

    let prefix_lbl = tr("Subnet prefix:");
    let prefix_lbl_w = ui.measure(prefix_lbl, &TextStyle::new(10.0, 400)).x.ceil() + 2.0;
    let max_drop_w = (iw - title_w - prefix_lbl_w - 14.0).max(110.0);
    let drop_w = (ui.measure(current, &mono(10.0, 400)).x.ceil() + 34.0).clamp(110.0, max_drop_w);
    let drop_r = Rect::new(ix + iw - drop_w, cy, drop_w, 24.0);
    text(
        ui,
        prefix_lbl,
        Rect::new(drop_r.x - 6.0 - prefix_lbl_w, cy, prefix_lbl_w, 24.0),
        10.0,
        400,
        p.ink4,
        TextAlign::End,
    );

    let was_open = ip_ui.split_select.open;
    let (req, combo_focused) =
        amber_select_at(ui, p, drop_r, tr("Subnet prefix:"), current, options.len(), &mut ip_ui.split_select);
    if combo_focused {
        *focus_rect = Some(Rect::new(area.x, area.y, area.w, 40.0));
    }
    if ip_ui.split_select.open != was_open {
        *again = true;
    }
    cy += 34.0;

    let view_r = Rect::new(ix, cy, iw, list_h);
    let content_h = split.items.len() as f32 * SUB_ROW_H + split.items.len().saturating_sub(1) as f32 * SUB_ROW_GAP;
    let inner_id = ui.make_id("ipcalc-subnets");
    ip_ui.inner_scroll.set_extent(content_h, view_r.h);
    ui.scroll_events(inner_id, view_r, &mut ip_ui.inner_scroll, false);
    ui.widget(inner_id, view_r, Spec { scroll: true, ..Spec::new(Role::List, tr("Subnets")) });

    let row_w = view_r.w - if content_h > view_r.h { 8.0 } else { 0.0 };
    let inner_off = ip_ui.inner_scroll.offset();
    ui.clip(view_r, 0.0, |ui| {
        for (i, sub) in split.items.iter().enumerate() {
            let row_r =
                Rect::new(view_r.x, view_r.y - inner_off + i as f32 * (SUB_ROW_H + SUB_ROW_GAP), row_w, SUB_ROW_H);
            if row_r.bottom() < view_r.y || row_r.y > view_r.bottom() {
                continue;
            }
            ui.with_id(&("subnet", sub.index), |ui| {
                let row_id = ui.make_id("row");
                let idx_str = format!("#{}", sub.index);
                let net_str = format!("{}/{}", sub.network_address, sub.cidr);
                let hosts_str = format!("{} {}", ipcalc::format_count(sub.usable_hosts), tr("hosts"));
                let resp = ui.widget(row_id, row_r, Spec::new(Role::ListItem, net_str.as_str()));
                card(
                    ui,
                    row_r,
                    8.0,
                    if resp.hovered { p.surface2 } else { p.surface1 }.with_alpha(0.6),
                    p.tint.with_alpha(0.05),
                );

                let idx_w = ui.measure(&idx_str, &mono(10.0, 400)).x.ceil().max(28.0) + 4.0;
                draw_mono(
                    ui,
                    &idx_str,
                    Rect::new(row_r.x + 8.0, row_r.y, idx_w, row_r.h),
                    10.0,
                    400,
                    p.ink5,
                    TextAlign::Start,
                );
                let net_x = row_r.x + 12.0 + idx_w;
                let net_w = ui.measure(&net_str, &mono(10.0, 700)).x.ceil() + 4.0;
                draw_mono(
                    ui,
                    &net_str,
                    Rect::new(net_x, row_r.y, net_w, row_r.h),
                    10.0,
                    700,
                    p.indigo_300,
                    TextAlign::Start,
                );
                let hosts_w = ui.measure(&hosts_str, &mono(10.0, 600)).x.ceil() + 4.0;
                draw_mono(
                    ui,
                    &hosts_str,
                    Rect::new(row_r.right() - 8.0 - hosts_w, row_r.y, hosts_w, row_r.h),
                    10.0,
                    600,
                    p.ok,
                    TextAlign::End,
                );
                let range_x = net_x + net_w + 8.0;
                let range_w = (row_r.right() - 16.0 - hosts_w - range_x).max(0.0);
                draw_mono(
                    ui,
                    &sub.host_range,
                    Rect::new(range_x, row_r.y, range_w, row_r.h),
                    10.0,
                    400,
                    p.ink4,
                    TextAlign::Center,
                );
            });
        }
    });
    ui.scroll_thumb(inner_id, view_r, &ip_ui.inner_scroll);
    cy += list_h;

    if split.total_pages > 1 {
        paint_pager(ui, ip, ip_ui, p, split, ix, cy + 10.0, iw, focus_rect, again);
    }

    req.map(|r| (r, options, selected))
}

fn amber_select_at(
    ui: &mut Ui<Msg>,
    p: &Palette,
    rect: Rect,
    name: &str,
    current: &str,
    count: usize,
    state: &mut SelectState,
) -> (Option<PopupRequest>, bool) {
    let t = ui.theme();
    let id = ui.make_id(name);
    let opens = ui.events().iter().any(|e| match e {
        Event::Click { id: c, .. } => *c == id,
        Event::Key { id: k, key } => *k == Some(id) && key.key == Key::Down,
        _ => false,
    });
    if opens && !ui.is_disabled() {
        if state.open {
            state.close();
        } else {
            state.open_at(0);
        }
    }
    let mut spec: Spec<Msg> = Spec::focusable(Role::ComboBox, name);
    spec.value = Some(current.to_string());
    spec.expanded = Some(state.open);
    spec.cursor = Cursor::Hand;
    let r = ui.widget(id, rect, spec);
    let look = t.field.look(r.enabled, r.pressed, r.hovered, r.focus_visible);
    ui.fill(rect, 4.0, look.fill);
    ui.stroke(rect, 4.0, 1.0, p.line1);
    draw_mono(
        ui,
        current,
        Rect::new(rect.x + 8.0, rect.y, (rect.w - 28.0).max(0.0), rect.h),
        10.0,
        400,
        p.amber_300,
        TextAlign::Start,
    );
    lucide::draw(
        ui,
        Icon::ChevronDown,
        Rect::new(rect.right() - 20.0, rect.y + (rect.h - 12.0) / 2.0, 12.0, 12.0),
        12.0,
        p.ink4,
    );
    ui.ripple(&r, 4.0);
    if r.focus_visible {
        ui.stroke(rect.inflate(2.0), 6.0, 2.0, t.focus_ring);
    }
    let popup = state.open.then(|| {
        let size = Point::new(rect.w.max(260.0), 18.0 + t.control_h + count.clamp(1, 8) as f32 * 32.0);
        PopupRequest { id, kind: PopupKind::Select, anchor: rect, size }
    });
    if let Some(req) = popup {
        ui.request_popup(req);
    }
    (popup, r.focused)
}

#[allow(clippy::too_many_arguments)]
fn paint_pager(
    ui: &mut Ui<Msg>,
    ip: &mut IpCalculator,
    ip_ui: &mut IpCalcUi,
    p: &Palette,
    split: &ipcalc::SubnetSplitResult,
    x: f32,
    y: f32,
    w: f32,
    focus_rect: &mut Option<Rect>,
    again: &mut bool,
) {
    ui.fill(Rect::new(x, y, w, 1.0), 0.0, p.tint.with_alpha(0.05));
    let row_y = y + 9.0;
    let start = (split.current_page - 1) * split.page_size + 1;
    let end = split.total_subnets.min(split.current_page * split.page_size);
    let summary = format!(
        "{} {}\u{2013}{} {} {}",
        tr("Showing"),
        ipcalc::format_count(start as u64),
        ipcalc::format_count(end as u64),
        tr("of"),
        ipcalc::format_count(split.total_subnets as u64)
    );

    let total_label = format!("/ {}", ipcalc::format_count(split.total_pages as u64));
    let total_w = ui.measure(&total_label, &mono(10.0, 400)).x.ceil() + 2.0;
    let (btn_sz, gap, jump_w) = (22.0, 4.0, 40.0);
    let controls_w = 4.0 * btn_sz + 3.0 * gap + 12.0 + jump_w + total_w;

    text(
        ui,
        &summary,
        Rect::new(x, row_y, (w - controls_w - 8.0).max(60.0), 24.0),
        10.0,
        400,
        p.ink4,
        TextAlign::Start,
    );

    let mut cx = x + w - controls_w;
    let (at_start, at_end) = (split.current_page <= 1, split.current_page >= split.total_pages);
    pager_btn(
        ui,
        p,
        "first",
        Rect::new(cx, row_y + 1.0, btn_sz, btn_sz),
        Icon::ChevronsLeft,
        tr("First page"),
        at_start,
        ToolMsg::IpSetPage(1),
        focus_rect,
    );
    cx += btn_sz + gap;
    pager_btn(
        ui,
        p,
        "prev",
        Rect::new(cx, row_y + 1.0, btn_sz, btn_sz),
        Icon::ChevronLeft,
        tr("Previous"),
        at_start,
        ToolMsg::SplitPage(-1),
        focus_rect,
    );
    cx += btn_sz + gap + 4.0;

    let was_focused = ip_ui.jump_was_focused;
    let jr = ui.with_field_font(mono(10.0, 400), |ui| {
        ui.text_field_at(Rect::new(cx, row_y, jump_w, 24.0), tr("Page number"), &mut ip.jump_page, "1")
    });
    if jr.response.focused {
        *focus_rect = Some(Rect::new(x, row_y, w, 34.0));
    }
    ip_ui.jump_was_focused = jr.response.focused;
    if jr.submitted || (was_focused && !jr.response.focused) {
        ip.commit_jump();
        *again = true;
    }
    cx += jump_w + 4.0;

    draw_mono(ui, &total_label, Rect::new(cx, row_y, total_w, 24.0), 10.0, 400, p.ink5, TextAlign::Start);
    cx += total_w + 4.0;

    pager_btn(
        ui,
        p,
        "next",
        Rect::new(cx, row_y + 1.0, btn_sz, btn_sz),
        Icon::ChevronRight,
        tr("Next page"),
        at_end,
        ToolMsg::SplitPage(1),
        focus_rect,
    );
    cx += btn_sz + gap;
    pager_btn(
        ui,
        p,
        "last",
        Rect::new(cx, row_y + 1.0, btn_sz, btn_sz),
        Icon::ChevronsRight,
        tr("Last page"),
        at_end,
        ToolMsg::IpSetPage(split.total_pages),
        focus_rect,
    );
}

#[allow(clippy::too_many_arguments)]
fn pager_btn(
    ui: &mut Ui<Msg>,
    p: &Palette,
    key: &str,
    r: Rect,
    icon: Icon,
    tip: &str,
    disabled: bool,
    msg: ToolMsg,
    focus_rect: &mut Option<Rect>,
) {
    ui.disabled(disabled, |ui| {
        let draw = |ui: &mut Ui<Msg>| {
            ui.with_id(&("pager", key), |ui| {
                let id = ui.make_id(key);
                let mut spec = Spec::clickable(Role::Button, tip, Msg::Tool(msg));
                spec.tooltip = Some(tip.into());
                let resp = ui.widget(id, r, spec);
                card(ui, r, 4.0, p.surface1, p.line1);
                if resp.focus_visible {
                    ui.stroke(r.inflate(2.0), 6.0, 2.0, ui.theme().focus_ring);
                }
                if resp.focused {
                    *focus_rect = Some(Rect::new(r.x, r.y, r.w, r.h + 12.0));
                }
                lucide::draw(ui, icon, r, 12.0, if resp.hovered && !disabled { p.ink_strong } else { p.ink4 });
            });
        };
        if disabled {
            ui.opacity(0.3, draw);
        } else {
            draw(ui);
        }
    });
}

fn paint_error_card(ui: &mut Ui<Msg>, p: &Palette, lines: &[String], rect: Rect) {
    card(ui, rect, 12.0, p.rose_500.with_alpha(0.10), p.rose_500.with_alpha(0.20));
    lucide::draw(
        ui,
        Icon::Info,
        Rect::new(rect.x + 16.0, rect.y + (rect.h - 16.0) / 2.0, 16.0, 16.0),
        16.0,
        p.rose_300,
    );
    let mut ty = rect.y + (rect.h - lines.len().max(1) as f32 * 18.0) / 2.0;
    for line in lines {
        text(
            ui,
            line,
            Rect::new(rect.x + 40.0, ty, (rect.w - 56.0).max(40.0), 18.0),
            12.0,
            400,
            p.rose_300,
            TextAlign::Start,
        );
        ty += 18.0;
    }
}
