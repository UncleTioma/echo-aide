//! The panel's frame: header, the column of recordings and the empty state.

use echo_core::{
    i18n::tr,
    recordings::{self as core, Rec, RecStatus, Speaker},
};
use echo_ui::{Color, Event, Key, Point, Rect, Role, Spec, TextAlign, Ui};

use super::icons::{self, Icon};
use super::{Do, Painted, RecordingsPage};
use crate::shell::settings_look::{
    aligned, button_a11y, hex, icon, put, ring, style, style_of, wrap_lines, Look, Mark,
};

const HEAD_H: f32 = 48.0;
const TILE_H: f32 = 50.0;
const TILE_STEP: f32 = 54.0;

pub(super) fn speaker_name(speakers: &[Speaker], track: &str) -> String {
    speakers
        .iter()
        .find(|s| s.id == track && !s.label.is_empty())
        .map(|s| s.label.clone())
        .unwrap_or_else(|| tr(if track == "mic" { "Me" } else { "Speaker" }).to_string())
}

/// Microphone sky, system audio amber; darker on a light panel.
pub(super) fn speaker_color(k: &Look, track: &str) -> Color {
    hex(match (track == "mic", k.light) {
        (true, false) => 0x38bdf8,
        (true, true) => 0x0369a1,
        (false, false) => 0xf59e0b,
        (false, true) => 0xb45309,
    })
}

/// The status of a recording that is not plainly finished, and its colour.
pub(super) fn state_of(k: &Look, rec: &Rec) -> Option<(String, Color)> {
    let (text, color) = match rec.status {
        RecStatus::Recording => (tr("Recording").to_string(), k.danger),
        RecStatus::Paused => (tr("Paused").to_string(), k.warn),
        RecStatus::Transcribing => (format!("{} {}%", tr("Transcribing"), rec.percent), k.warn),
        RecStatus::Interrupted => (tr("Interrupted").to_string(), k.warn),
        RecStatus::Failed => (tr("Failed").to_string(), k.danger),
        RecStatus::Done if !rec.has_audio => (tr("Audio deleted").to_string(), k.ink5),
        RecStatus::Done => return None,
    };
    Some((text, color))
}

/// A square button with a line icon.
pub(super) fn icon_button<A: Clone>(
    ui: &mut Ui<'_, A>,
    k: &Look,
    rect: Rect,
    what: Icon,
    name: &str,
    on: bool,
    noop: &A,
) -> bool {
    let id = ui.make_id(name);
    let mut spec = Spec::clickable(Role::Button, name, noop.clone());
    spec.tooltip = Some(name.to_string());
    let r = ui.widget(id, rect, spec);
    let hot = r.hovered && r.enabled;
    if hot || on {
        ui.fill(rect, 8.0, k.surface2);
    }
    let color = if !r.enabled {
        k.ink5
    } else if hot || on {
        k.ink1
    } else {
        k.ink4
    };
    icons::draw(ui, what, rect.center(), 14.0, color);
    ring(ui, &r, 8.0);
    r.clicked
}

impl RecordingsPage {
    /// The whole panel inside `rect`; a menu may use all of `window`.
    pub fn panel<A: Clone>(&mut self, ui: &mut Ui<'_, A>, rect: Rect, window: Rect, noop: A) -> Painted {
        let k = Look::of(ui.theme());
        ui.set_static_carets(true);
        // For a host that has not taken Esc itself.
        let mut again = ui.events().iter().any(|e| matches!(e, Event::Escape)) && self.escape();
        let player = self.backend.player();
        self.drawn = (player.position_ms / 250, player.status);
        ui.fill(rect, 12.0, k.panel);
        ui.stroke(rect, 12.0, 1.0, k.tint(0.12));
        let mut actions = Vec::new();
        let close = self.header(ui, &k, rect, &noop, &mut actions);
        let body = Rect::new(rect.x + 1.0, rect.y + HEAD_H, rect.w - 2.0, (rect.h - HEAD_H - 1.0).max(0.0));
        let empty = self.list.items().is_empty();
        if empty && !self.options_open {
            self.empty(ui, &k, body, &noop, &mut actions);
        } else {
            let list_w = if empty {
                0.0
            } else if rect.w < 640.0 {
                156.0
            } else if rect.w < 780.0 {
                200.0
            } else {
                240.0
            };
            if !empty {
                self.column(ui, &k, Rect::new(body.x, body.y, list_w, body.h), &noop, &mut actions);
            }
            let right = Rect::new(body.x + list_w, body.y, body.w - list_w, body.h);
            if self.options_open {
                self.options(ui, &k, right, &noop, &mut actions);
            } else if let Some(rec) = self.selected() {
                again |= self.detail(ui, &k, &rec, right, &noop, &mut actions);
            }
        }
        if self.menu.is_some() {
            self.paint_menu(ui, &k, window, &noop, &mut actions);
        }
        again |= !actions.is_empty();
        for action in actions {
            self.apply(action);
        }
        Painted { close, again }
    }

    fn header<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, rect: Rect, noop: &A, actions: &mut Vec<Do>) -> bool {
        let head = Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, HEAD_H - 1.0);
        ui.clip(head, 11.0, |ui| ui.fill(head, 0.0, k.header));
        ui.fill(Rect::new(rect.x, rect.y + HEAD_H - 1.0, rect.w, 1.0), 0.0, k.tint(0.1));
        let mid = rect.y + HEAD_H / 2.0;
        icon(ui, Mark::Record, Point::new(rect.x + 26.0, mid), 18.0, k.indigo_soft);
        let title = tr("Recordings");
        let st = style(14.0, 700);
        let tw = ui.measure(title, &st).x.ceil() + 2.0;
        put(ui, title, Rect::new(rect.x + 44.0, mid - 10.0, tw, 20.0), st, k.ink1);
        let count = self.list.items().len().to_string();
        let mono = echo_ui::TextStyle { size: 11.0, weight: 400, mono: true };
        let cw = ui.measure(&count, &mono).x.ceil() + 18.0;
        let chip = Rect::new(rect.x + 44.0 + tw + 8.0, mid - 11.0, cw, 22.0);
        ui.fill(chip, 11.0, k.tint(0.05));
        ui.stroke(chip, 11.0, 1.0, k.tint(0.1));
        aligned(ui, &count, chip, mono, k.ink4, TextAlign::Center);
        let gear = Rect::new(rect.right() - 76.0, mid - 14.0, 28.0, 28.0);
        let id = ui.make_id("recording-options");
        let mut spec = Spec::clickable(Role::Button, tr("Recording options"), noop.clone());
        spec.selected = self.options_open;
        spec.tooltip = Some(tr("Recording options").to_string());
        let r = ui.widget(id, gear, spec);
        if self.options_open {
            ui.fill(gear, 8.0, k.accent.with_alpha(0.15));
            ui.stroke(gear, 8.0, 1.0, k.accent.with_alpha(0.4));
        } else if r.hovered {
            ui.fill(gear, 8.0, k.surface2);
        }
        let color = if self.options_open {
            k.indigo_soft
        } else if r.hovered {
            k.ink1
        } else {
            k.ink4
        };
        icon(ui, Mark::Gear, gear.center(), 15.0, color);
        ring(ui, &r, 8.0);
        if r.clicked {
            actions.push(Do::Options);
        }
        let x = Rect::new(rect.right() - 42.0, mid - 14.0, 28.0, 28.0);
        icon_button(ui, k, x, Icon::Cross, tr("Close recordings"), false, noop)
    }

    /// Recordings as tiles. The column is one tab stop; arrows move the selection.
    fn column<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, area: Rect, noop: &A, actions: &mut Vec<Do>) {
        ui.clip(area, 0.0, |ui| {
            ui.fill(Rect::new(area.x, area.y - 12.0, area.w + 12.0, area.h + 12.0), 11.0, k.nav);
        });
        ui.fill(Rect::new(area.right() - 1.0, area.y, 1.0, area.h), 0.0, k.line);
        let view = Rect::new(area.x + 8.0, area.y + 8.0, area.w - 16.0, (area.h - 16.0).max(0.0));
        let n = self.list.items().len();
        let content = n as f32 * TILE_STEP - (TILE_STEP - TILE_H);
        let id = ui.make_id("recordings");
        self.list_scroll.set_extent(content, view.h);
        let selected = self.list.selected_index().unwrap_or(0);
        for e in ui.events() {
            let Event::Key { id: Some(target), key } = e else { continue };
            if *target != id || n == 0 {
                continue;
            }
            let to = match key.key {
                Key::Up => selected.saturating_sub(1),
                Key::Down => (selected + 1).min(n - 1),
                Key::Home => 0,
                Key::End => n - 1,
                _ => continue,
            };
            actions.push(Do::Select(to));
        }
        ui.scroll_events(id, view, &mut self.list_scroll, false);
        if std::mem::take(&mut self.reveal) {
            let top = selected as f32 * TILE_STEP;
            let offset = self.list_scroll.offset();
            if top < offset {
                self.list_scroll.scroll_to(top);
            } else if top + TILE_H > offset + view.h {
                self.list_scroll.scroll_to(top + TILE_H - view.h);
            }
        }
        let mut spec: Spec<A> = Spec::focusable(Role::List, tr("Recordings"));
        spec.scroll = true;
        let list = ui.widget(id, view, spec);
        let offset = self.list_scroll.offset();
        let items = self.list.items();
        ui.clip(view, 0.0, |ui| {
            let first = (offset / TILE_STEP) as usize;
            for (i, rec) in items.iter().enumerate().skip(first) {
                let tile = Rect::new(view.x, view.y - offset + i as f32 * TILE_STEP, view.w, TILE_H);
                if tile.y > view.bottom() {
                    break;
                }
                let on = i == selected;
                let title = RecordingsPage::title_of(rec);
                let tile_id = ui.make_id(&rec.id);
                let mut spec = Spec::clickable(Role::ListItem, title, noop.clone());
                spec.focusable = false;
                spec.focus_as = Some(id);
                spec.selected = on;
                let r = ui.widget(tile_id, tile, spec);
                if on {
                    ui.fill(tile, 10.0, k.accent.with_alpha(0.15));
                    ui.stroke(tile, 10.0, 1.0, k.accent.with_alpha(0.4));
                    ui.fill(Rect::new(tile.x, tile.y + 17.0, 3.0, 16.0), 1.5, k.accent);
                } else if r.hovered {
                    ui.fill(tile, 10.0, k.tint(0.05));
                }
                let state = state_of(k, rec);
                let room = if state.is_some() { 30.0 } else { 18.0 };
                let color = if on || r.hovered { k.ink1 } else { k.ink2 };
                let label = Rect::new(tile.x + 12.0, tile.y + 7.0, tile.w - room, 18.0);
                put(ui, title, label, style(13.0, 500), color);
                let sub = format!("{} · {}", rec.date, core::duration_text(rec.duration_ms));
                let below = Rect::new(tile.x + 12.0, tile.y + 28.0, tile.w - 18.0, 14.0);
                put(ui, &sub, below, style_of(11.0), k.ink4);
                if let Some((_, dot)) = state {
                    ui.fill(Rect::new(tile.right() - 14.0, tile.y + 13.0, 7.0, 7.0), 3.5, dot);
                }
                if on && list.focus_visible {
                    let focus = ui.theme().focus_ring;
                    ui.stroke(tile, 10.0, 2.0, focus);
                }
                if r.clicked {
                    actions.push(Do::Select(i));
                }
            }
        });
        ui.scroll_thumb(id, view, &self.list_scroll);
    }

    fn empty<A: Clone>(&mut self, ui: &mut Ui<'_, A>, k: &Look, body: Rect, noop: &A, actions: &mut Vec<Do>) {
        let w = (body.w - 32.0).min(420.0);
        let x = body.center().x - w / 2.0;
        let hint = wrap_lines(
            ui,
            tr("Record a call from the bar, or bring recordings from the old Echo."),
            w,
            &style_of(12.0),
        );
        let status = wrap_lines(ui, &self.import_status, w, &style_of(11.5));
        let h = 48.0 + 14.0 + 20.0 + 6.0 + hint.len() as f32 * 17.0 + 14.0 + 32.0 + status.len() as f32 * 16.0;
        let mut y = body.y + ((body.h - h) / 2.0).max(8.0);
        let tile = Rect::new(body.center().x - 24.0, y, 48.0, 48.0);
        ui.fill(tile, 14.0, speaker_color(k, "mic").with_alpha(0.14));
        icon(ui, Mark::Record, tile.center(), 24.0, speaker_color(k, "mic"));
        y += 62.0;
        let title = Rect::new(x, y, w, 20.0);
        aligned(ui, tr("No recordings yet"), title, style(15.0, 600), k.ink1, TextAlign::Center);
        y += 26.0;
        for line in &hint {
            aligned(ui, line, Rect::new(x, y, w, 17.0), style_of(12.0), k.ink4, TextAlign::Center);
            y += 17.0;
        }
        y += 14.0;
        let name = tr("Import old Echo recordings");
        let bw = (ui.measure(name, &style(12.0, 500)).x.ceil() + 28.0).min(w);
        ui.disabled(self.importing, |ui| {
            if button_a11y(ui, k, Rect::new(body.center().x - bw / 2.0, y, bw, 32.0), name, name, noop) {
                actions.push(Do::ImportOld);
            }
        });
        y += 40.0;
        for line in &status {
            aligned(ui, line, Rect::new(x, y, w, 16.0), style_of(11.5), k.ink4, TextAlign::Center);
            y += 16.0;
        }
    }
}
