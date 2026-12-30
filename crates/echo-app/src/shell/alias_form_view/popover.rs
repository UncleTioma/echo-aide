//! Chat window's "Aliases" dropdown (lightning button), ported from `SpotlightAliasDropdown.tsx`.

use echo_core::{
    alias_form::{workflow_summary, WORKFLOW_TEMPLATES},
    chat::feed::wrap_plain,
    i18n::{tr, tr_args},
    workflows::WorkflowAlias,
};
use echo_ui::{Button, Color, Event as UiEvent, MenuState, Point, Rect, Response, Role, Spec, TextAlign, Ui, WidgetId};

use super::{
    alias_icons::{self, UiIcon},
    style::{amber_button, dashed_border, focus_ring, font, Palette, RowMenuAction},
    AliasEffect, AliasesPanel, PanelView, RowMenuState, RunState,
};

pub use super::style::shrink;

const INSET: f32 = 13.0;
const HEADER: f32 = 33.0;
const ROW_H: f32 = 50.0;
const ROW_GAP: f32 = 4.0;
const ACTIONS_W: f32 = 52.0;
const CHIP_H: f32 = 30.0;
const CHIP_GAP: f32 = 8.0;

struct PopRowHit {
    orig_idx: usize,
    row: Rect,
    run_id: WidgetId,
    edit_id: WidgetId,
    delete_id: WidgetId,
}

/// Fill and border of the floating chat popover, shared by the list and the form.
pub fn chrome<A: Clone>(ui: &Ui<'_, A>) -> (Color, Color) {
    let k = Palette::of(ui);
    (k.surface, k.list_border())
}

fn line<A: Clone>(ui: &mut Ui<'_, A>, s: &str, r: Rect, st: echo_ui::TextStyle, color: Color, align: TextAlign) {
    ui.draw_text(s, r, &st, color, echo_ui::TextOpts { align, ellipsis: true });
}

fn wrap<A: Clone>(ui: &mut Ui<'_, A>, s: &str, width: f32) -> Vec<String> {
    wrap_plain(s, width, |part| ui.measure(part, &font(12.0, 400)).x)
}

fn description() -> &'static str {
    tr("An alias runs several actions with one command: apps, websites, folders, projects, Echo commands.")
}

fn chip_rows<A: Clone>(ui: &mut Ui<'_, A>, width: f32) -> Vec<Vec<(usize, f32)>> {
    let mut rows: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
    let mut used = 0.0;
    for (i, tpl) in WORKFLOW_TEMPLATES.iter().enumerate() {
        let w = ui.measure(tr(tpl.name_key), &font(12.0, 400)).x + 18.0;
        if used > 0.0 && used + CHIP_GAP + w > width {
            rows.push(Vec::new());
            used = 0.0;
        }
        used += if used > 0.0 { CHIP_GAP + w } else { w };
        if let Some(row) = rows.last_mut() {
            row.push((i, w));
        }
    }
    rows
}

fn subtitle(wf: &WorkflowAlias) -> String {
    if wf.description.is_empty() {
        workflow_summary(wf)
    } else {
        wf.description.clone()
    }
}

fn button<A: Clone>(ui: &mut Ui<'_, A>, key: &str, r: Rect, name: &str, noop: &A) -> Response {
    let id = ui.make_id(key);
    ui.widget(id, r, Spec::clickable(Role::Button, name, noop.clone()))
}

pub(crate) fn chat_command_for(wf: &WorkflowAlias) -> String {
    let raw = if wf.alias.trim().is_empty() { wf.name.trim() } else { wf.alias.trim() };
    let slug = raw.trim_start_matches('/');
    format!("/{slug}")
}

enum Act {
    Run(usize),
    Edit(usize),
    Ask(usize),
    Cancel,
    Delete(usize),
    New,
    Template(usize),
}

impl AliasesPanel {
    /// True while the chat dropdown list (with its inline delete prompt) shows.
    pub fn is_dropdown_list(&self) -> bool {
        self.mode == super::FormMode::Alias && matches!(self.view, PanelView::List | PanelView::ConfirmDelete(_))
    }

    fn confirm_lines<A: Clone>(&self, ui: &mut Ui<'_, A>, idx: usize, width: f32) -> Vec<String> {
        let name = self.workflows.get(idx).map(|w| w.name.as_str()).unwrap_or_default();
        let msg = tr_args("Delete alias \"{name}\"?", &[("name", name)]);
        wrap(ui, &msg, width - 26.0)
    }

    fn row_height<A: Clone>(&self, ui: &mut Ui<'_, A>, idx: usize, width: f32) -> f32 {
        match self.view {
            PanelView::ConfirmDelete(i) if i == idx => 58.0 + 16.0 * self.confirm_lines(ui, idx, width).len() as f32,
            _ => ROW_H,
        }
    }

    /// Height fitting the chat popover's content.
    pub fn dropdown_height<A: Clone>(&self, ui: &mut Ui<'_, A>, panel_w: f32) -> f32 {
        let width = panel_w - 2.0 * INSET;
        let mut h = HEADER;
        if self.workflows.is_empty() {
            let inner = width - 32.0;
            let text = wrap(ui, description(), inner).len() as f32 * 16.0;
            let chips = chip_rows(ui, inner).len() as f32 * (CHIP_H + CHIP_GAP) - CHIP_GAP;
            h += 40.0 + 48.0 + 20.0 + text + 32.0 + 24.0 + chips + 5.0 * 12.0;
        } else {
            for i in 0..self.workflows.len() {
                h += self.row_height(ui, i, width) + ROW_GAP;
            }
            h += 8.0 + 34.0;
        }
        if !self.error.is_empty() {
            h += 32.0;
        }
        h + 2.0 * INSET
    }

    pub(super) fn paint_dropdown<A: Clone>(&mut self, ui: &mut Ui<'_, A>, panel: Rect, noop: &A) -> bool {
        let k = Palette::of(ui);
        let full = self.dropdown_height(ui, panel.w);
        let view = Rect::new(panel.x + 1.0, panel.y + 1.0, panel.w - 2.0, panel.h - 2.0);
        let scrolls = full > panel.h + 0.5;
        self.list_scroll.set_extent(full - 2.0, view.h);
        let id = ui.make_id("alias-dropdown");
        if scrolls && self.row_menu.is_none() {
            ui.scroll_events(id, view, &mut self.list_scroll, false);
        }
        if scrolls {
            ui.widget(id, view, Spec { scroll: true, ..Spec::new(Role::List, tr("Aliases")) });
        }
        let offset = if scrolls { self.list_scroll.offset() } else { 0.0 };
        let x = panel.x + INSET;
        let w = panel.w - 2.0 * INSET;
        let mut act = None;
        let mut hits = Vec::with_capacity(self.workflows.len());
        ui.clip(view, 15.0, |ui| {
            let top = panel.y + INSET - offset;
            alias_icons::draw_preset(ui, "zap", Rect::new(x, top + 1.0, 14.0, 14.0), 14.0, k.warn);
            line(
                ui,
                tr("Aliases"),
                Rect::new(x + 22.0, top, w - 22.0, 16.0),
                font(12.0, 600),
                k.warn,
                TextAlign::Start,
            );
            ui.fill(Rect::new(x, top + 24.0, w, 1.0), 0.0, k.tint_alpha(0.1));
            let body = top + HEADER;
            let end = if self.workflows.is_empty() {
                self.pending_context_menu = false;
                self.empty_state(ui, &k, Rect::new(x, body, w, 0.0), noop, &mut act)
            } else {
                self.alias_rows(ui, &k, Rect::new(x, body, w, 0.0), noop, &mut act, &mut hits)
            };
            if !self.error.is_empty() {
                line(
                    ui,
                    &self.error,
                    Rect::new(x + 8.0, end + 8.0, w - 16.0, 16.0),
                    font(12.0, 400),
                    k.danger,
                    TextAlign::Start,
                );
            }
        });
        if scrolls {
            ui.scroll_thumb(id, view, &self.list_scroll);
        }

        if self.row_menu.is_none() && !hits.is_empty() {
            for ev in ui.events() {
                if let UiEvent::Click { id, button: Button::Right, pos, .. } = ev {
                    if let Some(hit) = hits.iter().find(|h| *id == h.run_id || *id == h.edit_id || *id == h.delete_id) {
                        self.row_menu = Some(RowMenuState {
                            index: hit.orig_idx,
                            rel_at: Point::new(pos.x - panel.x, pos.y - panel.y),
                            menu: MenuState::default(),
                        });
                        return true;
                    }
                }
            }
            if std::mem::take(&mut self.pending_context_menu) {
                if let Some(focus) = ui.interaction().focus() {
                    if let Some(hit) =
                        hits.iter().find(|h| focus == h.run_id || focus == h.edit_id || focus == h.delete_id)
                    {
                        self.row_menu = Some(RowMenuState {
                            index: hit.orig_idx,
                            rel_at: Point::new(hit.row.x + 28.0 - panel.x, hit.row.center().y - panel.y),
                            menu: MenuState { open: Vec::new(), highlight: Some(0) },
                        });
                        return true;
                    }
                }
            }
        } else {
            self.pending_context_menu = false;
        }

        let mut menu_changed = false;
        if let Some(menu_act) = self.paint_row_menu(ui, panel, noop) {
            menu_changed = true;
            match menu_act {
                Some((i, RowMenuAction::Run)) => act = Some(Act::Run(i)),
                Some((i, RowMenuAction::Edit)) => act = Some(Act::Edit(i)),
                Some((i, RowMenuAction::Delete)) => act = Some(Act::Ask(i)),
                None => {}
            }
        }
        act.is_some_and(|a| self.apply(a)) || menu_changed
    }

    fn empty_state<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        r: Rect,
        noop: &A,
        act: &mut Option<Act>,
    ) -> f32 {
        let inner = r.w - 32.0;
        let x = r.x + 16.0;
        let mid = r.x + r.w / 2.0;
        let mut y = r.y + 20.0;
        let circle = Rect::new(mid - 24.0, y, 48.0, 48.0);
        ui.fill(circle, 24.0, k.amber_alpha(0.1));
        alias_icons::draw_preset(ui, "zap", circle, 24.0, k.warn);
        y += 48.0 + 12.0;
        line(ui, tr("No aliases yet"), Rect::new(x, y, inner, 20.0), font(14.0, 600), k.ink2, TextAlign::Center);
        y += 20.0 + 12.0;
        for part in wrap(ui, description(), inner) {
            line(ui, &part, Rect::new(x - 8.0, y, inner + 16.0, 16.0), font(12.0, 400), k.ink4, TextAlign::Center);
            y += 16.0;
        }
        y += 12.0;
        let label = tr("Create alias");
        let bw = ui.measure(label, &font(12.0, 600)).x + 24.0;
        if amber_button(ui, "create-alias", Rect::new(mid - bw / 2.0, y, bw, 32.0), label, noop) {
            *act = Some(Act::New);
        }
        y += 32.0 + 20.0;
        line(
            ui,
            tr("Or start from a template"),
            Rect::new(x, y, inner, 16.0),
            font(12.0, 400),
            k.ink5,
            TextAlign::Center,
        );
        y += 16.0 + 12.0;
        for row in chip_rows(ui, inner) {
            let total: f32 = row.iter().map(|c| c.1).sum::<f32>() + CHIP_GAP * row.len().saturating_sub(1) as f32;
            let mut cx = mid - total / 2.0;
            for (i, w) in row {
                let label = tr(WORKFLOW_TEMPLATES[i].name_key);
                let resp = button(ui, WORKFLOW_TEMPLATES[i].name_key, Rect::new(cx, y, w, CHIP_H), label, noop);
                if resp.hovered {
                    ui.fill(resp.rect, 8.0, k.amber_alpha(0.1));
                }
                ui.stroke(shrink(resp.rect, 0.5), 8.0, 1.0, k.amber_alpha(0.3));
                line(ui, label, resp.rect, font(12.0, 400), k.amber_text, TextAlign::Center);
                focus_ring(ui, &resp, 8.0);
                if resp.clicked {
                    *act = Some(Act::Template(i));
                }
                cx += w + CHIP_GAP;
            }
            y += CHIP_H + CHIP_GAP;
        }
        y - CHIP_GAP + 20.0
    }

    fn alias_rows<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        r: Rect,
        noop: &A,
        act: &mut Option<Act>,
        hits: &mut Vec<PopRowHit>,
    ) -> f32 {
        let mut y = r.y;
        for i in 0..self.workflows.len() {
            let h = self.row_height(ui, i, r.w);
            let row = Rect::new(r.x, y, r.w, h);
            y += h + ROW_GAP;
            ui.with_id(&i, |ui| match self.view {
                PanelView::ConfirmDelete(c) if c == i => self.confirm_row(ui, k, row, noop, i, act),
                _ => {
                    if let Some(hit) = self.alias_row(ui, k, row, noop, i, act) {
                        hits.push(hit);
                    }
                }
            });
        }
        let new = Rect::new(r.x, y + 8.0, r.w, 34.0);
        let label = tr("+ New alias");
        let resp = button(ui, "new-alias", new, label, noop);
        if resp.hovered {
            ui.fill(new, 12.0, k.amber_alpha(0.1));
        }
        dashed_border(ui, new, 12.0, k.amber_alpha(0.3));
        line(ui, label, new, font(12.0, 400), k.warn, TextAlign::Center);
        focus_ring(ui, &resp, 12.0);
        if resp.clicked {
            *act = Some(Act::New);
        }
        new.bottom()
    }

    fn alias_row<A: Clone>(
        &self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        row: Rect,
        noop: &A,
        i: usize,
        act: &mut Option<Act>,
    ) -> Option<PopRowHit> {
        let wf = &self.workflows[i];
        let inner = Rect::new(row.x + 9.0, row.y + 9.0, row.w - 18.0, 32.0);
        let run_w = inner.w - ROW_GAP - ACTIONS_W;
        let run_id = ui.make_id("run-wf");
        let run = ui.widget(
            run_id,
            Rect::new(inner.x, inner.y, run_w, inner.h),
            Spec::clickable(Role::Button, &wf.name, noop.clone()),
        );
        let edit_r = Rect::new(inner.right() - ACTIONS_W, inner.y + 3.0, 26.0, 26.0);
        let edit_id = ui.make_id("edit");
        let edit = ui.widget(edit_id, edit_r, Spec::clickable(Role::Button, tr("Edit"), noop.clone()));
        let delete_id = ui.make_id("delete");
        let delete = ui.widget(
            delete_id,
            Rect::new(edit_r.right(), edit_r.y, 26.0, 26.0),
            Spec::clickable(Role::Button, tr("Delete"), noop.clone()),
        );
        let over = run.hovered || edit.hovered || delete.hovered;
        if over {
            ui.fill(row, 12.0, k.amber_alpha(0.1));
            ui.stroke(shrink(row, 0.5), 12.0, 1.0, k.amber_alpha(0.2));
        }
        let icon = Rect::new(inner.x, inner.y + 6.0, 20.0, 20.0);
        self.draw_icon(ui, &wf.icon, icon, 20.0, k.warn);

        let tag = format!("/{}", wf.alias);
        let tag_w = (ui.measure(&tag, &font(10.0, 400)).x + 14.0).min(run_w / 2.0);
        let tag_r = Rect::new(inner.x + run_w - tag_w, inner.y + 5.0, tag_w, 22.0);
        ui.fill(tag_r, 4.0, k.amber_alpha(0.1));
        ui.stroke(shrink(tag_r, 0.5), 4.0, 1.0, k.amber_alpha(0.2));
        line(ui, &tag, tag_r, font(10.0, 400), k.warn, TextAlign::Center);

        let text_x = inner.x + 28.0;
        let text_w = (tag_r.x - 8.0 - text_x).max(0.0);
        line(ui, &wf.name, Rect::new(text_x, inner.y, text_w, 16.0), font(12.0, 600), k.ink2, TextAlign::Start);
        let (sub, color) = match self.runs.get(&wf.id) {
            Some(RunState::Running(Some(text))) => (text.clone(), k.ink4),
            Some(RunState::Running(None)) => (tr("Running").to_string(), k.ink4),
            Some(RunState::Success) => (tr("Done").to_string(), k.ok),
            Some(RunState::Failed(msg)) => (msg.clone(), k.danger),
            None => (subtitle(wf), k.ink4),
        };
        line(ui, &sub, Rect::new(text_x, inner.y + 16.0, text_w, 16.0), font(11.0, 400), color, TextAlign::Start);
        focus_ring(ui, &run, 8.0);

        if over || run.focus_visible || edit.focused || delete.focused {
            alias_icons::draw_ui(ui, UiIcon::Pencil, edit.rect, 14.0, if edit.hovered { k.warn } else { k.ink4 });
            alias_icons::draw_ui(ui, UiIcon::Trash, delete.rect, 14.0, if delete.hovered { k.danger } else { k.ink4 });
            focus_ring(ui, &edit, 4.0);
            focus_ring(ui, &delete, 4.0);
        }
        if run.clicked {
            *act = Some(Act::Run(i));
        } else if edit.clicked {
            *act = Some(Act::Edit(i));
        } else if delete.clicked {
            *act = Some(Act::Ask(i));
        }
        Some(PopRowHit { orig_idx: i, row, run_id, edit_id, delete_id })
    }

    fn confirm_row<A: Clone>(
        &self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        row: Rect,
        noop: &A,
        i: usize,
        act: &mut Option<Act>,
    ) {
        let mut y = row.y + 13.0;
        for part in self.confirm_lines(ui, i, row.w) {
            line(ui, &part, Rect::new(row.x + 13.0, y, row.w - 26.0, 16.0), font(12.0, 400), k.ink2, TextAlign::Start);
            y += 16.0;
        }
        y += 8.0;
        let (yes, no) = (tr("Delete"), tr("Cancel"));
        let yes_w = ui.measure(yes, &font(12.0, 400)).x + 16.0;
        let no_w = ui.measure(no, &font(12.0, 400)).x + 16.0;
        let yes_r = Rect::new(row.right() - 13.0 - yes_w, y, yes_w, 24.0);
        let cancel = button(ui, "cancel", Rect::new(yes_r.x - 8.0 - no_w, y, no_w, 24.0), no, noop);
        if cancel.hovered {
            ui.fill(cancel.rect, 4.0, k.tint_alpha(0.05));
        }
        line(ui, no, cancel.rect, font(12.0, 400), k.ink2, TextAlign::Center);
        focus_ring(ui, &cancel, 4.0);
        let ok = button(ui, "confirm", yes_r, yes, noop);
        ui.fill(yes_r, 4.0, Color::hex(0xf43f5e, 0.15));
        line(ui, yes, yes_r, font(12.0, 400), k.danger, TextAlign::Center);
        focus_ring(ui, &ok, 4.0);
        if cancel.clicked && !self.saving {
            *act = Some(Act::Cancel);
        } else if ok.clicked && !self.saving {
            *act = Some(Act::Delete(i));
        }
    }

    fn apply(&mut self, act: Act) -> bool {
        match act {
            Act::New => self.open_new(),
            Act::Template(i) => {
                let tpl = &WORKFLOW_TEMPLATES[i];
                self.open_template(tr(tpl.name_key), tpl.steps);
            }
            Act::Edit(i) => {
                if let Some(wf) = self.workflows.get(i).cloned() {
                    self.open_edit(wf);
                }
            }
            Act::Ask(i) => {
                self.error.clear();
                self.view = PanelView::ConfirmDelete(i);
            }
            Act::Cancel => {
                self.error.clear();
                self.view = PanelView::List;
            }
            Act::Delete(i) => {
                if let Some(wf) = self.workflows.get(i) {
                    self.saving = true;
                    self.effects.push(AliasEffect::Delete(wf.id.clone()));
                }
            }
            Act::Run(i) => {
                if let Some(wf) = self.workflows.get(i) {
                    self.effects.push(AliasEffect::SendToChat(chat_command_for(wf)));
                    self.effects.push(AliasEffect::Close);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::alias_form::FormMode;
    use echo_ui::{Input, Key, KeyPress, Mods, RecordingCanvas, Session, Theme};

    fn panel(names: &[&str]) -> AliasesPanel {
        let mut panel = AliasesPanel::new(FormMode::Alias);
        panel.set_workflows(
            names
                .iter()
                .map(|n| WorkflowAlias { id: (*n).into(), name: (*n).into(), alias: (*n).into(), ..Default::default() })
                .collect(),
        );
        panel
    }

    /// Paints the dropdown at its own height; returns the height and the accessible hits.
    fn paint(panel: &mut AliasesPanel) -> (f32, Vec<(String, Rect)>) {
        let mut session = Session::<()>::new();
        let mut canvas = RecordingCanvas::new();
        let mut height = 0.0;
        let bounds = Rect::new(0.0, 0.0, WIDTH, 900.0);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            height = panel.dropdown_height(ui, WIDTH);
            panel.paint(ui, Rect::new(0.0, 0.0, WIDTH, height), ());
        });
        (height, session.frame().a11y_nodes.iter().map(|n| (n.name.clone(), n.rect)).collect())
    }

    const WIDTH: f32 = 420.0;

    #[test]
    fn empty_state_fits_its_content() {
        let (height, hits) = paint(&mut panel(&[]));
        let chips: Vec<Rect> = hits
            .iter()
            .filter(|(name, _)| WORKFLOW_TEMPLATES.iter().any(|t| tr(t.name_key) == name))
            .map(|(_, r)| *r)
            .collect();
        assert_eq!(chips.len(), 3);
        assert!((height - chips[0].bottom() - 33.0).abs() < 0.01, "{height} {chips:?}");
        assert!((chips[0].x - (WIDTH - chips[2].right())).abs() < 0.01);
        let create = hits.iter().find(|(name, _)| name == tr("Create alias")).map(|h| h.1).unwrap();
        assert!(create.w < 140.0, "sized to its text: {create:?}");
    }

    #[test]
    fn rows_and_the_inline_delete_question_set_the_height() {
        let mut two = panel(&["a", "b"]);
        let (list, hits) = paint(&mut two);
        assert_eq!(list, 26.0 + HEADER + 2.0 * (ROW_H + ROW_GAP) + 42.0);
        let new = hits.iter().find(|(name, _)| name == tr("+ New alias")).map(|h| h.1).unwrap();
        assert_eq!(new.bottom(), list - INSET);
        two.view = PanelView::ConfirmDelete(1);
        let (asking, hits) = paint(&mut two);
        assert_eq!(asking, list - ROW_H + 74.0);
        assert!(hits.iter().any(|(name, _)| name == tr("Cancel")));
        assert!(two.escape());
        assert!(matches!(two.view, PanelView::List));
    }

    #[test]
    fn clicking_row_sends_slash_alias_to_chat_and_closes_popover() {
        let mut p = panel(&["work"]);
        let mut session = Session::<()>::new();
        let mut canvas = RecordingCanvas::new();
        let bounds = Rect::new(0.0, 0.0, WIDTH, 400.0);
        let row_pt = Point::new(80.0, INSET + HEADER + 20.0);
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            let h = p.dropdown_height(ui, WIDTH);
            p.paint(ui, Rect::new(0.0, 0.0, WIDTH, h), ());
        });
        let ev1 = session.step(&Input::at(row_pt).press(Button::Left));
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::at(row_pt).press(Button::Left), &ev1, bounds, |ui| {
            let h = p.dropdown_height(ui, WIDTH);
            p.paint(ui, Rect::new(0.0, 0.0, WIDTH, h), ());
        });
        let ev2 = session.step(&Input::at(row_pt).release(Button::Left));
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::at(row_pt).release(Button::Left), &ev2, bounds, |ui| {
            let h = p.dropdown_height(ui, WIDTH);
            p.paint(ui, Rect::new(0.0, 0.0, WIDTH, h), ());
        });
        let eff = p.take_effects();
        assert_eq!(eff, vec![AliasEffect::SendToChat("/work".into()), AliasEffect::Close]);
    }

    #[test]
    fn right_click_opens_row_menu_and_delete_opens_confirmation() {
        let mut p = panel(&["work"]);
        let mut session = Session::<()>::new();
        let bounds = Rect::new(0.0, 0.0, WIDTH, 400.0);
        let row_pt = Point::new(80.0, INSET + HEADER + 20.0);
        let paint_step =
            |session: &mut Session<()>, p: &mut AliasesPanel, input: &Input, evs: &[echo_ui::Event<()>]| {
                let mut canvas = RecordingCanvas::new();
                session.paint(&mut canvas, &Theme::dark(), 1.0, input, evs, bounds, |ui| {
                    let h = p.dropdown_height(ui, WIDTH);
                    p.paint(ui, Rect::new(0.0, 0.0, WIDTH, h), ());
                });
            };
        paint_step(&mut session, &mut p, &Input::default(), &[]);
        let ev1 = session.step(&Input::at(row_pt).press(Button::Right));
        paint_step(&mut session, &mut p, &Input::at(row_pt).press(Button::Right), &ev1);
        let ev2 = session.step(&Input::at(row_pt).release(Button::Right));
        paint_step(&mut session, &mut p, &Input::at(row_pt).release(Button::Right), &ev2);
        assert!(p.row_menu.is_some());

        // Keyboard Down/Down -> Delete -> Enter opens inline Delete confirmation without deleting directly.
        let down = Input::default().with_key(KeyPress { key: Key::Down, mods: Mods::default() });
        let enter = Input::default().with_key(KeyPress { key: Key::Enter, mods: Mods::default() });
        for inp in [&down, &down, &down, &enter] {
            let ev = session.step(inp);
            paint_step(&mut session, &mut p, inp, &ev);
        }
        assert!(p.row_menu.is_none());
        assert!(matches!(p.view, PanelView::ConfirmDelete(0)));
        assert!(p.take_effects().is_empty());
    }
}
