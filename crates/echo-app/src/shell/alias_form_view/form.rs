//! Create and edit form view ported from `AliasPopupForm.tsx` and `AliasesWorkflowForm.tsx`.

use echo_core::{
    alias_form::{step_count_label, step_type_label, FormMode, STEP_TYPES},
    chat::feed::wrap_plain,
    i18n::{language, tr, tr_args, Language},
    workflows::StepType,
};
use echo_ui::{Point, PopupRequest, Rect, Role, Spec, TextAlign, Ui};

use super::{
    alias_icons::{self, UiIcon},
    style::{
        amber_button, bar_button, dashed_border, draw_text, focus_ring, font, shrink, styled_field_at, subtle_button,
        Palette,
    },
    AliasEffect, AliasesPanel, PanelView, SelectTarget,
};

impl AliasesPanel {
    pub(super) fn paint_form<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        bounds: Rect,
        r: Rect,
        noop: &A,
    ) -> bool {
        let PanelView::Form(mut form) = std::mem::replace(&mut self.view, PanelView::List) else {
            return false;
        };
        let mut changed = false;
        let mut cancel_form = false;
        let mut submit_form = false;
        let mut test_form = false;
        let mut popup_req: Option<(SelectTarget, PopupRequest)> = None;
        let mode = form.mode;
        let is_alias = mode == FormMode::Alias;

        let head = Rect::new(r.x, r.y, r.w, 30.0);
        let back_r = Rect::new(head.x, head.y + 1.0, 28.0, 28.0);
        let wid = ui.make_id("back-list");
        let back_resp = ui.widget(wid, back_r, Spec::clickable(Role::Button, tr("Back to aliases list"), noop.clone()));
        if back_resp.hovered {
            ui.fill(back_r, 8.0, if is_alias { k.tint_alpha(0.05) } else { k.btn_hover });
        }
        alias_icons::draw_ui(ui, UiIcon::ArrowLeft, back_r, 16.0, k.ink2);
        focus_ring(ui, &back_resp, 8.0);
        if back_resp.clicked && !(self.saving || self.browsing || self.running_test) {
            cancel_form = true;
        }
        let title_key = match (mode, form.initial.id.is_empty()) {
            (FormMode::Alias, true) => "New alias",
            (FormMode::Alias, false) => "Edit alias",
            (FormMode::Workflow, true) => "New workflow",
            (FormMode::Workflow, false) => "Edit workflow",
        };
        draw_text(
            ui,
            tr(title_key),
            Rect::new(head.x + 34.0, head.y + 2.0, head.w - 34.0, 26.0),
            14.0,
            600,
            k.ink2,
            TextAlign::Start,
        );
        ui.fill(Rect::new(r.x, head.bottom() + 4.0, r.w, 1.0), 0.0, if is_alias { k.tint_alpha(0.1) } else { k.line1 });

        let raw_errors: Vec<String> = form
            .errors
            .messages()
            .into_iter()
            .map(str::to_string)
            .chain((!form.icon_error.is_empty()).then(|| form.icon_error.clone()))
            .chain((!form.server_error.is_empty()).then(|| form.server_error.clone()))
            .collect();
        let err_wrapped: Vec<String> =
            raw_errors.iter().flat_map(|msg| wrap_plain(msg, r.w, |s| ui.measure(s, &font(12.0, 400)).x)).collect();
        let err_h = if err_wrapped.is_empty() { 0.0 } else { (err_wrapped.len().min(4) as f32 * 16.0) + 6.0 };
        let run_wrapped: Vec<String> = if form.run_result.is_empty() {
            Vec::new()
        } else {
            wrap_plain(&form.run_result, r.w, |s| ui.measure(s, &font(12.0, 400)).x)
        };
        let run_h = if run_wrapped.is_empty() { 0.0 } else { (run_wrapped.len().min(3) as f32 * 16.0) + 6.0 };
        let footer_h = 42.0;
        let body_y = head.bottom() + 10.0;
        let body_h = (r.bottom() - footer_h - err_h - run_h - body_y - 4.0).max(120.0);
        let body = Rect::new(r.x, body_y, r.w, body_h);

        let select_open = self.selects.values().any(|s| s.open);
        self.form_scroll.set_extent(self.form_content_h, body.h);
        let scroll_id = ui.make_id("form-scroll");
        if !select_open {
            ui.scroll_events(scroll_id, body, &mut self.form_scroll, false);
        }
        ui.widget(scroll_id, body, Spec { scroll: true, ..Spec::new(Role::Pane, tr(title_key)) });
        let offset = self.form_scroll.offset();
        let inner_w = body.w - 10.0;
        let busy = self.saving || self.browsing || self.running_test;

        ui.clip(body, 0.0, |ui| {
            ui.disabled(busy, |ui| {
                let start_y = body.y - offset;
                let mut y = start_y;

                if is_alias {
                    let col_w = (inner_w - 12.0) / 2.0;
                    draw_text(ui, tr("Name"), Rect::new(body.x, y, col_w, 16.0), 12.0, 500, k.ink2, TextAlign::Start);
                    draw_text(
                        ui,
                        tr("Command"),
                        Rect::new(body.x + col_w + 12.0, y, col_w, 16.0),
                        12.0,
                        500,
                        k.ink2,
                        TextAlign::Start,
                    );
                    y += 18.0;
                    let nf = styled_field_at(
                        ui,
                        k,
                        mode,
                        Rect::new(body.x, y, col_w, 32.0),
                        tr("Name"),
                        &mut form.name,
                        "",
                        false,
                    );
                    if std::mem::take(&mut self.focus_first) {
                        if let Some(id) = nf.response.id {
                            ui.request_focus(id);
                        }
                    }
                    changed |= nf.changed;

                    let cmd_box = Rect::new(body.x + col_w + 12.0, y, col_w, 32.0);
                    if k.transparent_fields {
                        ui.fill(cmd_box, 8.0, k.sunken);
                    }
                    draw_text(
                        ui,
                        "/",
                        Rect::new(cmd_box.x + 10.0, cmd_box.y, 12.0, 32.0),
                        12.0,
                        600,
                        k.warn,
                        TextAlign::Start,
                    );
                    let af = ui.text_field_at(
                        Rect::new(cmd_box.x + 18.0, cmd_box.y, col_w - 20.0, 32.0),
                        tr("Command"),
                        &mut form.alias,
                        "",
                    );
                    if k.transparent_fields {
                        let border = if af.response.focused { k.amber_focus } else { k.amber_alpha(0.3) };
                        ui.stroke(shrink(cmd_box, 0.5), 8.0, 1.0, border);
                    }
                    changed |= af.changed;
                    y += 40.0;

                    let slug = if form.alias.text().trim().is_empty() {
                        if language() == Language::Uk {
                            "команда"
                        } else {
                            "command"
                        }
                    } else {
                        form.alias.text().trim()
                    };
                    let hint = tr_args("Run: /{alias} in chat or Echo Bar", &[("alias", slug)]);
                    draw_text(ui, &hint, Rect::new(body.x, y, inner_w, 16.0), 11.0, 400, k.ink4, TextAlign::Start);
                    y += 24.0;

                    let steps_hdr = Rect::new(body.x, y, inner_w, 18.0);
                    draw_text(ui, tr("Steps"), steps_hdr, 12.0, 500, k.ink2, TextAlign::Start);
                    let count_txt = format!("{} · {}", step_count_label(form.steps.len()), tr("sequential"));
                    draw_text(ui, &count_txt, steps_hdr, 12.0, 400, k.ink4, TextAlign::End);
                    y += 24.0;

                    let mut toggle_expand: Option<usize> = None;
                    let mut remove_idx: Option<usize> = None;
                    let mut move_op: Option<(usize, bool)> = None;
                    let len = form.steps.len();
                    for i in 0..len {
                        let expanded = form.expanded_step == Some(i);
                        let card_top = y;
                        let row_r = Rect::new(body.x, y, inner_w, 40.0);
                        ui.with_id(&("step-card", i), |ui| {
                            let toggle_r = Rect::new(row_r.x, row_r.y, row_r.w - 30.0, row_r.h);
                            let wid = ui.make_id("expand");
                            let tr_resp = ui.widget(
                                wid,
                                toggle_r,
                                Spec::clickable(Role::Button, step_type_label(&form.steps[i].kind), noop.clone()),
                            );
                            draw_text(
                                ui,
                                &(i + 1).to_string(),
                                Rect::new(row_r.x + 8.0, row_r.y, 16.0, row_r.h),
                                11.0,
                                500,
                                k.ink5,
                                TextAlign::Center,
                            );
                            alias_icons::draw_step(
                                ui,
                                &form.steps[i].kind,
                                Rect::new(row_r.x + 26.0, row_r.y + 12.0, 16.0, 16.0),
                                15.0,
                            );
                            draw_text(
                                ui,
                                &step_type_label(&form.steps[i].kind).to_uppercase(),
                                Rect::new(row_r.x + 48.0, row_r.y + 5.0, row_r.w - 130.0, 13.0),
                                10.0,
                                500,
                                k.ink4,
                                TextAlign::Start,
                            );
                            let target_txt = form.steps[i].target.text();
                            let shown =
                                if target_txt.trim().is_empty() { tr("Specify step target") } else { target_txt };
                            let col = if target_txt.trim().is_empty() { k.ink5 } else { k.ink2 };
                            draw_text(
                                ui,
                                shown,
                                Rect::new(row_r.x + 48.0, row_r.y + 19.0, row_r.w - 130.0, 16.0),
                                12.0,
                                400,
                                col,
                                TextAlign::Start,
                            );
                            let delay_val: i64 = form.steps[i].delay_ms.text().trim().parse().unwrap_or(0);
                            if delay_val > 0 {
                                let secs = format!("{}", delay_val as f64 / 1000.0);
                                let dtxt = tr_args("next in {s}s", &[("s", &secs)]);
                                draw_text(
                                    ui,
                                    &dtxt,
                                    Rect::new(row_r.right() - 102.0, row_r.y, 70.0, row_r.h),
                                    10.0,
                                    500,
                                    k.amber_text,
                                    TextAlign::End,
                                );
                            }
                            let rm_r = Rect::new(row_r.right() - 28.0, row_r.y + 6.0, 24.0, 28.0);
                            let wid = ui.make_id("rm-step");
                            let rm =
                                ui.widget(wid, rm_r, Spec::clickable(Role::Button, tr("Remove step"), noop.clone()));
                            alias_icons::draw_ui(
                                ui,
                                UiIcon::Close,
                                rm_r,
                                14.0,
                                if rm.hovered { k.danger } else { k.ink5 },
                            );
                            focus_ring(ui, &tr_resp, 6.0);
                            focus_ring(ui, &rm, 4.0);
                            if tr_resp.clicked {
                                toggle_expand = Some(i);
                            }
                            if rm.clicked {
                                remove_idx = Some(i);
                            }
                        });
                        y += 40.0;
                        if expanded {
                            let (ed_h, ed_ch, ed_pop, ed_rm, ed_mv) = self.paint_step_editor(
                                ui,
                                k,
                                mode,
                                &mut form.steps[i],
                                i,
                                len,
                                body.x,
                                y,
                                inner_w,
                                noop,
                            );
                            changed |= ed_ch;
                            if ed_pop.is_some() {
                                popup_req = ed_pop;
                            }
                            if ed_rm {
                                remove_idx = Some(i);
                            }
                            if let Some(up) = ed_mv {
                                move_op = Some((i, up));
                            }
                            y += ed_h;
                        }
                        // Unified `rounded-lg border border-tint/10` wrapping both summary header & expanded editor.
                        let card = Rect::new(body.x, card_top, inner_w, y - card_top);
                        ui.stroke(shrink(card, 0.5), 8.0, 1.0, k.tint_alpha(0.1));
                        y += 8.0;
                    }
                    if let Some(i) = toggle_expand {
                        form.expanded_step = if form.expanded_step == Some(i) { None } else { Some(i) };
                        self.dropdown = None;
                        changed = true;
                    }
                    if let Some(i) = remove_idx {
                        form.remove_step(i);
                        self.dropdown = None;
                        changed = true;
                    }
                    if let Some((i, up)) = move_op {
                        form.move_step(i, up);
                        self.dropdown = None;
                        changed = true;
                    }

                    let add_r = Rect::new(body.x, y, inner_w, 34.0);
                    if paint_add_step_button(ui, add_r, tr("Add step"), k, noop) {
                        form.adding_step = !form.adding_step;
                        changed = true;
                    }
                    y += 40.0;
                    if form.adding_step {
                        let cell_w = (inner_w - 16.0) / 3.0;
                        for (idx, kind) in STEP_TYPES.iter().enumerate() {
                            let (col, row) = (idx % 3, idx / 3);
                            let cell =
                                Rect::new(body.x + col as f32 * (cell_w + 8.0), y + row as f32 * 52.0, cell_w, 46.0);
                            let id = ui.make_id(&("add-type", idx));
                            let resp =
                                ui.widget(id, cell, Spec::clickable(Role::Button, step_type_label(kind), noop.clone()));
                            if resp.hovered {
                                ui.fill(cell, 8.0, k.amber_alpha(0.1));
                            }
                            ui.stroke(shrink(cell, 0.5), 8.0, 1.0, k.amber_alpha(0.2));
                            alias_icons::draw_step(ui, kind, Rect::new(cell.x, cell.y + 6.0, cell.w, 16.0), 15.0);
                            draw_text(
                                ui,
                                step_type_label(kind),
                                Rect::new(cell.x + 4.0, cell.y + 24.0, cell.w - 8.0, 16.0),
                                11.0,
                                400,
                                k.ink2,
                                TextAlign::Center,
                            );
                            focus_ring(ui, &resp, 8.0);
                            if resp.clicked {
                                form.add_step(kind.clone());
                                changed = true;
                                break;
                            }
                        }
                        y += STEP_TYPES.len().div_ceil(3) as f32 * 52.0 + 4.0;
                    }

                    let adv_r = Rect::new(body.x, y, inner_w, 30.0);
                    let wid = ui.make_id("adv-toggle");
                    let adv_resp = ui.widget(
                        wid,
                        adv_r,
                        Spec::clickable(Role::Button, tr("Description, icon, and project binding"), noop.clone()),
                    );
                    if adv_resp.hovered {
                        ui.fill(adv_r, 8.0, k.tint_alpha(0.05));
                    }
                    draw_text(
                        ui,
                        tr("Description, icon, and project binding"),
                        Rect::new(adv_r.x + 8.0, adv_r.y, adv_r.w - 28.0, 30.0),
                        12.0,
                        400,
                        k.ink4,
                        TextAlign::Start,
                    );
                    alias_icons::draw_ui(
                        ui,
                        UiIcon::ChevronDown,
                        Rect::new(adv_r.right() - 22.0, adv_r.y + 7.0, 16.0, 16.0),
                        13.0,
                        k.ink4,
                    );
                    focus_ring(ui, &adv_resp, 8.0);
                    if adv_resp.clicked {
                        form.advanced_open = !form.advanced_open;
                        changed = true;
                    }
                    y += 34.0;
                    if form.advanced_open {
                        let (adv_h, adv_ch, adv_pop) =
                            self.paint_advanced_fields(ui, k, &mut form, body.x, y, inner_w, false, noop);
                        changed |= adv_ch;
                        if adv_pop.is_some() {
                            popup_req = adv_pop;
                        }
                        y += adv_h;
                    }
                } else {
                    draw_text(
                        ui,
                        tr("Workflow name"),
                        Rect::new(body.x, y, inner_w, 16.0),
                        11.0,
                        400,
                        k.ink4,
                        TextAlign::Start,
                    );
                    y += 18.0;
                    let nf = styled_field_at(
                        ui,
                        k,
                        mode,
                        Rect::new(body.x, y, inner_w, 32.0),
                        tr("Workflow name"),
                        &mut form.name,
                        "",
                        false,
                    );
                    if std::mem::take(&mut self.focus_first) {
                        if let Some(id) = nf.response.id {
                            ui.request_focus(id);
                        }
                    }
                    changed |= nf.changed;
                    y += 38.0;

                    draw_text(
                        ui,
                        tr("Slash alias"),
                        Rect::new(body.x, y, inner_w, 16.0),
                        11.0,
                        400,
                        k.ink4,
                        TextAlign::Start,
                    );
                    y += 18.0;
                    let af = styled_field_at(
                        ui,
                        k,
                        mode,
                        Rect::new(body.x, y, inner_w, 32.0),
                        tr("Slash alias"),
                        &mut form.alias,
                        "",
                        false,
                    );
                    changed |= af.changed;
                    y += 38.0;

                    let (adv_h, adv_ch, adv_pop) =
                        self.paint_advanced_fields(ui, k, &mut form, body.x, y, inner_w, true, noop);
                    changed |= adv_ch;
                    if adv_pop.is_some() {
                        popup_req = adv_pop;
                    }
                    y += adv_h;

                    let mut remove_idx: Option<usize> = None;
                    let mut move_op: Option<(usize, bool)> = None;
                    let len = form.steps.len();
                    #[allow(clippy::needless_range_loop)]
                    for i in 0..len {
                        let (ed_h, ed_ch, ed_pop, ed_rm, ed_mv) =
                            self.paint_step_editor(ui, k, mode, &mut form.steps[i], i, len, body.x, y, inner_w, noop);
                        changed |= ed_ch;
                        if ed_pop.is_some() {
                            popup_req = ed_pop;
                        }
                        if ed_rm {
                            remove_idx = Some(i);
                        }
                        if let Some(up) = ed_mv {
                            move_op = Some((i, up));
                        }
                        y += ed_h + 8.0;
                    }
                    if let Some(i) = remove_idx {
                        form.remove_step(i);
                        self.dropdown = None;
                        changed = true;
                    }
                    if let Some((i, up)) = move_op {
                        form.move_step(i, up);
                        self.dropdown = None;
                        changed = true;
                    }
                    if bar_button(ui, "add-wf-step", Rect::new(body.x, y, inner_w, 30.0), tr("+ Step"), k, noop) {
                        form.add_step(StepType::App);
                        changed = true;
                    }
                    y += 36.0;
                }
                self.form_content_h = (y - start_y).max(0.0);
            });
        });
        ui.scroll_thumb(scroll_id, body, &self.form_scroll);

        let mut foot_y = body.bottom() + 4.0;
        let err_color = if is_alias { k.danger } else { k.warn };
        for line in err_wrapped.iter().take(4) {
            draw_text(ui, line, Rect::new(r.x, foot_y, r.w, 16.0), 12.0, 400, err_color, TextAlign::Start);
            foot_y += 16.0;
        }
        for line in run_wrapped.iter().take(3) {
            draw_text(ui, line, Rect::new(r.x, foot_y, r.w, 16.0), 12.0, 400, k.amber_text, TextAlign::Start);
            foot_y += 16.0;
        }

        let bar_y = r.bottom() - 32.0;
        ui.fill(Rect::new(r.x, bar_y - 8.0, r.w, 1.0), 0.0, if is_alias { k.tint_alpha(0.1) } else { k.line1 });
        if is_alias {
            let can_test = !form.initial.id.is_empty() && !busy;
            ui.disabled(!can_test, |ui| {
                // "Test" in English, «Перевірити» in Ukrainian, as before.
                let idle = if language() == Language::Uk { tr("Test alias") } else { tr("Test") };
                let lbl = if self.running_test { tr("Running…") } else { idle };
                let test_w = (ui.measure(lbl, &font(12.0, 400)).x + 24.0).clamp(76.0, 120.0);
                if subtle_button(ui, "test-alias", Rect::new(r.x, bar_y, test_w, 32.0), lbl, k, noop) {
                    test_form = true;
                }
            });
        }
        ui.disabled(busy, |ui| {
            let save_lbl = if self.saving { tr("Saving…") } else { tr("Save") };
            let cancel_r = Rect::new(r.right() - 180.0, bar_y, 86.0, 32.0);
            let save_r = Rect::new(r.right() - 86.0, bar_y, 86.0, 32.0);
            let cancel_clicked = if is_alias {
                subtle_button(ui, "cancel-wf", cancel_r, tr("Cancel"), k, noop)
            } else {
                bar_button(ui, "cancel-wf", cancel_r, tr("Cancel"), k, noop)
            };
            if cancel_clicked {
                cancel_form = true;
            }
            let save_clicked = if is_alias {
                amber_button(ui, "save-wf", save_r, save_lbl, noop)
            } else {
                bar_button(ui, "save-wf", save_r, save_lbl, k, noop)
            };
            if save_clicked {
                submit_form = true;
            }
        });

        if let Some((target, req)) = popup_req {
            for (k_sel, st) in &mut self.selects {
                if *k_sel != target {
                    st.close();
                }
            }
            self.paint_select_popup(ui, bounds, target, req, &mut form, &mut changed);
        }

        if cancel_form {
            self.selects.clear();
            self.dropdown = None;
            self.view = PanelView::List;
            return true;
        }
        if test_form {
            self.running_test = true;
            self.effects.push(AliasEffect::Test(form.initial.clone()));
            changed = true;
        }
        if submit_form {
            let lang = language();
            if form.validate(&self.workflows, &self.context.commands, lang) {
                self.saving = true;
                self.effects.push(AliasEffect::Save(form.to_workflow()));
            }
            changed = true;
        }
        self.view = PanelView::Form(form);
        changed
    }
}

fn paint_add_step_button<A: Clone>(ui: &mut Ui<'_, A>, r: Rect, label: &str, k: &Palette, noop: &A) -> bool {
    let id = ui.make_id("add-step");
    let resp = ui.widget(id, r, Spec::clickable(Role::Button, label, noop.clone()));
    if resp.hovered {
        ui.fill(r, 8.0, k.tint_alpha(0.05));
    }
    dashed_border(ui, r, 8.0, k.amber_alpha(0.3));
    let lw = ui.measure(label, &font(12.0, 400)).x;
    let total_w = 14.0 + 6.0 + lw;
    let cx = r.x + (r.w - total_w) / 2.0 + 7.0;
    let cy = r.center().y;
    ui.line(Point::new(cx - 4.5, cy), Point::new(cx + 4.5, cy), 1.5, k.warn);
    ui.line(Point::new(cx, cy - 4.5), Point::new(cx, cy + 4.5), 1.5, k.warn);
    draw_text(ui, label, Rect::new(cx + 10.0, r.y, lw + 4.0, r.h), 12.0, 400, k.warn, TextAlign::Start);
    focus_ring(ui, &resp, 8.0);
    resp.clicked
}
