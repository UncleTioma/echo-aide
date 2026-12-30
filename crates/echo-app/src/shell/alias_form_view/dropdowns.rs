//! Inline autocomplete dropdowns (apps/commands) and modal select popups.

use echo_core::{
    alias_form::{step_type_option_label, AliasForm, FormMode, STEP_SELECT_TYPES, SYS_ACTION_PRESETS},
    i18n::tr,
    textbox::TextBox,
};
use echo_ui::{place_popup, Button, Color, Insets, Point, PopupRequest, Rect, Role, Side, Spec, TextAlign, Ui};

use super::{
    alias_icons,
    style::{draw_mono, draw_text, focus_ring, shrink, Palette},
    AliasesPanel, SelectTarget,
};

impl AliasesPanel {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_inline_dropdown<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        x: f32,
        y: f32,
        w: f32,
        header: String,
        stacked_desc: bool,
        icon_name: &str,
        items: &[(String, String, String)],
        noop: &A,
    ) -> (f32, Option<String>) {
        let header_h = 22.0;
        let row_h = if stacked_desc { 34.0 } else { 28.0 };
        let body_h = ((items.len().max(1) as f32) * row_h + 6.0).min(144.0);
        let h = header_h + body_h;
        let box_r = Rect::new(x, y, w, h);
        ui.fill(box_r, 8.0, k.surface1);
        ui.stroke(shrink(box_r, 0.5), 8.0, 1.0, k.line2);

        draw_text(
            ui,
            &header.to_uppercase(),
            Rect::new(x + 8.0, y + 2.0, w - 16.0, header_h - 3.0),
            10.0,
            600,
            k.ink4,
            TextAlign::Start,
        );
        ui.fill(Rect::new(x + 1.0, y + header_h - 1.0, w - 2.0, 1.0), 0.0, k.line1);

        let list_r = Rect::new(x, y + header_h, w, body_h);
        let mut picked = None;
        if let Some((_, scroll)) = &mut self.dropdown {
            scroll.set_extent(items.len() as f32 * row_h, body_h - 6.0);
            let id = ui.make_id("inline-drop");
            ui.scroll_events(id, list_r, scroll, false);
            ui.widget(id, list_r, Spec { scroll: true, ..Spec::new(Role::List, tr("Options")) });
            let off = scroll.offset();
            let hover_fill = k.amber_alpha(0.18);
            ui.clip(list_r.deflate(Insets::all(3.0)), 0.0, |ui| {
                for (i, (left, right, value)) in items.iter().enumerate() {
                    let row = Rect::new(x + 4.0, list_r.y + 3.0 + i as f32 * row_h - off, w - 12.0, row_h - 2.0);
                    if row.bottom() < list_r.y || row.y > list_r.bottom() {
                        continue;
                    }
                    let wid = ui.make_id(&("drop-row", i));
                    let resp = ui.widget(wid, row, Spec::clickable(Role::ListItem, left, noop.clone()));
                    if resp.hovered {
                        ui.fill(row, 6.0, hover_fill);
                    }
                    focus_ring(ui, &resp, 6.0);
                    let ic_r = Rect::new(row.x + 6.0, row.y + 5.0, 14.0, 14.0);
                    alias_icons::draw_preset(ui, icon_name, ic_r, 12.0, k.warn);
                    if stacked_desc {
                        let name_color = if resp.hovered { k.amber_text } else { k.ink2 };
                        draw_mono(
                            ui,
                            left,
                            Rect::new(row.x + 24.0, row.y + 2.0, row.w - 30.0, 15.0),
                            11.5,
                            500,
                            name_color,
                            TextAlign::Start,
                        );
                        if !right.is_empty() {
                            draw_text(
                                ui,
                                right,
                                Rect::new(row.x + 24.0, row.y + 17.0, row.w - 30.0, 13.0),
                                10.0,
                                400,
                                k.ink4,
                                TextAlign::Start,
                            );
                        }
                    } else {
                        let name_color =
                            if resp.hovered { Color::rgba(k.ink1.r, k.ink1.g, k.ink1.b, 1.0) } else { k.ink2 };
                        let slug_color = if resp.hovered { k.amber_text } else { k.ink5 };
                        let right_w = (row.w * 0.36).max(56.0);
                        draw_text(
                            ui,
                            left,
                            Rect::new(row.x + 24.0, row.y, (row.w - 28.0 - right_w).max(40.0), row.h),
                            11.5,
                            500,
                            name_color,
                            TextAlign::Start,
                        );
                        draw_mono(
                            ui,
                            right,
                            Rect::new(row.right() - right_w - 6.0, row.y, right_w, row.h),
                            10.0,
                            400,
                            slug_color,
                            TextAlign::End,
                        );
                    }
                    if resp.clicked {
                        picked = Some(value.clone());
                    }
                }
            });
        }
        (h, picked)
    }

    pub(super) fn paint_select_popup<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        bounds: Rect,
        target: SelectTarget,
        request: PopupRequest,
        form: &mut AliasForm,
        changed: &mut bool,
    ) {
        let size = Point::new(request.size.x.min(bounds.w - 16.0), request.size.y.min(bounds.h - 16.0));
        let rect = place_popup(request.anchor, size, bounds, Side::Below, 4.0);
        let outside = ui.input().pressed(Button::Left) && ui.input().pointer.is_some_and(|p| !rect.contains(p));
        let Some(state) = self.selects.get_mut(&target) else { return };
        let workflow_layout = form.mode == FormMode::Workflow;
        let ide_options = self.context.ide_options();
        let (labels, selected): (Vec<String>, usize) = match target {
            SelectTarget::WorkflowProject => {
                let mut v = vec![if workflow_layout { tr("No project").to_string() } else { tr("None").to_string() }];
                v.extend(self.context.projects.iter().map(|p| p.name.clone()));
                let cur = self.context.projects.iter().position(|p| p.path == form.project_path).map_or(0, |i| i + 1);
                (v, cur)
            }
            SelectTarget::StepKind(i) => {
                let v = STEP_SELECT_TYPES.iter().map(|t| step_type_option_label(t).to_string()).collect();
                let cur =
                    form.steps.get(i).and_then(|s| STEP_SELECT_TYPES.iter().position(|t| *t == s.kind)).unwrap_or(0);
                (v, cur)
            }
            SelectTarget::SysAction(i) => {
                let v = SYS_ACTION_PRESETS.iter().map(|(_, l)| tr(l).to_string()).collect();
                let cur = form
                    .steps
                    .get(i)
                    .and_then(|s| SYS_ACTION_PRESETS.iter().position(|(id, _)| *id == s.target.text()))
                    .unwrap_or(0);
                (v, cur)
            }
            SelectTarget::StepProject(i) => {
                let mut v = vec![tr("-- Select a project from list --").to_string()];
                v.extend(self.context.projects.iter().map(|p| format!("{} ({})", p.name, p.path)));
                let cur = form
                    .steps
                    .get(i)
                    .and_then(|s| self.context.projects.iter().position(|p| p.path == s.target.text()))
                    .map_or(0, |p| p + 1);
                (v, cur)
            }
            SelectTarget::StepIde(i) => {
                let v = ide_options.iter().map(|(_, n)| n.clone()).collect();
                let cur = form
                    .steps
                    .get(i)
                    .and_then(|s| ide_options.iter().position(|(slug, _)| slug.eq_ignore_ascii_case(s.args.text())))
                    .unwrap_or(0);
                (v, cur)
            }
        };
        ui.modal(bounds, "alias-select-backdrop");
        ui.push_id(&target);
        let chosen = ui.select_popup(rect, &labels, selected, state);
        ui.pop_id();
        if outside {
            state.close();
            *changed = true;
        }
        if let Some(idx) = chosen {
            match target {
                SelectTarget::WorkflowProject => {
                    form.project_path = if idx == 0 {
                        String::new()
                    } else {
                        self.context.projects.get(idx - 1).map_or_else(String::new, |p| p.path.clone())
                    };
                }
                SelectTarget::StepKind(i) => {
                    if let Some(kind) = STEP_SELECT_TYPES.get(idx) {
                        form.set_step_kind(i, kind.clone());
                        self.dropdown = None;
                    }
                }
                SelectTarget::SysAction(i) => {
                    if let (Some(step), Some((id, _))) = (form.steps.get_mut(i), SYS_ACTION_PRESETS.get(idx)) {
                        step.target = TextBox::from_text(id);
                    }
                }
                SelectTarget::StepProject(i) => {
                    if let Some(step) = form.steps.get_mut(i) {
                        let path = if idx == 0 {
                            String::new()
                        } else {
                            self.context.projects.get(idx - 1).map_or_else(String::new, |p| p.path.clone())
                        };
                        step.target = TextBox::from_text(&path);
                    }
                }
                SelectTarget::StepIde(i) => {
                    if let (Some(step), Some((slug, _))) = (form.steps.get_mut(i), ide_options.get(idx)) {
                        step.args = TextBox::from_text(slug);
                    }
                }
            }
            *changed = true;
        }
    }
}
