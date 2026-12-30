//! Clipboard history and the shelf on the "General" page.

use echo_core::{
    i18n::tr,
    settings_form::{self as form, Id},
};
use echo_ui::{Point, Rect, Ui};

use super::super::settings_look::{button, style, toggle_switch, Look};
use super::sections::{draw_group, draw_segmented, segmented_width, RowSpec};
use super::{ConfirmKind, SettingsPage};

impl SettingsPage {
    pub(super) fn draw_clipboard<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        band: Rect,
        y: &mut f32,
        noop: &A,
    ) {
        let on = self.settings.clipboard_history_enabled;
        let delete = tr("Delete…");
        let delete_w = (ui.measure(delete, &style(12.0, 500)).x.ceil() + 28.0).max(90.0);
        let error = self.hotkey_errors.get(&Id::ClipboardHotkey).cloned();
        let mut rows: Vec<(Id, RowSpec)> = Vec::new();
        for row in form::rows(&self.settings, &self.context) {
            let control = match row.id {
                Id::ClipboardHistory | Id::ShelfRemove => Point::new(34.0, 20.0),
                id @ (Id::ClipboardKeep | Id::ClipboardPill) => {
                    Point::new(segmented_width(ui, &form::choices(id, &self.settings, &self.context)), 32.0)
                }
                Id::ClipboardHotkey => Point::new(240.0, 32.0),
                Id::ClipboardClear => Point::new(delete_w, 30.0),
                _ => continue,
            };
            let mark = match row.id {
                Id::ClipboardHistory => "settings:general.clipboard_history",
                Id::ShelfRemove => "settings:general.shelf_remove",
                _ => "",
            };
            let spec = RowSpec::measure(ui, band.w, tr(row.label), tr(row.hint), control, false).feature(mark);
            rows.push((row.id, spec));
        }
        let extra = |id: Id| if id == Id::ClipboardHotkey && error.is_some() { 18.0 } else { 0.0 };
        let heights: Vec<f32> = rows.iter().map(|(id, r)| r.height + extra(*id)).collect();
        draw_group(ui, k, band, y, Some(tr("Clipboard and shelf")), &heights, |ui, i, area| {
            let (id, spec) = &rows[i];
            if *id == Id::ClipboardHotkey {
                return self.draw_hotkey_row(ui, k, *id, (spec, error.as_deref()), area, noop);
            }
            let c = spec.draw_text(ui, k, area);
            match id {
                Id::ClipboardHistory if toggle_switch(ui, k, c, &spec.title, on, noop) => {
                    self.change(|s| s.clipboard_history_enabled = !on);
                    if on {
                        self.confirm = Some(ConfirmKind::DeleteHistory);
                    }
                }
                Id::ShelfRemove => {
                    let on = self.settings.shelf_remove_after_drag;
                    if toggle_switch(ui, k, c, &spec.title, on, noop) {
                        self.change(|s| s.shelf_remove_after_drag = !on);
                    }
                }
                Id::ClipboardKeep | Id::ClipboardPill => {
                    let options = form::choices(*id, &self.settings, &self.context);
                    let now = form::value(*id, &self.settings);
                    if let Some(v) = draw_segmented(ui, k, c.right(), c.center().y, &options, &now, noop) {
                        self.change(|s| form::set_value(*id, s, &v));
                    }
                }
                Id::ClipboardClear if button(ui, k, c, delete, noop) => {
                    self.confirm = Some(ConfirmKind::DeleteHistory);
                }
                _ => {}
            }
        });
    }
}
