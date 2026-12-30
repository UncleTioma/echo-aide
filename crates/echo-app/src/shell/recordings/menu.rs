//! The "…" menu of a recording and the list of choices of the audio age. One tab stop: arrows
//! move, Enter picks.

use echo_core::{i18n::tr, recordings as core};
use echo_ui::{Event, Key, Point, Rect, Role, Spec, Ui};

use super::icons::{self, Icon};
use super::{Confirm, Do, Menu, RecordingsPage};
use crate::shell::settings_look::{put, style, style_of, Look};

struct Row {
    name: String,
    hint: &'static str,
    icon: Option<Icon>,
    danger: bool,
    enabled: bool,
    armed: bool,
    separated: bool,
    act: Do,
}

pub(super) fn keep_label(days: i32) -> String {
    if days == 0 {
        tr("never").to_string()
    } else {
        format!("{days} {}", tr("days"))
    }
}

impl RecordingsPage {
    fn rows(&self, menu: Menu) -> Vec<Row> {
        let plain = |name: String, act: Do| Row {
            name,
            hint: "",
            icon: None,
            danger: false,
            enabled: true,
            armed: false,
            separated: false,
            act,
        };
        match menu {
            Menu::KeepDays => core::KEEP_DAYS.iter().map(|&d| plain(keep_label(d), Do::KeepDays(d))).collect(),
            Menu::More => {
                let Some(rec) = self.selected() else { return Vec::new() };
                let armed = |c: Confirm| self.confirm == Some(c);
                let again = |c: Confirm, name: &'static str| {
                    tr(if armed(c) { "Press again to delete" } else { name }).to_string()
                };
                vec![
                    Row {
                        icon: Some(Icon::Refresh),
                        enabled: rec.has_audio && !rec.busy,
                        ..plain(tr("Transcribe again").into(), Do::Retranscribe)
                    },
                    Row { icon: Some(Icon::Folder), ..plain(tr("Open recordings folder").into(), Do::OpenFolder) },
                    Row {
                        icon: Some(Icon::Trash),
                        hint: "Transcript will stay",
                        enabled: rec.has_audio && !rec.busy,
                        armed: armed(Confirm::DeleteAudio),
                        separated: true,
                        ..plain(again(Confirm::DeleteAudio, "Delete audio"), Do::DeleteAudio)
                    },
                    Row {
                        icon: Some(Icon::Trash),
                        danger: true,
                        enabled: !rec.busy,
                        armed: armed(Confirm::Delete),
                        ..plain(again(Confirm::Delete, "Delete recording"), Do::Delete)
                    },
                ]
            }
        }
    }

    pub(super) fn paint_menu<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        window: Rect,
        noop: &A,
        actions: &mut Vec<Do>,
    ) {
        let Some(menu) = self.menu else { return };
        let rows = self.rows(menu);
        let st = style(12.5, 500);
        let height = |r: &Row| if r.hint.is_empty() { 32.0 } else { 44.0 };
        let mut w = 150.0f32;
        for r in &rows {
            let text = ui.measure(&r.name, &st).x.max(ui.measure(tr(r.hint), &style_of(11.0)).x);
            w = w.max(text.ceil() + if r.icon.is_some() { 56.0 } else { 36.0 });
        }
        let h = rows.iter().map(|r| height(r) + if r.separated { 9.0 } else { 0.0 }).sum::<f32>() + 8.0;
        let x = (self.anchor.right() - w).max(window.x + 4.0);
        let below = self.anchor.bottom() + 4.0;
        let y = if below + h > window.bottom() - 4.0 { (self.anchor.y - 4.0 - h).max(window.y + 4.0) } else { below };
        let panel = Rect::new(x, y, w, h);

        let name = tr("Actions");
        let scrim = ui.make_id("recording-menu-outside");
        ui.modal(window, name);
        let mut outside = Spec::clickable(Role::Pane, name, noop.clone());
        outside.focusable = false;
        outside.opaque = true;
        if ui.widget(scrim, window, outside).clicked {
            actions.push(Do::Menu(None));
        }
        let id = ui.make_id("recording-menu");
        let cursor = ui.make_id("recording-menu-cursor");
        ui.block(panel, name);
        let mut holder: Spec<A> = Spec::clickable(Role::Menu, name, noop.clone());
        holder.cursor = echo_ui::Cursor::Arrow;
        let held = ui.widget(id, panel, holder);
        ui.request_focus(id);
        let shadow = ui.theme().shadow_popup;
        ui.shadow(panel, 10.0, &shadow);
        let solid = ui.theme().popup_solid;
        ui.fill(panel, 10.0, solid.with_alpha(1.0));
        ui.stroke(panel, 10.0, 1.0, k.line2);

        let enabled: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].enabled).collect();
        for e in ui.events() {
            let Event::Key { id: Some(t), key } = e else { continue };
            if *t != id || enabled.is_empty() {
                continue;
            }
            let at = enabled.iter().position(|&i| Some(i) == self.menu_row);
            let next = match key.key {
                Key::Down => at.map_or(0, |a| (a + 1) % enabled.len()),
                Key::Up => at.map_or(enabled.len() - 1, |a| (a + enabled.len() - 1) % enabled.len()),
                _ => continue,
            };
            self.menu_row = Some(enabled[next]);
        }
        if held.clicked
            && ui.events().iter().any(|e| matches!(e, Event::Click { id: c, keyboard: true, .. } if *c == id))
        {
            if let Some(row) = self.menu_row.and_then(|i| rows.get(i)).filter(|r| r.enabled) {
                actions.push(row.act.clone());
            }
        }
        let mut y = panel.y + 4.0;
        for (i, row) in rows.iter().enumerate() {
            if row.separated {
                ui.fill(Rect::new(panel.x + 10.0, y + 4.0, panel.w - 20.0, 1.0), 0.0, k.line2);
                y += 9.0;
            }
            let rect = Rect::new(panel.x + 4.0, y, panel.w - 8.0, height(row));
            y += rect.h;
            ui.disabled(!row.enabled, |ui| {
                let item = ui.child_id(cursor, &i);
                let mut spec = Spec::clickable(Role::MenuItem, row.name.as_str(), noop.clone());
                spec.focusable = false;
                spec.focus_as = Some(id);
                let r = ui.widget(item, rect, spec);
                let hot = r.enabled && (r.hovered || (self.menu_row == Some(i) && held.focus_visible));
                if row.armed {
                    ui.fill(rect, 7.0, k.danger.with_alpha(0.18));
                } else if hot {
                    ui.fill(rect, 7.0, k.tint(0.08));
                }
                let ink = if !r.enabled {
                    k.ink5
                } else if row.danger || row.armed {
                    k.danger
                } else {
                    k.ink1
                };
                let mut x = rect.x + 10.0;
                if let Some(what) = row.icon {
                    icons::draw(ui, what, Point::new(x + 7.0, rect.y + 16.0), 13.0, ink);
                    x += 24.0;
                }
                put(ui, &row.name, Rect::new(x, rect.y + 8.0, rect.right() - x - 6.0, 16.0), st, ink);
                if !row.hint.is_empty() {
                    let below = Rect::new(x, rect.y + 25.0, rect.right() - x - 6.0, 14.0);
                    put(ui, tr(row.hint), below, style_of(11.0), k.ink5);
                }
                if r.clicked {
                    actions.push(row.act.clone());
                }
            });
        }
    }
}
