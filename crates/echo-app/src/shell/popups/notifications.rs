//! Notifications popup: newest-first cards, click to open app, per-card dismiss, Clear all.

use std::collections::HashMap;

use echo_core::{
    chat::feed::wrap_plain,
    i18n::tr,
    notifications::{format_age, StoredNotification, WindowsNotification},
};
use echo_ui::{Color, Event, ImageId, Rect, Role, ScrollModel, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};

use super::{button, ghost, lucide, text, BarData, Icon, Msg};

const WIDTH: i32 = 380;
const MIN_HEIGHT: i32 = 224;
const MAX_HEIGHT: i32 = 480;
const HEAD_H: f32 = 53.0;
const PAD: f32 = 14.0;
const CARD_PAD: f32 = 12.0;
const CARD_GAP: f32 = 8.0;
const LOGO_SIZE: f32 = 28.0;
const TEXT_X_OFFSET: f32 = CARD_PAD + LOGO_SIZE + 10.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotifMsg {
    Open(u32),
    DismissPill,
    Remove(u32),
    ClearAll,
    OpenSettings,
    Close,
}

#[derive(Clone, Debug, Default)]
pub struct NotificationsCard {
    pub enabled: bool,
    pub items: Vec<StoredNotification>,
    pub logos: HashMap<String, ImageId>,
    pub unread: usize,
    pub access_denied: bool,
    pub now_ms: i64,
    pub scroll: ScrollModel,
    pub active: Option<WindowsNotification>,
}

impl NotificationsCard {
    pub fn card_logo(&self, aumid: &str) -> Option<ImageId> {
        self.logos.get(aumid).copied()
    }
}

pub fn size(data: &BarData) -> (i32, i32) {
    let card = &data.notifications;
    let denied_h = if card.access_denied { 76 } else { 0 };
    if card.items.is_empty() {
        return (WIDTH, (HEAD_H as i32 + denied_h + 170).clamp(MIN_HEIGHT, MAX_HEIGHT));
    }
    let approx_body_h = card
        .items
        .iter()
        .map(|s| {
            let title_lines = (s.item.title.chars().count().div_ceil(34)).clamp(0, 2);
            let body_lines = (s.item.body.chars().count().div_ceil(38)).clamp(0, 4);
            38 + (title_lines + body_lines) as i32 * 16 + CARD_GAP as i32
        })
        .sum::<i32>()
        + (PAD as i32) * 2
        - CARD_GAP as i32;
    (WIDTH, (HEAD_H as i32 + denied_h + approx_body_h).clamp(MIN_HEIGHT, MAX_HEIGHT))
}

struct MeasuredCard {
    id: u32,
    aumid: String,
    app_name: String,
    age: String,
    title_lines: Vec<String>,
    body_lines: Vec<String>,
    height: f32,
    unread: bool,
    a11y: String,
}

fn measure_cards(ui: &mut Ui<Msg>, items: &[StoredNotification], now_ms: i64, card_w: f32) -> Vec<MeasuredCard> {
    let title_st = TextStyle::new(12.5, 600);
    let body_st = TextStyle::new(12.0, 400);
    let text_w = (card_w - TEXT_X_OFFSET - CARD_PAD - 24.0).max(60.0);

    items
        .iter()
        .map(|s| {
            let item = &s.item;
            let title_lines = if item.title.trim().is_empty() {
                Vec::new()
            } else {
                let mut lines = wrap_plain(item.title.trim(), text_w, |t| ui.measure(t, &title_st).x);
                lines.truncate(2);
                lines
            };
            let body_lines = if item.body.trim().is_empty() {
                Vec::new()
            } else {
                let mut lines = wrap_plain(item.body.trim(), text_w, |t| ui.measure(t, &body_st).x);
                lines.truncate(4);
                lines
            };
            let age = format_age(item.created_at_ms, now_ms);
            let mut h = CARD_PAD + 18.0 + 4.0 + CARD_PAD;
            if !title_lines.is_empty() {
                h += title_lines.len() as f32 * 16.0 + 2.0;
            }
            if !body_lines.is_empty() {
                h += body_lines.len() as f32 * 15.5;
            }
            h = h.max(LOGO_SIZE + 2.0 * CARD_PAD);

            let mut parts = Vec::new();
            if !item.app_name.is_empty() {
                parts.push(item.app_name.clone());
            }
            if !item.title.trim().is_empty() {
                parts.push(item.title.trim().to_string());
            }
            if !item.body.trim().is_empty() {
                parts.push(item.body.trim().to_string());
            }
            parts.push(age.clone());
            let a11y = parts.join(". ");

            MeasuredCard {
                id: item.id,
                aumid: item.aumid.clone(),
                app_name: item.app_name.clone(),
                age,
                title_lines,
                body_lines,
                height: h,
                unread: s.unread,
                a11y,
            }
        })
        .collect()
}

pub fn notifications_panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) {
    let body = draw_header(ui, data, r);
    let t = ui.theme().clone();
    let view = Rect::new(body.x + 1.0, body.y, (body.w - 2.0).max(0.0), (body.h - 1.0).max(0.0));

    let mut top_y = view.y;
    if data.notifications.access_denied {
        let banner = Rect::new(view.x + PAD, view.y + 10.0, (view.w - 2.0 * PAD).max(0.0), 62.0);
        paint_denied_banner(ui, banner);
        top_y = banner.bottom() + 4.0;
    }

    let list_view = Rect::new(view.x, top_y, view.w, (view.bottom() - top_y).max(0.0));
    if data.notifications.items.is_empty() {
        paint_empty(ui, list_view);
        return;
    }

    let inner_w = (list_view.w - 2.0 * PAD).max(80.0);
    let measured_full = measure_cards(ui, &data.notifications.items, data.notifications.now_ms, inner_w);
    let total_full: f32 = measured_full.iter().map(|c| c.height).sum::<f32>()
        + 2.0 * PAD
        + CARD_GAP * measured_full.len().saturating_sub(1) as f32;
    let needs_bar = total_full > list_view.h;
    let card_w = inner_w - if needs_bar { 8.0 } else { 0.0 };
    let cards = if needs_bar {
        measure_cards(ui, &data.notifications.items, data.notifications.now_ms, card_w)
    } else {
        measured_full
    };
    let content_h: f32 =
        cards.iter().map(|c| c.height).sum::<f32>() + 2.0 * PAD + CARD_GAP * cards.len().saturating_sub(1) as f32;

    let logos = data.notifications.logos.clone();
    let scroll_id = ui.make_id("notifications-scroll");
    data.notifications.scroll.set_extent(content_h, list_view.h);
    ui.scroll_events(scroll_id, list_view, &mut data.notifications.scroll, false);
    ui.widget(scroll_id, list_view, Spec { scroll: true, ..Spec::new(Role::Pane, tr("Notifications")) });

    let focus_moved = ui.events().iter().any(|e| matches!(e, Event::FocusChanged { .. }));
    let mut focus_rect: Option<Rect> = None;
    let offset = data.notifications.scroll.offset();

    ui.clip(r, super::RADIUS, |ui| {
        ui.clip(list_view, 0.0, |ui| {
            let x = list_view.x + PAD;
            let mut y = list_view.y + PAD - offset;
            ui.focus_group("notifications-list", |ui| {
                for c in &cards {
                    let card_r = Rect::new(x, y, card_w, c.height);
                    paint_card(ui, &t, card_r, c, logos.get(&c.aumid).copied(), &mut focus_rect);
                    y += c.height + CARD_GAP;
                }
            });
        });
        ui.scroll_thumb(scroll_id, list_view, &data.notifications.scroll);
    });

    if focus_moved {
        if let Some(fr) = focus_rect {
            if fr.y < list_view.y {
                data.notifications.scroll.scroll_to(offset - (list_view.y - fr.y) - 8.0);
            } else if fr.bottom() > list_view.bottom() {
                data.notifications.scroll.scroll_to(offset + (fr.bottom() - list_view.bottom()) + 8.0);
            }
        }
    }
}

fn draw_header(ui: &mut Ui<Msg>, data: &BarData, r: Rect) -> Rect {
    let t = ui.theme().clone();
    let head = Rect::new(r.x, r.y, r.w, HEAD_H);
    let body = Rect::new(r.x, head.bottom(), r.w, (r.h - head.h).max(0.0));
    if t.kind == ThemeKind::Dark {
        ui.clip(r, super::RADIUS, |ui| {
            ui.fill(head, 0.0, Color::hex(0x18181b, 0.96));
            ui.fill(body, 0.0, Color::hex(0x202022, 0.96));
        });
    }
    ui.fill(Rect::new(r.x, head.bottom() - 1.0, r.w, 1.0), 0.0, t.fill);
    ui.stroke(r, super::RADIUS, 1.0, t.accent_line);

    lucide::draw(ui, Icon::Bell, Rect::new(r.x + 17.0, r.y + 18.0, 16.0, 16.0), 16.0, t.text);

    let close_r = Rect::new(r.right() - 45.0, r.y + 12.0, 28.0, 28.0);
    let mut right_edge = close_r.x - 6.0;
    if !data.notifications.items.is_empty() {
        let clear_lbl = tr("Clear all");
        let clear_st = TextStyle::new(11.5, 500);
        let cw = (ui.measure(clear_lbl, &clear_st).x + 16.0).ceil();
        let clear_r = Rect::new(right_edge - cw, r.y + 13.0, cw, 26.0);
        let hovered = ghost(ui, "notif-clear-all", clear_r, clear_lbl, Msg::Notif(NotifMsg::ClearAll));
        ui.draw_text(
            clear_lbl,
            clear_r,
            &clear_st,
            if hovered { t.text_strong } else { t.text_dim },
            TextOpts { align: TextAlign::Center, ellipsis: false },
        );
        right_edge = clear_r.x - 8.0;
    }

    let title_w = (right_edge - (r.x + 41.0)).max(40.0);
    text(ui, tr("Notifications"), Rect::new(r.x + 41.0, r.y, title_w, 52.0), 13.0, 600, t.text, TextAlign::Start);

    let close_hovered = ghost(ui, "close", close_r, tr("Close popup"), Msg::Notif(NotifMsg::Close));
    lucide::draw(ui, Icon::X, close_r, 18.0, if close_hovered { t.text_strong } else { t.text_dim });
    body
}

fn paint_card(
    ui: &mut Ui<Msg>,
    t: &echo_ui::Theme,
    card_r: Rect,
    c: &MeasuredCard,
    logo: Option<ImageId>,
    focus_rect: &mut Option<Rect>,
) {
    let card_bg = if t.kind == ThemeKind::Dark { Color::hex(0xffffff, 0.04) } else { t.surface };
    ui.fill(card_r, 12.0, card_bg);

    let open_id = ui.make_id(&("notif-open", c.id));
    let mut open_spec = Spec::clickable(Role::ListItem, &c.a11y, Msg::Notif(NotifMsg::Open(c.id)));
    open_spec.selected = c.unread;
    let resp = ui.widget(open_id, card_r, open_spec);

    let remove_r = Rect::new(card_r.right() - 32.0, card_r.y + 8.0, 24.0, 24.0);
    let remove_name = if c.title_lines.is_empty() {
        format!("{}: {}", tr("Remove notification"), c.app_name)
    } else {
        format!("{}: {}", tr("Remove notification"), c.title_lines[0])
    };
    let rem_id = ui.make_id(&("notif-remove", c.id));
    let mut rem_spec = Spec::clickable(Role::Button, &remove_name, Msg::Notif(NotifMsg::Remove(c.id)));
    rem_spec.tooltip = Some(tr("Remove notification").into());
    let rem_resp = ui.widget(rem_id, remove_r, rem_spec);

    if resp.hovered && !rem_resp.hovered {
        ui.fill(card_r, 12.0, t.hover);
    } else if resp.pressed && !rem_resp.pressed {
        ui.fill(card_r, 12.0, t.surface_pressed);
    }
    ui.stroke(card_r, 12.0, 1.0, if resp.hovered { t.accent_line } else { t.line });
    if resp.focus_visible {
        ui.stroke(card_r, 12.0, 2.0, t.accent);
    }
    if resp.focused || rem_resp.focused {
        *focus_rect = Some(card_r);
    }

    let logo_r = Rect::new(card_r.x + CARD_PAD, card_r.y + CARD_PAD, LOGO_SIZE, LOGO_SIZE);
    if let Some(id) = logo {
        ui.clip(logo_r, 6.0, |ui| ui.image(id, logo_r));
    } else {
        ui.fill(logo_r, 6.0, t.accent_bg);
        let icon = if echo_core::notifications::is_own_aumid(&c.aumid) { Icon::Sparkles } else { Icon::Bell };
        lucide::draw(ui, icon, logo_r, 16.0, t.accent);
    }

    let tx = card_r.x + TEXT_X_OFFSET;
    let right_limit = remove_r.x - 6.0;
    let mut y = card_r.y + CARD_PAD;

    let age_st = TextStyle::new(10.5, 400);
    let age_w = ui.measure(&c.age, &age_st).x.ceil();
    let app_label = if c.app_name.is_empty() { tr("Notifications") } else { c.app_name.as_str() };
    let app_w = (right_limit - tx - age_w - 8.0).max(30.0);
    text(ui, app_label, Rect::new(tx, y, app_w, 16.0), 11.0, 500, t.accent, TextAlign::Start);
    ui.draw_text(
        &c.age,
        Rect::new(tx + app_w + 6.0, y, age_w + 2.0, 16.0),
        &age_st,
        t.text_dim,
        TextOpts { align: TextAlign::Start, ellipsis: false },
    );

    if c.unread {
        let dot = Rect::new(card_r.x + 5.0, card_r.y + 5.0, 6.0, 6.0);
        ui.fill(dot, 3.0, t.accent);
    }

    y += 18.0 + 4.0;
    let body_w = (right_limit - tx).max(40.0);
    for line in &c.title_lines {
        text(ui, line, Rect::new(tx, y, body_w, 16.0), 12.5, 600, t.text_strong, TextAlign::Start);
        y += 16.0;
    }
    if !c.title_lines.is_empty() && !c.body_lines.is_empty() {
        y += 2.0;
    }
    for line in &c.body_lines {
        text(ui, line, Rect::new(tx, y, body_w, 15.5), 12.0, 400, t.text_dim, TextAlign::Start);
        y += 15.5;
    }

    if rem_resp.hovered || rem_resp.pressed {
        ui.fill(remove_r, 6.0, t.hover);
    }
    if rem_resp.focus_visible {
        ui.stroke(remove_r, 6.0, 2.0, t.accent);
    }
    lucide::draw(ui, Icon::X, remove_r, 12.0, if rem_resp.hovered { t.text_strong } else { t.text_dim });
}

fn paint_empty(ui: &mut Ui<Msg>, area: Rect) {
    let t = ui.theme();
    let cy = area.center().y - 14.0;
    lucide::draw(ui, Icon::Bell, Rect::new(area.center().x - 16.0, cy - 22.0, 32.0, 32.0), 26.0, t.text_dim);
    text(
        ui,
        tr("No notifications"),
        Rect::new(area.x + 20.0, cy + 16.0, (area.w - 40.0).max(0.0), 20.0),
        13.0,
        500,
        t.text_dim,
        TextAlign::Center,
    );
}

fn paint_denied_banner(ui: &mut Ui<Msg>, area: Rect) {
    let t = ui.theme();
    ui.fill(area, 10.0, t.warn.with_alpha(0.12));
    ui.stroke(area, 10.0, 1.0, t.warn.with_alpha(0.35));

    let btn_lbl = tr("Open Windows settings");
    let btn_st = TextStyle::new(11.0, 600);
    let btn_w = (ui.measure(btn_lbl, &btn_st).x + 18.0).ceil();
    let btn_r = Rect::new(area.x + 10.0, area.bottom() - 28.0, btn_w, 22.0);
    text(
        ui,
        tr("Windows blocked notification access for Echo"),
        Rect::new(area.x + 10.0, area.y + 8.0, (area.w - 20.0).max(0.0), 18.0),
        11.5,
        500,
        t.text,
        TextAlign::Start,
    );
    let hovered = button(ui, "notif-open-settings", btn_r, btn_lbl, Msg::Notif(NotifMsg::OpenSettings));
    ui.fill(btn_r, 6.0, if hovered { t.accent } else { t.accent.with_alpha(0.18) });
    ui.draw_text(
        btn_lbl,
        btn_r,
        &btn_st,
        if hovered { t.on_accent } else { t.accent },
        TextOpts { align: TextAlign::Center, ellipsis: false },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::render::sample_data;
    use echo_core::notifications::AppNotification;
    use echo_ui::{Input, RecordingCanvas, Session, Theme};

    fn sample_item(id: u32, unread: bool) -> StoredNotification {
        StoredNotification {
            item: AppNotification {
                id,
                aumid: format!("App.{id}"),
                app_name: format!("App {id}"),
                title: format!("Title {id}"),
                body: format!("Body {id}"),
                created_at_ms: 1_000_000,
            },
            unread,
        }
    }

    #[test]
    fn renders_empty_and_populated_cards_with_a11y_names() {
        let mut data = sample_data();
        data.notifications.enabled = true;
        data.notifications.now_ms = 1_120_000;

        let paint = |data: &mut BarData| {
            let (w, h) = size(data);
            let mut canvas = RecordingCanvas::new();
            let mut session = Session::new();
            session.paint(
                &mut canvas,
                &Theme::dark(),
                1.0,
                &Input::default(),
                &[],
                Rect::new(0.0, 0.0, w as f32, h as f32),
                |ui| {
                    let r = ui.remaining();
                    notifications_panel_mut(ui, data, r);
                },
            );
            (session.frame().clone(), canvas.ops)
        };

        let (_, empty_ops) = paint(&mut data);
        assert!(empty_ops
            .iter()
            .any(|op| matches!(op, echo_ui::DrawOp::Text { text, .. } if text == "No notifications")));

        data.notifications.items = vec![sample_item(1, true), sample_item(2, false)];
        let (frame, _) = paint(&mut data);
        assert!(frame.hits.iter().any(|h| h.action == Some(Msg::Notif(NotifMsg::Open(1))) && h.role == Role::ListItem));
        assert!(frame.hits.iter().any(|h| h.action == Some(Msg::Notif(NotifMsg::Remove(1))) && h.role == Role::Button));
        assert!(frame.hits.iter().any(|h| h.action == Some(Msg::Notif(NotifMsg::ClearAll))));

        let mut own_item = sample_item(3, true);
        own_item.item.aumid = echo_core::notifications::OWN_AUMID.into();
        data.notifications.items = vec![own_item];
        let (_, own_ops) = paint(&mut data);

        data.notifications.items = vec![sample_item(3, true)];
        let (_, other_ops) = paint(&mut data);
        assert_ne!(own_ops, other_ops);
    }
}
