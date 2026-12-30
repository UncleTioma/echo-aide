//! Bar Aliases popup list, confirmations, and row context menu (`FormMode::Workflow`).

use echo_core::{
    alias_form::{filter_workflows, is_protected_workflow, workflow_summary},
    chat::feed::wrap_plain,
    i18n::{tr, tr_args},
    workflows::{confirm_labels, WorkflowAlias},
};
use echo_ui::{Button, ButtonKind, Event as UiEvent, MenuState, Point, Rect, Role, Spec, TextAlign, Ui, WidgetId};

use super::{
    alias_icons::{self, UiIcon},
    style::{dashed_button, draw_text, focus_ring, font, Palette, RowMenuAction},
    AliasEffect, AliasesPanel, PanelView, RowMenuState, RunState,
};

struct RowHit {
    orig_idx: usize,
    row: Rect,
    run_id: WidgetId,
    edit_id: WidgetId,
    delete_id: WidgetId,
}

impl AliasesPanel {
    pub(super) fn paint_list<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        panel_rect: Rect,
        r: Rect,
        noop: &A,
    ) -> bool {
        let mut changed = false;
        let head = Rect::new(r.x, r.y, r.w, 28.0);
        let title_icon = Rect::new(head.x + 2.0, head.y + 5.0, 16.0, 16.0);
        alias_icons::draw_preset(ui, "zap", title_icon, 15.0, k.warn);
        let title = tr("Workflows");
        draw_text(
            ui,
            title,
            Rect::new(head.x + 24.0, head.y, head.w - 24.0, 26.0),
            13.0,
            600,
            k.warn,
            TextAlign::Start,
        );
        ui.fill(Rect::new(r.x, head.bottom() + 2.0, r.w, 1.0), 0.0, k.line1);

        let mut y = head.bottom() + 10.0;
        if self.workflows.is_empty() {
            self.pending_context_menu = false;
            draw_text(
                ui,
                tr("No aliases yet"),
                Rect::new(r.x, y + 10.0, r.w, 24.0),
                12.0,
                400,
                k.ink4,
                TextAlign::Center,
            );
            let btn = Rect::new(r.x, r.bottom() - 32.0, r.w, 32.0);
            if dashed_button(ui, "new-alias", btn, tr("+ New alias"), k, noop) {
                self.open_new();
                return true;
            }
            return false;
        }

        let search_r = Rect::new(r.x, y, r.w, 32.0);
        let before = self.search.text().to_string();
        let sf = ui.text_field_at(search_r, tr("Search"), &mut self.search, tr("Search…"));
        if self.search.text() != before || sf.changed {
            self.list_scroll.scroll_to(0.0);
            self.row_menu = None;
            changed = true;
        }
        y = search_r.bottom() + 8.0;

        let footer_h = 34.0;
        let err_h = if self.error.is_empty() { 0.0 } else { 20.0 };
        let list_h = (r.bottom() - footer_h - err_h - 8.0 - y).max(60.0);
        let list_rect = Rect::new(r.x, y, r.w, list_h);

        let matches: Vec<(usize, WorkflowAlias)> =
            filter_workflows(&self.workflows, self.search.text()).into_iter().map(|(i, w)| (i, w.clone())).collect();
        if matches.is_empty() {
            self.pending_context_menu = false;
            draw_text(
                ui,
                tr("Nothing found"),
                Rect::new(list_rect.x, list_rect.y + 18.0, list_rect.w, 24.0),
                12.0,
                400,
                k.ink4,
                TextAlign::Center,
            );
        } else {
            let row_h = 50.0;
            let content_h = matches.len() as f32 * row_h;
            self.list_scroll.set_extent(content_h, list_rect.h);
            let list_id = ui.make_id("aliases-list");
            if self.row_menu.is_none() {
                ui.scroll_events(list_id, list_rect, &mut self.list_scroll, false);
            }
            ui.widget(list_id, list_rect, Spec { scroll: true, ..Spec::new(Role::List, title) });
            let offset = self.list_scroll.offset();
            let mut action_run: Option<usize> = None;
            let mut action_edit: Option<usize> = None;
            let mut action_delete: Option<usize> = None;
            let mut row_hits: Vec<RowHit> = Vec::with_capacity(matches.len());

            ui.clip(list_rect, 0.0, |ui| {
                for (pos, (orig_idx, wf)) in matches.iter().enumerate() {
                    let row = Rect::new(
                        list_rect.x,
                        list_rect.y + pos as f32 * row_h - offset,
                        list_rect.w - 8.0,
                        row_h - 4.0,
                    );
                    if row.bottom() < list_rect.y || row.y > list_rect.bottom() {
                        continue;
                    }
                    ui.with_id(&orig_idx, |ui| {
                        let run_state = self.runs.get(&wf.id);
                        let running = matches!(run_state, Some(RunState::Running(_)));
                        let run_rect = Rect::new(row.x, row.y, (row.w - 58.0).max(40.0), row.h);
                        let run_id = ui.make_id("run-wf");
                        let run_resp =
                            ui.widget(run_id, run_rect, Spec::clickable(Role::Button, &wf.name, noop.clone()));
                        let edit_r = Rect::new(row.right() - 54.0, row.y + 9.0, 26.0, 28.0);
                        let del_r = Rect::new(row.right() - 26.0, row.y + 9.0, 26.0, 28.0);
                        let edit_id = ui.make_id("edit");
                        let er = ui.widget(edit_id, edit_r, Spec::clickable(Role::Button, tr("Edit"), noop.clone()));
                        let delete_id = ui.make_id("delete");
                        let dr = ui.widget(delete_id, del_r, Spec::clickable(Role::Button, tr("Delete"), noop.clone()));

                        let over = run_resp.hovered || er.hovered || dr.hovered;
                        match run_state {
                            Some(RunState::Running(_)) => ui.fill(row, 6.0, k.btn_fill),
                            Some(RunState::Success) => ui.fill(row, 6.0, k.ok.with_alpha(0.08)),
                            Some(RunState::Failed(_)) => ui.fill(row, 6.0, k.warn.with_alpha(0.08)),
                            None if over => {
                                ui.fill(row, 6.0, k.btn_fill);
                            }
                            None => {
                                ui.fill(Rect::new(row.x, row.bottom() + 1.0, row.w, 1.0), 0.0, k.line1);
                            }
                        }
                        self.draw_icon(ui, &wf.icon, Rect::new(row.x + 6.0, row.y + 13.0, 20.0, 20.0), 18.0, k.amber);
                        let tag = format!("/{}", wf.alias);
                        let tag_w = (ui.measure(&tag, &font(10.5, 500)).x.ceil() + 12.0).min(80.0);
                        let title_w = (run_rect.w - 36.0 - tag_w - 6.0).max(40.0);
                        draw_text(
                            ui,
                            &wf.name,
                            Rect::new(row.x + 32.0, row.y + 5.0, title_w, 18.0),
                            12.0,
                            600,
                            k.ink1,
                            TextAlign::Start,
                        );
                        let tag_r = Rect::new(run_rect.right() - tag_w - 4.0, row.y + 5.0, tag_w, 18.0);
                        ui.fill(tag_r, 4.0, k.amber_alpha(0.12));
                        draw_text(ui, &tag, tag_r, 10.5, 500, k.warn, TextAlign::Center);
                        let sub = match run_state {
                            Some(RunState::Running(Some(text))) => text.clone(),
                            Some(RunState::Running(None)) => tr("Running").to_string(),
                            Some(RunState::Success) => tr("Done").to_string(),
                            Some(RunState::Failed(msg)) => msg.clone(),
                            None if !wf.description.is_empty() => wf.description.clone(),
                            None => workflow_summary(wf),
                        };
                        let sub_c = match run_state {
                            Some(RunState::Success) => k.ok,
                            Some(RunState::Failed(_)) => k.danger,
                            _ => k.ink4,
                        };
                        draw_text(
                            ui,
                            &sub,
                            Rect::new(row.x + 32.0, row.y + 24.0, run_rect.w - 36.0, 16.0),
                            11.0,
                            400,
                            sub_c,
                            TextAlign::Start,
                        );
                        focus_ring(ui, &run_resp, 6.0);

                        if er.hovered {
                            ui.fill(edit_r, 4.0, k.hover);
                        }
                        alias_icons::draw_ui(
                            ui,
                            UiIcon::Pencil,
                            edit_r,
                            14.0,
                            if er.hovered { k.warn } else { k.ink4 },
                        );
                        focus_ring(ui, &er, 4.0);
                        if dr.hovered {
                            ui.fill(del_r, 4.0, k.hover);
                        }
                        alias_icons::draw_ui(
                            ui,
                            UiIcon::Trash,
                            del_r,
                            14.0,
                            if dr.hovered { k.danger } else { k.ink4 },
                        );
                        focus_ring(ui, &dr, 4.0);

                        row_hits.push(RowHit { orig_idx: *orig_idx, row, run_id, edit_id, delete_id });

                        if run_resp.clicked && !running {
                            action_run = Some(*orig_idx);
                        } else if er.clicked {
                            action_edit = Some(*orig_idx);
                        } else if dr.clicked {
                            action_delete = Some(*orig_idx);
                        }
                    });
                }
            });
            ui.scroll_thumb(list_id, list_rect, &self.list_scroll);

            if self.row_menu.is_none() {
                for ev in ui.events() {
                    if let UiEvent::Click { id, button: Button::Right, pos, .. } = ev {
                        if let Some(hit) =
                            row_hits.iter().find(|h| *id == h.run_id || *id == h.edit_id || *id == h.delete_id)
                        {
                            self.row_menu = Some(RowMenuState {
                                index: hit.orig_idx,
                                rel_at: Point::new(pos.x - panel_rect.x, pos.y - panel_rect.y),
                                menu: MenuState::default(),
                            });
                            return true;
                        }
                    }
                }
                if std::mem::take(&mut self.pending_context_menu) {
                    if let Some(focus) = ui.interaction().focus() {
                        if let Some(hit) =
                            row_hits.iter().find(|h| focus == h.run_id || focus == h.edit_id || focus == h.delete_id)
                        {
                            self.row_menu = Some(RowMenuState {
                                index: hit.orig_idx,
                                rel_at: Point::new(hit.row.x + 28.0 - panel_rect.x, hit.row.center().y - panel_rect.y),
                                menu: MenuState { open: Vec::new(), highlight: Some(0) },
                            });
                            return true;
                        }
                    }
                }
            } else {
                self.pending_context_menu = false;
            }

            if let Some(menu_act) = self.paint_row_menu(ui, panel_rect, noop) {
                match menu_act {
                    Some((i, RowMenuAction::Run)) => action_run = Some(i),
                    Some((i, RowMenuAction::Edit)) => action_edit = Some(i),
                    Some((i, RowMenuAction::Delete)) => action_delete = Some(i),
                    None => {}
                }
                changed = true;
            }

            if let Some(i) = action_run {
                if let Some(wf) = self.workflows.get(i).cloned() {
                    if !matches!(self.runs.get(&wf.id), Some(RunState::Running(_))) {
                        if is_protected_workflow(&wf) {
                            self.error.clear();
                            self.view = PanelView::ConfirmRun(i);
                        } else {
                            self.runs.insert(wf.id.clone(), RunState::Running(None));
                            self.effects.push(AliasEffect::Run(wf));
                        }
                    }
                    return true;
                }
            } else if let Some(i) = action_edit {
                if let Some(wf) = self.workflows.get(i).cloned() {
                    self.open_edit(wf);
                    return true;
                }
            } else if let Some(i) = action_delete {
                self.error.clear();
                self.view = PanelView::ConfirmDelete(i);
                return true;
            }
        }

        if !self.error.is_empty() {
            draw_text(
                ui,
                &self.error,
                Rect::new(r.x, r.bottom() - footer_h - err_h, r.w, err_h),
                11.5,
                400,
                k.danger,
                TextAlign::Start,
            );
        }
        let add_btn = Rect::new(r.x, r.bottom() - 32.0, r.w, 32.0);
        if dashed_button(ui, "new-alias", add_btn, tr("+ New alias"), k, noop) {
            self.open_new();
            return true;
        }
        changed
    }

    pub(super) fn paint_confirm<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        r: Rect,
        noop: &A,
        idx: usize,
        delete: bool,
    ) -> bool {
        let Some(wf) = self.workflows.get(idx).cloned() else {
            self.view = PanelView::List;
            return true;
        };
        let key = if delete { "Delete alias \"{name}\"?" } else { "Run \"{name}\"? Steps may delete or modify data." };
        let msg = tr_args(key, &[("name", &wf.name)]);
        let lines = wrap_plain(&msg, r.w - 8.0, |s| ui.measure(s, &font(12.5, 400)).x);
        let mut y = r.y + 8.0;
        for line in lines.iter().take(3) {
            draw_text(ui, line, Rect::new(r.x + 4.0, y, r.w - 8.0, 18.0), 12.5, 400, k.ink1, TextAlign::Start);
            y += 20.0;
        }
        if !self.error.is_empty() {
            draw_text(
                ui,
                &self.error,
                Rect::new(r.x + 4.0, y + 4.0, r.w - 8.0, 18.0),
                11.5,
                400,
                k.danger,
                TextAlign::Start,
            );
        }
        let cancel_r = Rect::new(r.right() - 180.0, r.bottom() - 32.0, 86.0, 32.0);
        let ok_r = Rect::new(r.right() - 86.0, r.bottom() - 32.0, 86.0, 32.0);
        let cancel = ui.button_kind_at(cancel_r, tr("Cancel"), ButtonKind::Secondary, noop.clone()).clicked;
        let ok_label = if delete { tr("Delete") } else { tr("Run") };
        let ok_kind = if delete { ButtonKind::Danger } else { ButtonKind::Primary };
        let confirm = ui.button_kind_at(ok_r, ok_label, ok_kind, noop.clone()).clicked;
        if cancel {
            self.view = PanelView::List;
            self.error.clear();
            return true;
        }
        if confirm && !self.saving {
            if delete {
                self.saving = true;
                self.effects.push(AliasEffect::Delete(wf.id));
            } else {
                self.runs.insert(wf.id.clone(), RunState::Running(None));
                self.effects.push(AliasEffect::Run(wf));
                self.view = PanelView::List;
            }
            return true;
        }
        false
    }

    pub(super) fn paint_pending_confirm<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        r: Rect,
        noop: &A,
    ) -> bool {
        let Some(c) = self.pending_confirm.clone() else {
            return true;
        };
        let (title, ok_lbl, cancel_lbl) = confirm_labels(c.prompt.is_command);
        let mut y = r.y + 6.0;
        draw_text(ui, title, Rect::new(r.x + 4.0, y, r.w - 8.0, 20.0), 13.0, 600, k.ink1, TextAlign::Start);
        y += 22.0;
        let meta = if c.prompt.total > 0 {
            format!("{} — {}/{}: {}", c.wf_name, c.prompt.step, c.prompt.total, c.prompt.step_label)
        } else {
            c.wf_name.clone()
        };
        draw_text(ui, &meta, Rect::new(r.x + 4.0, y, r.w - 8.0, 16.0), 11.0, 500, k.warn, TextAlign::Start);
        y += 22.0;
        let lines = wrap_plain(&c.prompt.prompt, r.w - 8.0, |s| ui.measure(s, &font(12.5, 400)).x);
        for line in lines.iter().take(3) {
            draw_text(ui, line, Rect::new(r.x + 4.0, y, r.w - 8.0, 18.0), 12.5, 400, k.ink1, TextAlign::Start);
            y += 20.0;
        }
        let btn_w = ((r.w - 16.0) / 2.0).clamp(86.0, 140.0);
        let cancel_r = Rect::new(r.right() - 2.0 * btn_w - 8.0, r.bottom() - 32.0, btn_w, 32.0);
        let ok_r = Rect::new(r.right() - btn_w, r.bottom() - 32.0, btn_w, 32.0);
        if ui.button_kind_at(cancel_r, cancel_lbl, ButtonKind::Secondary, noop.clone()).clicked {
            self.pending_confirm = None;
            self.effects.push(AliasEffect::ConfirmStep { id: c.id, approved: false });
            return true;
        }
        if ui.button_kind_at(ok_r, ok_lbl, ButtonKind::Primary, noop.clone()).clicked {
            self.pending_confirm = None;
            self.effects.push(AliasEffect::ConfirmStep { id: c.id, approved: true });
            return true;
        }
        false
    }
}
