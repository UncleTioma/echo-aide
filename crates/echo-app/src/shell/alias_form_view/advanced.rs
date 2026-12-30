//! The optional fields: description, icon gallery and project binding.

use echo_core::{
    alias_form::{AliasForm, PRESET_ICONS},
    i18n::tr,
};
use echo_ui::{PopupRequest, Rect, Role, Spec, TextAlign, Ui};

use super::{
    alias_icons,
    style::{bar_button, draw_text, focus_ring, shrink, styled_field_at, styled_select_at, Palette},
    AliasEffect, AliasesPanel, SelectTarget,
};

impl AliasesPanel {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_advanced_fields<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        form: &mut AliasForm,
        x: f32,
        start_y: f32,
        w: f32,
        workflow_layout: bool,
        noop: &A,
    ) -> (f32, bool, Option<(SelectTarget, PopupRequest)>) {
        let mut y = start_y;
        let mut changed = false;
        let mode = form.mode;

        let desc_lbl_color = if workflow_layout { k.ink4 } else { k.ink2 };
        draw_text(ui, tr("Description"), Rect::new(x, y, w, 16.0), 11.5, 500, desc_lbl_color, TextAlign::Start);
        y += 18.0;
        changed |=
            styled_field_at(ui, k, mode, Rect::new(x, y, w, 32.0), tr("Description"), &mut form.description, "", false)
                .changed;
        y += 40.0;

        // The chat form's gallery has no caption.
        if workflow_layout {
            draw_text(ui, tr("Icon"), Rect::new(x, y, w, 16.0), 11.5, 500, k.ink4, TextAlign::Start);
            y += 18.0;
            let preview = Rect::new(x, y, 36.0, 36.0);
            ui.fill(preview, 8.0, k.input_bg);
            ui.stroke(shrink(preview, 0.5), 8.0, 1.0, k.input_line);
            self.draw_icon(ui, &form.icon, preview, 26.0, k.amber);
            let up_r = Rect::new(x + 44.0, y + 2.0, 136.0, 32.0);
            if bar_button(ui, "upload-icon", up_r, tr("Upload image"), k, noop) {
                self.browsing = true;
                self.effects.push(AliasEffect::BrowseImage);
                changed = true;
            }
            if !form.icon.is_empty() {
                let rm_r = Rect::new(up_r.right() + 8.0, y + 2.0, 86.0, 32.0);
                if bar_button(ui, "remove-icon", rm_r, tr("Remove"), k, noop) {
                    form.icon_error.clear();
                    form.set_icon("");
                    changed = true;
                }
            }
            y += 42.0;
        }
        let gap = 4.0;
        // Chat: `px-3 py-2` buttons wrapping; bar: the 13-column gallery.
        let (cols, btn_w, btn_h) = if workflow_layout {
            (13, (w - gap * 12.0) / 13.0, 28.0)
        } else {
            ((((w + gap) / (40.0 + gap)) as usize).max(1), 40.0, 32.0)
        };
        let total = 1 + PRESET_ICONS.len();
        for idx in 0..total {
            let (col, row) = (idx % cols, idx / cols);
            let cell = Rect::new(x + col as f32 * (btn_w + gap), y + row as f32 * (btn_h + gap), btn_w, btn_h);
            let (id, label) = if idx == 0 {
                ("", tr("Default icon"))
            } else {
                let p = PRESET_ICONS[idx - 1];
                (p.0, tr(p.1))
            };
            let active = form.icon == id;
            let wid = ui.make_id(&("preset-icon", idx));
            let mut spec = Spec::clickable(Role::Button, label, noop.clone());
            spec.selected = active;
            let resp = ui.widget(wid, cell, spec);
            if workflow_layout {
                if active {
                    ui.fill(cell, 6.0, k.accent_bg);
                    ui.stroke(shrink(cell, 0.5), 6.0, 1.0, k.bar_icon);
                } else {
                    ui.fill(cell, 6.0, if resp.hovered { k.btn_hover } else { k.btn_fill });
                }
                alias_icons::draw_preset(ui, id, cell, 15.0, if active || resp.hovered { k.ink1 } else { k.ink2 });
            } else {
                if active {
                    ui.fill(cell, 6.0, k.amber_alpha(0.15));
                } else if resp.hovered {
                    ui.fill(cell, 6.0, k.tint_alpha(0.05));
                }
                alias_icons::draw_preset(ui, id, cell, 15.0, if active { k.warn } else { k.ink2 });
            }
            focus_ring(ui, &resp, 6.0);
            if resp.clicked {
                form.icon_error.clear();
                form.set_icon(id);
                changed = true;
            }
        }
        y += total.div_ceil(cols) as f32 * (btn_h + gap) + 8.0;

        let proj_lbl = if workflow_layout { tr("Project") } else { tr("Project binding") };
        draw_text(ui, proj_lbl, Rect::new(x, y, w, 16.0), 11.5, 500, desc_lbl_color, TextAlign::Start);
        y += 18.0;
        let mut labels = vec![if workflow_layout { tr("No project").to_string() } else { tr("None").to_string() }];
        labels.extend(self.context.projects.iter().map(|p| p.name.clone()));
        let selected = if form.project_path.is_empty() {
            0
        } else {
            self.context.projects.iter().position(|p| p.path == form.project_path).map_or(0, |i| i + 1)
        };
        let state = self.selects.entry(SelectTarget::WorkflowProject).or_default();
        let sr = styled_select_at(ui, k, mode, Rect::new(x, y, w, 32.0), proj_lbl, &labels, selected, state, false);
        y += 38.0;
        (y - start_y, changed, sr.popup.map(|p| (SelectTarget::WorkflowProject, p)))
    }
}
