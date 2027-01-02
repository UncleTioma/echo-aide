//! Downloads bar popup: recent files list with open, show in Explorer, and open folder.

use echo_core::{
    downloads::{fit_filename, format_age, format_size, DownloadFile, DownloadsStatus},
    i18n::tr,
};
use echo_ui::{Color, Event, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};

use super::{button, ghost, lucide, text, BarData, Icon, Msg};
use crate::shell::bar_tools::ToolMsg;

const WIDTH: i32 = 380;
const MIN_HEIGHT: i32 = 220;
const MAX_HEIGHT: i32 = 460;
const HEAD_H: f32 = 53.0;
const PAD: f32 = 14.0;
const ROW_H: f32 = 52.0;
const ROW_GAP: f32 = 8.0;

pub fn size(data: &BarData) -> (i32, i32) {
    let dl = &data.tools.downloads;
    if dl.status != DownloadsStatus::Ready || dl.files.is_empty() {
        return (WIDTH, MIN_HEIGHT);
    }
    let rows = dl.files.len() as i32;
    let body = PAD as i32 * 2 + rows * ROW_H as i32 + (rows - 1).max(0) * ROW_GAP as i32;
    (WIDTH, (HEAD_H as i32 + body).clamp(MIN_HEIGHT, MAX_HEIGHT))
}

pub fn downloads_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let mut scroll = data.tools.downloads_scroll;
    paint_downloads(ui, data, &mut scroll, r);
}

pub fn downloads_panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) {
    let mut scroll = std::mem::take(&mut data.tools.downloads_scroll);
    paint_downloads(ui, data, &mut scroll, r);
    data.tools.downloads_scroll = scroll;
}

fn paint_downloads(ui: &mut Ui<Msg>, data: &BarData, scroll: &mut echo_ui::ScrollModel, r: Rect) {
    let body = draw_header(ui, data, r);
    let t = ui.theme().clone();
    let view = Rect::new(body.x + 1.0, body.y, (body.w - 2.0).max(0.0), (body.h - 1.0).max(0.0));
    let dl = &data.tools.downloads;

    match dl.status {
        DownloadsStatus::Loading => {
            paint_state(ui, view, Icon::Download, tr("Loading…"), false);
            return;
        }
        DownloadsStatus::Unavailable => {
            paint_state(ui, view, Icon::AlertCircle, tr("Downloads folder unavailable"), false);
            return;
        }
        DownloadsStatus::Ready if dl.files.is_empty() => {
            paint_state(ui, view, Icon::FolderOpen, tr("No files in Downloads"), dl.folder.is_some());
            return;
        }
        DownloadsStatus::Ready => {}
    }

    let files = &dl.files;
    let now_ms = dl.now_ms;
    let inner_w = (view.w - 2.0 * PAD).max(80.0);
    let content_h = 2.0 * PAD + files.len() as f32 * ROW_H + (files.len().saturating_sub(1)) as f32 * ROW_GAP;
    let needs_bar = content_h > view.h;
    let row_w = inner_w - if needs_bar { 8.0 } else { 0.0 };

    let scroll_id = ui.make_id("downloads-scroll");
    scroll.set_extent(content_h, view.h);
    ui.scroll_events(scroll_id, view, scroll, false);
    ui.widget(scroll_id, view, Spec { scroll: true, ..Spec::new(Role::Pane, tr("Downloads")) });

    let focus_moved = ui.events().iter().any(|e| matches!(e, Event::FocusChanged { .. }));
    let mut focus_rect: Option<Rect> = None;
    let offset = scroll.offset();

    ui.clip(r, super::RADIUS, |ui| {
        ui.clip(view, 0.0, |ui| {
            let x = view.x + PAD;
            let mut y = view.y + PAD - offset;
            ui.focus_group("downloads-list", |ui| {
                for (i, file) in files.iter().enumerate() {
                    let row_r = Rect::new(x, y, row_w, ROW_H);
                    paint_row(ui, &t, row_r, i, file, now_ms, &mut focus_rect);
                    y += ROW_H + ROW_GAP;
                }
            });
        });
        ui.scroll_thumb(scroll_id, view, scroll);
    });

    if focus_moved {
        if let Some(fr) = focus_rect {
            if fr.y < view.y {
                scroll.scroll_to(offset - (view.y - fr.y) - 8.0);
            } else if fr.bottom() > view.bottom() {
                scroll.scroll_to(offset + (fr.bottom() - view.bottom()) + 8.0);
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

    lucide::draw(ui, Icon::Download, Rect::new(r.x + 17.0, r.y + 18.0, 16.0, 16.0), 16.0, t.text);

    let close_r = Rect::new(r.right() - 45.0, r.y + 12.0, 28.0, 28.0);
    let mut right_edge = close_r.x - 6.0;
    if data.tools.downloads.folder.is_some() {
        let lbl = tr("Open folder");
        let st = TextStyle::new(11.5, 500);
        let bw = (ui.measure(lbl, &st).x + 32.0).ceil();
        let btn_r = Rect::new(right_edge - bw, r.y + 13.0, bw, 26.0);
        let hovered = ghost(ui, "downloads-open-folder", btn_r, lbl, Msg::Tool(ToolMsg::DownloadsOpenFolder));
        let ink = if hovered { t.text_strong } else { t.text_dim };
        lucide::draw(ui, Icon::FolderOpen, Rect::new(btn_r.x + 8.0, btn_r.y + 6.0, 14.0, 14.0), 14.0, ink);
        ui.draw_text(
            lbl,
            Rect::new(btn_r.x + 25.0, btn_r.y, bw - 31.0, btn_r.h),
            &st,
            ink,
            TextOpts { align: TextAlign::Start, ellipsis: false },
        );
        right_edge = btn_r.x - 8.0;
    }

    let title_w = (right_edge - (r.x + 41.0)).max(40.0);
    text(ui, tr("Downloads"), Rect::new(r.x + 41.0, r.y, title_w, 52.0), 13.0, 600, t.text, TextAlign::Start);

    let close_hovered = ghost(ui, "close", close_r, tr("Close popup"), Msg::Tool(ToolMsg::Close));
    lucide::draw(ui, Icon::X, close_r, 18.0, if close_hovered { t.text_strong } else { t.text_dim });
    body
}

fn paint_row(
    ui: &mut Ui<Msg>,
    t: &echo_ui::Theme,
    row_r: Rect,
    index: usize,
    file: &DownloadFile,
    now_ms: i64,
    focus_rect: &mut Option<Rect>,
) {
    let card_bg = if t.kind == ThemeKind::Dark { Color::hex(0xffffff, 0.04) } else { t.surface };
    ui.fill(row_r, 10.0, card_bg);

    let age = format_age(file.modified_ms, now_ms);
    let size = format_size(file.size);
    let detail = format!("{age} · {size}");
    let a11y = format!("{}. {detail}", file.name);

    let open_id = ui.make_id(&("dl-open", index));
    let open_resp =
        ui.widget(open_id, row_r, Spec::clickable(Role::ListItem, &a11y, Msg::Tool(ToolMsg::DownloadOpen(index))));

    let reveal_r = Rect::new(row_r.right() - 36.0, row_r.y + 12.0, 28.0, 28.0);
    let reveal_label = format!("{}: {}", tr("Show in Explorer"), file.name);
    let rev_id = ui.make_id(&("dl-reveal", index));
    let mut rev_spec = Spec::clickable(Role::Button, &reveal_label, Msg::Tool(ToolMsg::DownloadReveal(index)));
    rev_spec.tooltip = Some(tr("Show in Explorer").into());
    let rev_resp = ui.widget(rev_id, reveal_r, rev_spec);

    if open_resp.hovered && !rev_resp.hovered {
        ui.fill(row_r, 10.0, t.hover);
    } else if open_resp.pressed && !rev_resp.pressed {
        ui.fill(row_r, 10.0, t.surface_pressed);
    }
    ui.stroke(row_r, 10.0, 1.0, if open_resp.hovered { t.accent_line } else { t.line });
    if open_resp.focus_visible {
        ui.stroke(row_r, 10.0, 2.0, t.accent);
    }
    if open_resp.focused || rev_resp.focused {
        *focus_rect = Some(row_r);
    }

    let badge = Rect::new(row_r.x + 10.0, row_r.y + 12.0, 28.0, 28.0);
    ui.fill(badge, 7.0, t.accent_bg);
    lucide::draw(ui, lucide::file_kind_icon(file.kind), badge, 15.0, t.accent);

    let tx = badge.right() + 10.0;
    let tw = (reveal_r.x - tx - 8.0).max(40.0);
    let name_style = TextStyle::new(12.5, 600);
    let name = fit_filename(&file.name, tw, |s| ui.measure(s, &name_style).x);
    text(ui, &name, Rect::new(tx, row_r.y + 9.0, tw, 17.0), 12.5, 600, t.text_strong, TextAlign::Start);
    text(ui, &detail, Rect::new(tx, row_r.y + 27.0, tw, 15.0), 11.0, 400, t.text_dim, TextAlign::Start);

    if rev_resp.hovered || rev_resp.pressed {
        ui.fill(reveal_r, 6.0, t.hover);
    }
    if rev_resp.focus_visible {
        ui.stroke(reveal_r, 6.0, 2.0, t.accent);
    }
    lucide::draw(ui, Icon::FolderOpen, reveal_r, 15.0, if rev_resp.hovered { t.text_strong } else { t.text_dim });
}

fn paint_state(ui: &mut Ui<Msg>, area: Rect, icon: Icon, message: &str, show_open: bool) {
    let t = ui.theme();
    let cy = area.center().y - if show_open { 20.0 } else { 8.0 };
    lucide::draw(ui, icon, Rect::new(area.center().x - 16.0, cy - 22.0, 32.0, 32.0), 26.0, t.text_dim);
    text(
        ui,
        message,
        Rect::new(area.x + 20.0, cy + 16.0, (area.w - 40.0).max(0.0), 20.0),
        13.0,
        500,
        t.text_dim,
        TextAlign::Center,
    );
    if show_open {
        let lbl = tr("Open folder");
        let st = TextStyle::new(12.0, 600);
        let bw = (ui.measure(lbl, &st).x + 24.0).ceil().max(110.0);
        let btn_r = Rect::new(area.center().x - bw / 2.0, cy + 44.0, bw, 28.0);
        let hovered = button(ui, "downloads-empty-open", btn_r, lbl, Msg::Tool(ToolMsg::DownloadsOpenFolder));
        ui.fill(btn_r, 7.0, if hovered { t.accent } else { t.accent.with_alpha(0.18) });
        ui.draw_text(
            lbl,
            btn_r,
            &st,
            if hovered { t.on_accent } else { t.accent },
            TextOpts { align: TextAlign::Center, ellipsis: false },
        );
    }
}
