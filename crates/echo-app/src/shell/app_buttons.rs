//! App button popups (previews, menu) and the pointer state the screen keeps for the buttons.

use super::actions_view::ActionMsg;
use super::lucide::{self, Icon};
use super::view::{label, BarData, Msg, PanelKind};
use echo_core::app_menu::AppMenuItem;
use echo_core::bar_actions::MediaCommand;
use echo_core::bar_apps::{self, Hover, HoverChange, Over, PinnedDrop};
use echo_core::i18n::tr;
use echo_core::screen_side::Rect as PxRect;
use echo_platform::thumbs::{PreviewSlot, ThumbnailStrip};
use echo_ui::{Rect, Role, Spec, TextAlign, TextOpts, Ui};

/// The open context menu.
pub struct AppMenu {
    pub key: String,
    pub items: Vec<AppMenuItem>,
}

/// Pointer travel that turns a click on a button into a drag, DIPs.
const SLOP: f32 = 6.0;

#[derive(Clone, Copy, Debug)]
struct AppDrag {
    from: usize,
    pinned: bool,
    start: (f32, f32),
    moved: bool,
    drop: PinnedDrop,
}

/// Hover, drag and live previews of one screen.
#[derive(Default)]
pub struct AppPointer {
    pub hover: Hover,
    drag: Option<AppDrag>,
    /// Which app the open popup belongs to, to survive a reshuffle of the buttons.
    pub key: String,
    strip: Option<ThumbnailStrip>,
}

/// The button whose popup `kind` is.
pub fn popup_button(kind: PanelKind) -> Option<usize> {
    match kind {
        PanelKind::App(i) | PanelKind::AppMenu(i) => Some(i),
        _ => None,
    }
}

impl AppPointer {
    pub fn press(&mut self, button: Option<usize>, pinned: bool, at: (f32, f32)) {
        self.drag = button.map(|from| AppDrag { from, pinned, start: at, moved: false, drop: PinnedDrop::None });
        self.hover.cancel();
    }

    pub fn has_pinned_drag(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.pinned)
    }

    pub fn is_dragging_pinned(&self) -> bool {
        self.drag.as_ref().is_some_and(|d| d.pinned && d.moved)
    }

    pub fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some_and(|d| d.pinned && d.moved)
    }

    /// Updates drag state; returns `Some(slot)` when the drop slot visibility/position changes.
    pub fn moved(
        &mut self,
        at: (f32, f32),
        slots: &[(f32, f32)],
        bar_pos: (f32, f32),
        bar_size: (f32, f32),
        vertical: bool,
    ) -> Option<Option<(usize, usize)>> {
        let drag = self.drag.as_mut()?;
        let prev = match drag.drop {
            PinnedDrop::Reorder { gap, to } => Some((gap, to)),
            _ => None,
        };
        drag.moved |= (at.0 - drag.start.0).abs().max((at.1 - drag.start.1).abs()) > SLOP;
        if !drag.pinned || !drag.moved {
            return None;
        }
        drag.drop = bar_apps::pinned_drop(slots, drag.from, prev.map(|p| p.0), bar_pos, bar_size, vertical);
        let next = match drag.drop {
            PinnedDrop::Reorder { gap, to } => Some((gap, to)),
            _ => None,
        };
        (next != prev).then_some(next.map(|(_, to)| (drag.from, to)))
    }

    /// Ends a press: `Some((from, drop))` if the pointer moved past `SLOP`.
    pub fn release(&mut self) -> Option<(usize, PinnedDrop)> {
        let drag = self.drag.take()?;
        drag.moved.then_some((drag.from, if drag.pinned { drag.drop } else { PinnedDrop::None }))
    }

    /// Follows the pointer for the hover popups.
    pub fn pointer(&mut self, over: Over, kind: PanelKind, panel_open: bool, now: u64) {
        let shown = popup_button(kind).filter(|_| panel_open);
        let menu = matches!(kind, PanelKind::AppMenu(_)) && panel_open;
        // Another panel is in use, a context menu is open, or a press is in progress.
        if self.drag.is_some() || menu || (panel_open && shown.is_none()) {
            self.hover.cancel();
            return;
        }
        self.hover.pointer(over, shown, bar_apps::PREVIEW_GRACE_MS, now);
    }

    pub fn poll(&mut self, now: u64) -> Option<HoverChange> {
        self.hover.poll(now)
    }

    /// Shows the live pictures of `windows` in the cards of a popup at `panel` (window pixels).
    pub fn previews(&mut self, window: u64, panel: PxRect, scale: f32, windows: &[(u64, bool)]) {
        if windows.is_empty() {
            self.strip = None;
            return;
        }
        let px = |v: f32| (v * scale).round() as i32;
        let slots: Vec<PreviewSlot> = windows
            .iter()
            .take(bar_apps::PREVIEW_MAX)
            .enumerate()
            .map(|(i, &(source, has_media))| {
                let (tx, ty, w, h) = bar_apps::preview_thumb_for(has_media);
                let (x, y) = bar_apps::preview_card(i);
                let (left, top) = (panel.left + px(x + tx), panel.top + px(y + ty));
                let dest = PxRect::new(left, top, left + px(w), top + px(h));
                PreviewSlot { source, dest, opacity: 255, client_area_only: false }
            })
            .collect();
        self.strip.get_or_insert_with(|| ThumbnailStrip::new(window)).sync(&slots);
    }
}

/// Window cards; the pictures are drawn over them by the desktop compositor.
pub fn previews(ui: &mut Ui<Msg>, data: &BarData, index: usize, r: Rect) {
    let Some(app) = data.apps.get(index) else { return };
    if app.windows.is_empty() {
        label(ui, &app.name, Rect::new(r.x + 8.0, r.y + 12.0, r.w - 16.0, 30.0), true);
    }
    for (i, (id, title)) in app.windows.iter().take(bar_apps::PREVIEW_MAX).enumerate() {
        let (x, y) = bar_apps::preview_card(i);
        let card = Rect::new(r.x + x, r.y + y, bar_apps::PREVIEW_CARD.0, bar_apps::PREVIEW_CARD.1);
        ui.with_id(id, |ui| {
            let t = ui.theme();
            let widget = ui.make_id("window");
            let state = ui.widget(widget, card, Spec::clickable(Role::Button, title, Msg::Window(*id)));
            let fill = if state.hovered || state.pressed { t.hover } else { t.widget_bg };
            ui.fill(card, t.radius_md, fill);
            let name = Rect::new(card.x + 8.0, card.y, card.w - 40.0, bar_apps::PREVIEW_TITLE);
            let opts = TextOpts { align: TextAlign::Start, ellipsis: true };
            ui.draw_text(title, name, &t.font_caption, t.text, opts);
            let close = Rect::new(card.right() - 28.0, card.y + 2.0, 24.0, 24.0);
            let widget = ui.make_id("close");
            let spec = Spec::clickable(Role::Button, tr("Close window"), Msg::CloseWindow(*id));
            if ui.widget(widget, close, spec).hovered {
                ui.fill(close, t.radius_md, t.surface_pressed);
            }
            ui.glyph('\u{E8BB}', close, t.icon);

            if let Some(m) = data.actions.music.as_ref().filter(|_| data.media_window == Some(*id)) {
                let strip_y = card.bottom() - bar_apps::PREVIEW_MEDIA_H;
                let btn_w = 28.0;
                let btn_h = 24.0;
                let gap = 6.0;
                let start_x = card.x + (card.w - (3.0 * btn_w + 2.0 * gap)) / 2.0;
                let by = strip_y + (bar_apps::PREVIEW_MEDIA_H - btn_h) / 2.0;
                let toggle_icon = if m.playing { Icon::Pause } else { Icon::Play };
                let toggle_name = if m.playing { tr("Pause") } else { tr("Play") };
                let controls = [
                    ("media-prev", Icon::SkipBack, tr("Previous track"), MediaCommand::Previous, m.can_prev),
                    ("media-play", toggle_icon, toggle_name, MediaCommand::PlayPause, m.can_play_pause),
                    ("media-next", Icon::SkipForward, tr("Next track"), MediaCommand::Next, m.can_next),
                ];
                for (btn_i, (key, icon, label, cmd, enabled)) in controls.into_iter().enumerate() {
                    let br = Rect::new(start_x + btn_i as f32 * (btn_w + gap), by, btn_w, btn_h);
                    if enabled {
                        let bid = ui.make_id(key);
                        let bstate = ui.widget(
                            bid,
                            br,
                            Spec::clickable(Role::Button, label, Msg::Action(ActionMsg::Media(cmd))),
                        );
                        if bstate.hovered || bstate.pressed {
                            ui.fill(br, t.radius_md, if bstate.pressed { t.surface_pressed } else { t.hover });
                        }
                    }
                    let size = if matches!(icon, Icon::Play | Icon::Pause) { 16.0 } else { 14.0 };
                    lucide::draw(ui, icon, br, size, if enabled { t.text } else { t.text_faint });
                }
            }
        });
    }
}

pub fn menu(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let Some(menu) = &data.menu else { return };
    let t = ui.theme();
    let (_, rows) = bar_apps::menu_rows(&menu.items);
    for (i, (item, (y, h))) in menu.items.iter().zip(rows).enumerate() {
        let row = Rect::new(r.x + 8.0, r.y + y, r.w - 16.0, h);
        let text = Rect::new(row.x + 10.0, row.y, row.w - 20.0, row.h);
        let opts = TextOpts { align: TextAlign::Start, ellipsis: true };
        match item {
            AppMenuItem::Separator => ui.fill(Rect::new(row.x, row.y + h / 2.0, row.w, 1.0), 0.0, t.border),
            AppMenuItem::Header(name) => ui.draw_text(name, text, &t.font_caption, t.text_faint, opts),
            AppMenuItem::Item { label: name, .. } => ui.with_id(&i, |ui| {
                let widget = ui.make_id("item");
                let spec = Spec::clickable(Role::Button, name, Msg::MenuItem(i));
                let state = ui.widget(widget, row, spec);
                if state.hovered || state.pressed {
                    ui.fill(row, t.radius_md, t.hover);
                }
                ui.draw_text(name, text, &t.font_caption, t.text, opts);
            }),
        }
    }
}
