//! Step card body editor ported from old Echo `WorkflowStepEditor.tsx`.

use echo_core::{
    alias_form::{step_type_option_label, FormMode, StepDraft, COMMAND_PRESETS, STEP_SELECT_TYPES, SYS_ACTION_PRESETS},
    chat::feed::wrap_plain,
    i18n::tr,
    textbox::TextBox,
    workflows::StepType,
};
use echo_ui::{PopupRequest, Rect, Role, ScrollModel, Spec, TextAlign, Ui};

use super::{
    alias_icons::{self, UiIcon},
    style::{draw_mono, draw_text, focus_ring, font, mono, shrink, styled_field_at, styled_select_at, Palette},
    AliasEffect, AliasesPanel, DropdownTarget, SelectTarget,
};

const ECHO_CMD_HINT: &str = "Leading \"/\" is optional: \"weather\" and \"/weather\" work identically. The widget or text of the last such step is shown in chat.";
const COMMAND_HINT: &str = "Command output streams in chat in the built-in terminal. \"Stop\" aborts execution, and commands time out after 5 min.";

impl AliasesPanel {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_step_editor<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        k: &Palette,
        mode: FormMode,
        step: &mut StepDraft,
        index: usize,
        total: usize,
        x: f32,
        start_y: f32,
        w: f32,
        noop: &A,
    ) -> (f32, bool, Option<(SelectTarget, PopupRequest)>, bool, Option<bool>) {
        let mut changed = false;
        let mut popup: Option<(SelectTarget, PopupRequest)> = None;
        let mut remove = false;
        let mut move_dir: Option<bool> = None;

        let pad = 10.0;
        let ix = x + pad;
        let full_w = w - 2.0 * pad;
        // Old `grid-cols-12`: 8 + 4 side by side in the chat popover, stacked in the bar (`bar.css`).
        let side_by_side = mode == FormMode::Alias;
        let iw = if side_by_side { (full_w - 88.0) * 2.0 / 3.0 + 56.0 } else { full_w };

        // Precompute dynamic heights so `bg-surface-sunken/80` and border wrap every control cleanly.
        let echo_hint_lines = if step.kind == StepType::EchoCmd {
            wrap_plain(tr(ECHO_CMD_HINT), iw, |s| ui.measure(s, &font(10.0, 400)).x)
        } else {
            Vec::new()
        };
        let cmd_hint_lines = if step.kind == StepType::Command {
            wrap_plain(tr(COMMAND_HINT), iw, |s| ui.measure(s, &font(10.0, 400)).x)
        } else {
            Vec::new()
        };
        let drop_items = self.inline_dropdown_items(step, index);
        let drop_h = drop_items.as_ref().map_or(0.0, |(_, _, _, list)| {
            let row_h = if step.kind == StepType::EchoCmd { 34.0 } else { 28.0 };
            22.0 + ((list.len().max(1) as f32) * row_h + 6.0).min(144.0) + 4.0
        });
        let chip_rows = if step.kind == StepType::Command { measure_chip_rows(ui, iw) } else { Vec::new() };
        let chips_h = if step.kind == StepType::Command {
            chip_rows.last().map_or(24.0, |&(r, _, _)| (r + 1) as f32 * 22.0 + 4.0)
        } else {
            0.0
        };
        let extra_h = match step.kind {
            StepType::EchoCmd => drop_h + echo_hint_lines.len().min(3) as f32 * 13.0 + 4.0,
            StepType::App => drop_h,
            StepType::Command => cmd_hint_lines.len().min(3) as f32 * 13.0 + 4.0 + chips_h,
            _ => 0.0,
        };
        let secondary_h = match step.kind {
            _ if side_by_side => 0.0,
            StepType::Project | StepType::Command => 34.0,
            _ => 32.0,
        };
        let total_h = pad + 36.0 + 36.0 + extra_h + secondary_h + pad;

        let card = Rect::new(x, start_y, w, total_h);
        ui.fill(card, 8.0, k.sunken.with_alpha(0.8));

        let mut y = start_y + pad;
        ui.push_id(&("step-ed", index));

        // Header: rounded number badge + type select + move up/down + trash.
        let badge = Rect::new(ix, y + 5.0, 20.0, 20.0);
        ui.fill(badge, 10.0, k.surface2);
        draw_mono(ui, &(index + 1).to_string(), badge, 10.0, 600, k.ink4, TextAlign::Center);
        let sel_w = (full_w - 26.0 - 82.0).max(100.0);
        let type_labels: Vec<&str> = STEP_SELECT_TYPES.iter().map(step_type_option_label).collect();
        let type_idx = STEP_SELECT_TYPES.iter().position(|t| *t == step.kind).unwrap_or(0);
        let sel_state = self.selects.entry(SelectTarget::StepKind(index)).or_default();
        let kind_resp = styled_select_at(
            ui,
            k,
            mode,
            Rect::new(ix + 26.0, y, sel_w, 30.0),
            tr("Step type"),
            &type_labels,
            type_idx,
            sel_state,
            true,
        );
        if let Some(p) = kind_resp.popup {
            popup = Some((SelectTarget::StepKind(index), p));
        }

        let up_r = Rect::new(ix + full_w - 78.0, y + 2.0, 24.0, 26.0);
        let dn_r = Rect::new(ix + full_w - 52.0, y + 2.0, 24.0, 26.0);
        let dl_r = Rect::new(ix + full_w - 24.0, y + 2.0, 24.0, 26.0);
        ui.disabled(index == 0, |ui| {
            let wid = ui.make_id("up");
            let r = ui.widget(wid, up_r, Spec::clickable(Role::Button, tr("Move up"), noop.clone()));
            alias_icons::draw_ui(ui, UiIcon::ArrowUp, up_r, 13.0, if r.hovered { k.ink2 } else { k.ink5 });
            focus_ring(ui, &r, 4.0);
            if r.clicked {
                move_dir = Some(true);
            }
        });
        ui.disabled(index + 1 >= total, |ui| {
            let wid = ui.make_id("down");
            let r = ui.widget(wid, dn_r, Spec::clickable(Role::Button, tr("Move down"), noop.clone()));
            alias_icons::draw_ui(ui, UiIcon::ArrowDown, dn_r, 13.0, if r.hovered { k.ink2 } else { k.ink5 });
            focus_ring(ui, &r, 4.0);
            if r.clicked {
                move_dir = Some(false);
            }
        });
        let wid = ui.make_id("del");
        let dr = ui.widget(wid, dl_r, Spec::clickable(Role::Button, tr("Delete step"), noop.clone()));
        alias_icons::draw_ui(ui, UiIcon::Trash, dl_r, 13.0, if dr.hovered { k.danger } else { k.ink5 });
        focus_ring(ui, &dr, 4.0);
        if dr.clicked {
            remove = true;
        }
        y += 36.0;
        let body_top = y;

        // Primary target field per step kind.
        match &step.kind {
            StepType::App => {
                let fw = (iw - 34.0).max(80.0);
                let tf = styled_field_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, fw - 26.0, 30.0),
                    tr("App"),
                    &mut step.target,
                    tr("Type or pick an app (steam, spotify...)"),
                    true,
                );
                changed |= tf.changed;
                let chev_r = Rect::new(ix + fw - 24.0, y + 2.0, 22.0, 26.0);
                let wid = ui.make_id("apps-drop");
                let cr = ui.widget(
                    wid,
                    chev_r,
                    Spec::clickable(Role::Button, tr("Discovered installed apps"), noop.clone()),
                );
                alias_icons::draw_ui(ui, UiIcon::ChevronDown, chev_r, 12.0, if cr.hovered { k.ink2 } else { k.ink5 });
                focus_ring(ui, &cr, 4.0);
                if cr.clicked || tf.changed {
                    let target = DropdownTarget::Apps(index);
                    if cr.clicked && self.dropdown.as_ref().is_some_and(|(t, _)| *t == target) {
                        self.dropdown = None;
                    } else {
                        self.dropdown = Some((target, ScrollModel::default()));
                    }
                    changed = true;
                }
                let wid = ui.make_id("browse-exe");
                let br = ui.widget(
                    wid,
                    Rect::new(ix + iw - 30.0, y, 30.0, 30.0),
                    Spec::clickable(Role::Button, tr("Browse .exe file on disk"), noop.clone()),
                );
                ui.fill(br.rect, 6.0, if br.hovered { k.hover } else { k.surface2 });
                alias_icons::draw_ui(ui, UiIcon::FolderSearch, br.rect, 14.0, k.ink2);
                focus_ring(ui, &br, 6.0);
                if br.clicked {
                    self.browsing = true;
                    self.effects.push(AliasEffect::Browse { step: index, folder: false });
                    changed = true;
                }
                y += 36.0;
                if let Some((header, stacked, icon_name, list)) = &drop_items {
                    let (dh, picked) =
                        self.paint_inline_dropdown(ui, k, ix, y, iw, header.clone(), *stacked, icon_name, list, noop);
                    if let Some(slug) = picked {
                        step.target = TextBox::from_text(&slug);
                        self.dropdown = None;
                        changed = true;
                    }
                    y += dh + 4.0;
                }
            }
            StepType::EchoCmd => {
                let tf = styled_field_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, iw - 26.0, 30.0),
                    tr("Echo command"),
                    &mut step.target,
                    tr("weather, /stats, screen... (leading / is optional)"),
                    true,
                );
                changed |= tf.changed;
                let chev_r = Rect::new(ix + iw - 24.0, y + 2.0, 22.0, 26.0);
                let wid = ui.make_id("cmds-drop");
                let cr = ui.widget(
                    wid,
                    chev_r,
                    Spec::clickable(Role::Button, tr("Built-in assistant commands"), noop.clone()),
                );
                alias_icons::draw_ui(ui, UiIcon::ChevronDown, chev_r, 12.0, if cr.hovered { k.ink2 } else { k.ink5 });
                focus_ring(ui, &cr, 4.0);
                if cr.clicked || tf.changed {
                    let target = DropdownTarget::Commands(index);
                    if cr.clicked && self.dropdown.as_ref().is_some_and(|(t, _)| *t == target) {
                        self.dropdown = None;
                    } else {
                        self.dropdown = Some((target, ScrollModel::default()));
                    }
                    changed = true;
                }
                y += 34.0;
                if let Some((header, stacked, icon_name, list)) = &drop_items {
                    let (dh, picked) =
                        self.paint_inline_dropdown(ui, k, ix, y, iw, header.clone(), *stacked, icon_name, list, noop);
                    if let Some(name) = picked {
                        step.target = TextBox::from_text(&name);
                        self.dropdown = None;
                        changed = true;
                    }
                    y += dh + 4.0;
                }
                for line in echo_hint_lines.iter().take(3) {
                    draw_text(ui, line, Rect::new(ix, y, iw, 13.0), 10.0, 400, k.ink5, TextAlign::Start);
                    y += 13.0;
                }
                y += 6.0;
            }
            StepType::Folder => {
                let fw = (iw - 34.0).max(80.0);
                changed |= styled_field_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, fw, 30.0),
                    tr("Folder"),
                    &mut step.target,
                    tr("d:\\dev\\my_project or c:\\users\\..."),
                    true,
                )
                .changed;
                let wid = ui.make_id("browse-dir");
                let br = ui.widget(
                    wid,
                    Rect::new(ix + iw - 30.0, y, 30.0, 30.0),
                    Spec::clickable(Role::Button, tr("Choose folder"), noop.clone()),
                );
                ui.fill(br.rect, 6.0, if br.hovered { k.hover } else { k.surface2 });
                alias_icons::draw_ui(ui, UiIcon::FolderSearch, br.rect, 14.0, k.ink2);
                focus_ring(ui, &br, 6.0);
                if br.clicked {
                    self.browsing = true;
                    self.effects.push(AliasEffect::Browse { step: index, folder: true });
                    changed = true;
                }
                y += 36.0;
            }
            StepType::Speak => {
                changed |= styled_field_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, iw, 30.0),
                    tr("Speak"),
                    &mut step.target,
                    tr("Text for the assistant to speak (TTS)..."),
                    true,
                )
                .changed;
                y += 36.0;
            }
            StepType::SysAction => {
                let labels: Vec<&str> = SYS_ACTION_PRESETS.iter().map(|(_, l)| tr(l)).collect();
                let cur = SYS_ACTION_PRESETS.iter().position(|(id, _)| *id == step.target.text()).unwrap_or(0);
                let sr = styled_select_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, iw, 30.0),
                    tr("System action"),
                    &labels,
                    cur,
                    self.selects.entry(SelectTarget::SysAction(index)).or_default(),
                    true,
                );
                if let Some(p) = sr.popup {
                    popup = Some((SelectTarget::SysAction(index), p));
                }
                y += 36.0;
            }
            StepType::Project => {
                let mut labels = vec![tr("-- Select a project from list --").to_string()];
                labels.extend(self.context.projects.iter().map(|p| format!("{} ({})", p.name, p.path)));
                let cur = self.context.projects.iter().position(|p| p.path == step.target.text()).map_or(0, |i| i + 1);
                let sr = styled_select_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, iw, 30.0),
                    tr("Project"),
                    &labels,
                    cur,
                    self.selects.entry(SelectTarget::StepProject(index)).or_default(),
                    true,
                );
                if let Some(p) = sr.popup {
                    popup = Some((SelectTarget::StepProject(index), p));
                }
                y += 36.0;
            }
            _ => {
                let ph = match step.kind {
                    StepType::Url => "https://localhost:3000",
                    StepType::Command => "docker compose up -d",
                    StepType::Confirm => tr("Confirmation message before continuing..."),
                    _ => tr("Action parameter"),
                };
                changed |= styled_field_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, iw, 30.0),
                    tr("Action parameter"),
                    &mut step.target,
                    ph,
                    true,
                )
                .changed;
                y += 36.0;
                if step.kind == StepType::Command {
                    for line in cmd_hint_lines.iter().take(3) {
                        draw_text(ui, line, Rect::new(ix, y, iw, 13.0), 10.0, 400, k.ink5, TextAlign::Start);
                        y += 13.0;
                    }
                    y += 4.0;
                    let t_lbl = tr("Templates:");
                    let tw = ui.measure(t_lbl, &font(10.0, 500)).x.ceil() + 4.0;
                    draw_text(ui, t_lbl, Rect::new(ix, y, tw, 20.0), 10.0, 500, k.ink5, TextAlign::Start);
                    for (idx, &(row, dx, cw)) in chip_rows.iter().enumerate() {
                        let tmpl = COMMAND_PRESETS[idx];
                        let chip = Rect::new(ix + dx, y + row as f32 * 22.0, cw, 19.0);
                        let wid = ui.make_id(&("cmd-tmpl", tmpl));
                        let resp = ui.widget(wid, chip, Spec::clickable(Role::Button, tmpl, noop.clone()));
                        ui.fill(chip, 5.0, if resp.hovered { k.surface2 } else { k.surface1 });
                        ui.stroke(shrink(chip, 0.5), 5.0, 1.0, k.line1);
                        draw_mono(
                            ui,
                            tmpl,
                            chip,
                            9.5,
                            400,
                            if resp.hovered { k.amber_text } else { k.ink4 },
                            TextAlign::Center,
                        );
                        focus_ring(ui, &resp, 5.0);
                        if resp.clicked {
                            step.target = TextBox::from_text(tmpl);
                            changed = true;
                        }
                    }
                    y += chips_h;
                }
            }
        }

        // Secondary column: IDE for Project, Working folder for Command, Delay ms for the rest.
        let (ix, y, iw) = if side_by_side {
            let main_h = (y - body_top - 6.0).max(30.0);
            (ix + iw + 8.0, body_top + (main_h - 30.0) / 2.0, full_w - iw - 8.0)
        } else {
            (ix, y, iw)
        };
        match step.kind {
            StepType::Project => {
                let ides = self.context.ide_options();
                let labels: Vec<&str> = ides.iter().map(|(_, n)| n.as_str()).collect();
                let cur = ides.iter().position(|(s, _)| s.eq_ignore_ascii_case(step.args.text())).unwrap_or(0);
                let sr = styled_select_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, iw, 30.0),
                    "IDE",
                    &labels,
                    cur,
                    self.selects.entry(SelectTarget::StepIde(index)).or_default(),
                    true,
                );
                if let Some(p) = sr.popup {
                    popup = Some((SelectTarget::StepIde(index), p));
                }
            }
            StepType::Command => {
                changed |= styled_field_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix, y, iw, 30.0),
                    tr("Working folder (opt.)"),
                    &mut step.working_dir,
                    tr("Working folder (opt.)"),
                    true,
                )
                .changed;
            }
            _ => {
                let dw = ui.measure(tr("Delay:"), &font(10.5, 400)).x.ceil() + 6.0;
                draw_text(ui, tr("Delay:"), Rect::new(ix, y, dw, 28.0), 10.5, 400, k.ink5, TextAlign::Start);
                let ms_w = 16.0;
                let fw = (iw - dw - ms_w - 8.0).max(60.0);
                changed |= styled_field_at(
                    ui,
                    k,
                    mode,
                    Rect::new(ix + dw + 2.0, y, fw, 28.0),
                    tr("Delay:"),
                    &mut step.delay_ms,
                    "0",
                    true,
                )
                .changed;
                draw_text(ui, tr("ms"), Rect::new(ix + iw - ms_w, y, ms_w, 28.0), 10.5, 400, k.ink5, TextAlign::End);
            }
        }
        ui.pop_id();
        ui.stroke(shrink(card, 0.5), 8.0, 1.0, k.line1);
        (total_h, changed, popup, remove, move_dir)
    }

    #[allow(clippy::type_complexity)]
    fn inline_dropdown_items(
        &self,
        step: &StepDraft,
        index: usize,
    ) -> Option<(String, bool, &'static str, Vec<(String, String, String)>)> {
        let (target, _) = self.dropdown.as_ref()?;
        match (target, &step.kind) {
            (DropdownTarget::Apps(at), StepType::App) if *at == index => {
                let q = step.target.text().to_lowercase();
                let list = self
                    .context
                    .apps
                    .iter()
                    .filter(|a| {
                        q.is_empty() || a.name.to_lowercase().contains(&q) || a.slug.to_lowercase().contains(&q)
                    })
                    .take(30)
                    .map(|a| (a.name.clone(), format!("/{}", a.slug), a.slug.clone()))
                    .collect();
                Some((
                    format!("{} ({})", tr("Discovered installed apps"), self.context.apps.len()),
                    false,
                    "layers",
                    list,
                ))
            }
            (DropdownTarget::Commands(at), StepType::EchoCmd) if *at == index => {
                let q = step.target.text().to_lowercase();
                let list = self
                    .context
                    .commands
                    .iter()
                    .filter(|c| {
                        q.is_empty() || c.name.to_lowercase().contains(&q) || c.description.to_lowercase().contains(&q)
                    })
                    .take(25)
                    .map(|c| (c.name.clone(), c.description.clone(), c.name.clone()))
                    .collect();
                Some((tr("Built-in assistant commands").to_string(), true, "zap", list))
            }
            _ => None,
        }
    }
}

fn measure_chip_rows<A: Clone>(ui: &mut Ui<'_, A>, iw: f32) -> Vec<(usize, f32, f32)> {
    let t_lbl = tr("Templates:");
    let mut tx = ui.measure(t_lbl, &font(10.0, 500)).x.ceil() + 8.0;
    let mut row = 0usize;
    let mut out = Vec::with_capacity(COMMAND_PRESETS.len());
    for tmpl in COMMAND_PRESETS {
        let cw = ui.measure(tmpl, &mono(9.5, 400)).x.ceil() + 12.0;
        if tx > 0.0 && tx + cw > iw {
            row += 1;
            tx = 0.0;
        }
        out.push((row, tx, cw));
        tx += cw + 4.0;
    }
    out
}
