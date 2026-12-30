//! The history panel on the left, as in the old Echo: chats and recordings over a dimmed chat.

use super::style::{self, hex, mono, text, Palette};
use super::view::{ChatData, ChatView, Msg};
use echo_core::{
    chat::{timestamp_key, window::history_group, ChatSessionHeader},
    i18n::tr,
    textbox::TextBox,
};
use echo_ui::{Color, Point, Rect, Role, Spec, Ui};

pub const WIDTH: f32 = 270.0;
const ROW: f32 = 34.0;
const STEP: f32 = 37.0;
const LABEL: f32 = 26.0;

/// What the panel reports back after painting.
#[derive(Default)]
pub struct Outcome {
    /// The search words changed: the window looks the chats up.
    pub search: Option<String>,
    /// Enter in the rename field: the chat and its new name.
    pub renamed: Option<(String, String)>,
}

impl ChatView {
    pub(super) fn paint_history(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>, bounds: Rect) -> Outcome {
        let p = Palette::of(ui.theme());
        let mut out = Outcome::default();
        let panel = Rect::new(0.0, 0.0, WIDTH.min(bounds.w), bounds.h);
        let outside = ui.make_id("history-outside");
        let spec = Spec { focusable: false, ..Spec::clickable(Role::Pane, "", Msg::ToggleHistory) };
        ui.widget(outside, bounds, spec);
        // The old backdrop: `backdrop-blur-sm` (4 px) under 60 % of black.
        ui.blur_behind(bounds, 4.0);
        ui.fill(bounds, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.6));
        ui.block(panel, "history-panel");
        ui.fill(panel, 0.0, p.over(0x0a0a0a, 0.95));
        ui.fill(Rect::new(panel.right() - 1.0, 0.0, 1.0, bounds.h), 0.0, p.tint(0.1));
        let (x, w) = (14.0, panel.w - 28.0);

        let blue = hex(0x60a5fa);
        ui.arc(Point::new(x + 8.0, 24.0), 7.0, 0.0, 360.0, 1.5, blue);
        ui.line(Point::new(x + 8.0, 20.0), Point::new(x + 8.0, 24.0), 1.5, blue);
        ui.line(Point::new(x + 8.0, 24.0), Point::new(x + 11.0, 25.5), 1.5, blue);
        style::label(ui, tr("Chat history"), Rect::new(x + 24.0, 15.0, w - 56.0, 18.0), text(12.0, 700), p.ink1);
        let close = Rect::new(panel.right() - 38.0, 12.0, 24.0, 24.0);
        style::icon(ui, "history-close", close, '\u{E8BB}', 10.0, tr("Close"), Msg::ToggleHistory);
        ui.fill(Rect::new(x, 45.0, w, 1.0), 0.0, p.tint(0.1));

        let tabs = Rect::new(x, 57.0, w, 36.0);
        ui.fill(tabs, 12.0, p.tint(0.04));
        let tw = (w - 12.0) / 2.0;
        for (i, (recordings, name)) in [(false, tr("Chats")), (true, tr("Recordings"))].into_iter().enumerate() {
            let r = Rect::new(x + 4.0 + i as f32 * (tw + 4.0), 61.0, tw, 28.0);
            let active = self.history_recordings == recordings;
            let hit = style::hit(ui, name, r, name, Msg::HistoryTab(recordings));
            if active || hit.hovered {
                ui.fill(r, 8.0, p.tint(if active { 0.15 } else { 0.06 }));
            }
            style::centered(ui, name, r, text(12.0, 600), if active { p.ink1 } else { p.ink4 });
            style::focus_ring(ui, &hit, 8.0);
        }

        let new = Rect::new(x, 105.0, w, 36.0);
        let hit = style::hit(ui, "history-new", new, tr("New chat"), Msg::NewChat);
        ui.fill(new, 12.0, hex(if hit.hovered { 0x3b82f6 } else { 0x2563eb }));
        style::glyph(ui, '\u{E710}', Point::new(new.x + 20.0, new.center().y), 12.0, hex(0xffffff));
        let label = Rect::new(new.x + 36.0, new.y, 140.0, new.h);
        style::label(ui, tr("New chat"), label, text(12.0, 600), hex(0xffffff));
        let kbd = Rect::new(new.right() - 56.0, new.y + 9.0, 44.0, 19.0);
        ui.fill(kbd, 4.0, Color::rgba(1.0, 1.0, 1.0, 0.2));
        style::centered(ui, "Ctrl+N", kbd, mono(10.0, 600), hex(0xffffff));
        style::focus_ring(ui, &hit, 12.0);

        if self.history_recordings {
            let list = Rect::new(0.0, 151.0, panel.w, (bounds.h - 159.0).max(0.0));
            self.paint_recordings(ui, list);
            return out;
        }
        let search = Rect::new(x, 149.0, w, 32.0);
        ui.fill(search, 12.0, p.tint(0.04));
        ui.stroke(search, 12.0, 1.0, p.tint(0.1));
        ui.text_field_at(search, tr("Search chats"), &mut self.history_search, tr("Search chats"));
        let query = self.history_search.text().trim().to_owned();
        if query != self.history_found.as_ref().map_or("", |f| f.0.as_str()) {
            out.search = Some(query.clone());
        }
        let list = Rect::new(0.0, 189.0, panel.w, (bounds.h - 189.0 - 46.0).max(0.0));
        self.paint_export(ui, Rect::new(x, bounds.h - 40.0, w, 32.0));
        let found = self.history_found.as_ref().filter(|_| !query.is_empty());
        let mut rows: Vec<(_, &ChatSessionHeader)> = data
            .headers
            .iter()
            .filter(|h| found.is_none_or(|f| f.1.contains(&h.id)))
            .map(|h| {
                let at = timestamp_key(&h.updated_at).unwrap_or(0);
                (history_group(h.favorite, at, data.now, data.zone_secs), h)
            })
            .collect();
        rows.sort_by_key(|r| r.0);
        if rows.is_empty() && !query.is_empty() {
            let r = Rect::new(x, list.y + 16.0, w, 18.0);
            style::centered(ui, tr("No chats found"), r, text(12.0, 400), p.ink4);
        }
        let groups = rows.windows(2).filter(|w| w[0].0 != w[1].0).count() + usize::from(!rows.is_empty());
        let content = rows.len() as f32 * STEP + groups as f32 * (LABEL + 12.0);
        self.history_scroll = self.history_scroll.min((content - list.h).max(0.0));
        let scroll = self.history_scroll;
        ui.clip(list, 0.0, |ui| {
            let mut y = list.y - scroll;
            let mut group = None;
            for (g, header) in rows {
                if group != Some(g) {
                    if group.is_some() {
                        y += 12.0;
                    }
                    group = Some(g);
                    let r = Rect::new(x + 8.0, y, w - 16.0, 20.0);
                    style::label(ui, &tr(g.title()).to_uppercase(), r, text(10.0, 700), p.ink4);
                    y += LABEL;
                }
                let row = Rect::new(x, y, w, ROW);
                y += STEP;
                ui.with_id(&header.id, |ui| self.history_row(ui, data, header, row, &mut out));
            }
        });
        out
    }

    fn history_row(
        &mut self,
        ui: &mut Ui<'_, Msg>,
        data: &ChatData<'_>,
        header: &ChatSessionHeader,
        row: Rect,
        out: &mut Outcome,
    ) {
        let p = Palette::of(ui.theme());
        if let Some((_, field)) = self.rename.as_mut().filter(|r| r.0 == header.id) {
            ui.fill(row, 12.0, p.tint(0.05));
            ui.stroke(row, 12.0, 1.0, hex(0x3b82f6).with_alpha(0.4));
            let input = Rect::new(row.x + 6.0, row.y + 3.0, row.w - 66.0, row.h - 6.0);
            let r = ui.text_field_at(input, tr("Chat name"), field, "");
            if let Some(id) = r.response.id {
                ui.request_focus(id);
            }
            if r.submitted {
                out.renamed = Some((header.id.clone(), field.text().to_owned()));
            }
            let save = Rect::new(row.right() - 56.0, row.y + 5.0, 24.0, 24.0);
            style::icon(ui, "rename-save", save, '\u{E73E}', 12.0, tr("Save name"), Msg::RenameSave);
            let cancel = Rect::new(row.right() - 30.0, row.y + 5.0, 24.0, 24.0);
            style::icon(ui, "rename-cancel", cancel, '\u{E8BB}', 10.0, tr("Cancel rename"), Msg::RenameCancel);
            return;
        }
        let title = if header.title.is_empty() { tr("New chat") } else { header.title.as_str() };
        let selected = header.id == data.current;
        let id = ui.make_id("open");
        let mut spec = Spec::clickable(Role::ListItem, title, Msg::Select(header.id.clone()));
        spec.selected = selected;
        let r = ui.widget(id, row, spec);
        let armed = self.confirm_delete.as_deref() == Some(header.id.as_str());
        let over = ui.interaction().hovered();
        let hot = r.hovered
            || armed
            || over.is_some_and(|h| h == ui.peek_id("star") || h == ui.peek_id("delete") || h == ui.peek_id("rename"));
        if selected {
            ui.fill(row, 12.0, hex(0x2563eb).with_alpha(0.25));
            ui.stroke(row, 12.0, 1.0, hex(0x3b82f6).with_alpha(0.4));
        } else {
            ui.fill(row, 12.0, p.tint(if hot { 0.06 } else { 0.02 }));
        }
        let icon = Point::new(row.x + 18.0, row.center().y);
        style::glyph(ui, '\u{E8BD}', icon, 13.0, if selected { hex(0x60a5fa) } else { p.ink4 });
        let tail = if hot { 90.0 } else { 36.0 };
        let label = Rect::new(row.x + 34.0, row.y, row.w - 34.0 - tail, row.h);
        let weight = if selected { 700 } else { 400 };
        style::label(ui, title, label, text(12.0, weight), if selected { p.ink1 } else { p.ink3 });
        style::focus_ring(ui, &r, 12.0);
        let at = |i: f32| Rect::new(row.right() - 32.0 - i * 27.0, row.y + 4.0, 26.0, 26.0);
        let (star, name) = if header.favorite {
            ('\u{E735}', tr("Remove from favorites"))
        } else {
            ('\u{E734}', tr("Add to favorites"))
        };
        let favorite = Msg::Favorite(header.id.clone(), !header.favorite);
        style::icon(ui, "star", at(0.0), star, 13.0, name, favorite);
        if !hot {
            return;
        }
        let rename = Msg::Rename(header.id.clone(), header.title.clone());
        style::icon(ui, "rename", at(1.0), '\u{E70F}', 13.0, tr("Rename chat"), rename);
        if armed {
            ui.fill(at(2.0), 8.0, ui.theme().danger_bg);
        }
        let name = if armed { tr("Press again to delete") } else { tr("Delete") };
        style::icon(ui, "delete", at(2.0), '\u{E74D}', 13.0, name, Msg::Delete(header.id.clone()));
    }

    /// The whole open chat as a Word document, like `/export all`.
    fn paint_export(&self, ui: &mut Ui<'_, Msg>, rect: Rect) {
        let p = Palette::of(ui.theme());
        ui.fill(Rect::new(rect.x, rect.y - 5.0, rect.w, 1.0), 0.0, p.tint(0.08));
        let name = tr("Export chat to DOCX");
        let r = style::hit(ui, "export", rect, name, Msg::Export);
        if r.hovered {
            ui.fill(rect, 10.0, p.tint(0.06));
        }
        style::glyph(ui, '\u{E74E}', Point::new(rect.x + 16.0, rect.center().y), 13.0, p.ink4);
        let inner = Rect::new(rect.x + 32.0, rect.y, rect.w - 36.0, rect.h);
        style::label(ui, name, inner, text(12.0, 500), p.ink3);
        style::focus_ring(ui, &r, 10.0);
    }

    fn paint_recordings(&mut self, ui: &mut Ui<'_, Msg>, list: Rect) {
        let p = Palette::of(ui.theme());
        let (x, w) = (14.0, list.w - 28.0);
        if self.recordings.is_empty() {
            let r = Rect::new(x, list.y + 24.0, w, 18.0);
            style::centered(ui, tr("No recordings yet"), r, text(12.0, 400), p.ink4);
        }
        let step = 47.0;
        self.history_scroll = self.history_scroll.min((self.recordings.len() as f32 * step - list.h).max(0.0));
        let (scroll, rows) = (self.history_scroll, &self.recordings);
        ui.clip(list, 0.0, |ui| {
            for (i, (id, title, detail)) in rows.iter().enumerate() {
                let row = Rect::new(x, list.y - scroll + i as f32 * step, w, 43.0);
                let r = style::hit(ui, &format!("recording-{i}"), row, title, Msg::OpenRecordings(id.clone()));
                ui.fill(row, 12.0, p.tint(if r.hovered { 0.06 } else { 0.02 }));
                style::glyph(ui, '\u{E720}', Point::new(row.x + 18.0, row.center().y), 13.0, p.ink4);
                style::label(ui, title, Rect::new(row.x + 34.0, row.y + 5.0, w - 44.0, 18.0), text(12.0, 500), p.ink2);
                style::label(
                    ui,
                    detail,
                    Rect::new(row.x + 34.0, row.y + 23.0, w - 44.0, 15.0),
                    text(10.0, 400),
                    p.ink4,
                );
                style::focus_ring(ui, &r, 12.0);
            }
        });
    }
}

/// `(id, title, date and length)` of the dictaphone recordings, newest first.
pub fn recordings(dir: &std::path::Path) -> Vec<(String, String, String)> {
    let Ok(entries) = std::fs::read_dir(dir.join("recordings")) else { return Vec::new() };
    let mut list: Vec<(String, (String, String, String))> = entries
        .flatten()
        .filter_map(|e| {
            let json = std::fs::read_to_string(e.path().join("meta.json")).ok()?;
            let value = serde_json::from_str::<serde_json::Value>(&json).ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), value))
        })
        .map(|(folder, v)| {
            let field = |key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or_default().to_owned();
            let started = field("started_at");
            let secs = v.get("duration_ms").and_then(serde_json::Value::as_i64).unwrap_or(0) / 1000;
            let day = started.get(..10).unwrap_or_default();
            let detail = format!("{day} \u{b7} {}:{:02}", secs / 60, secs % 60);
            let id = Some(field("id")).filter(|id| !id.is_empty()).unwrap_or(folder);
            let title = Some(field("title")).filter(|t| !t.is_empty()).unwrap_or_else(|| id.clone());
            (started, (id, title, detail))
        })
        .collect();
    list.sort_by(|a, b| b.0.cmp(&a.0));
    list.into_iter().map(|(_, row)| row).collect()
}

/// A rename field holding the current name.
pub fn rename_field(title: &str) -> TextBox {
    let mut field = TextBox::new();
    field.insert(title);
    field
}
