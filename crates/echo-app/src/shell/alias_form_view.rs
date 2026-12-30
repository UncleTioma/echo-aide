//! Immediate-mode view for browsing, searching, creating and editing aliases and workflows.

use std::collections::HashMap;

use echo_core::{
    alias_form::{filter_workflows, AliasForm, FormContext, FormMode},
    i18n::{language, tr, Language},
    textbox::TextBox,
    widgets::WorkflowConfirmPrompt,
    workflows::{StepType, WorkflowAlias},
};
use echo_ui::{Event as UiEvent, ImageId, MenuOutcome, MenuState, Point, Rect, ScrollModel, SelectState, Ui};

use super::alias_icons;

mod advanced;
mod dropdowns;
mod form;
mod list;
pub mod popover;
mod step_editor;
mod style;
#[cfg(test)]
mod tests;

pub use self::style::RowMenuAction;
use self::style::{Palette, PAD};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunState {
    Running(Option<String>),
    Success,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingConfirm {
    pub id: String,
    pub wf_name: String,
    pub prompt: WorkflowConfirmPrompt,
}

#[derive(Clone, Debug)]
pub enum PanelView {
    List,
    Form(Box<AliasForm>),
    ConfirmDelete(usize),
    ConfirmRun(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AliasEffect {
    Save(WorkflowAlias),
    Delete(String),
    Run(WorkflowAlias),
    SendToChat(String),
    Test(WorkflowAlias),
    ConfirmStep { id: String, approved: bool },
    Browse { step: usize, folder: bool },
    BrowseImage,
    LoadContext,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum SelectTarget {
    WorkflowProject,
    StepKind(usize),
    SysAction(usize),
    StepProject(usize),
    StepIde(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DropdownTarget {
    Apps(usize),
    Commands(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowMenuState {
    pub index: usize,
    pub rel_at: Point,
    pub menu: MenuState,
}

#[derive(Debug)]
pub struct AliasesPanel {
    pub mode: FormMode,
    pub workflows: Vec<WorkflowAlias>,
    pub search: TextBox,
    pub view: PanelView,
    pub context: FormContext,
    pub custom_icons: HashMap<String, ImageId>,
    pub runs: HashMap<String, RunState>,
    pub error: String,
    pub saving: bool,
    pub running_test: bool,
    pub browsing: bool,
    pub pending_confirm: Option<PendingConfirm>,
    pub(crate) list_scroll: ScrollModel,
    pub(crate) form_scroll: ScrollModel,
    pub(crate) form_content_h: f32,
    pub(crate) selects: HashMap<SelectTarget, SelectState>,
    pub(crate) dropdown: Option<(DropdownTarget, ScrollModel)>,
    pub(crate) row_menu: Option<RowMenuState>,
    pub(crate) pending_context_menu: bool,
    pub(crate) effects: Vec<AliasEffect>,
    pub(crate) focus_first: bool,
}

impl Default for AliasesPanel {
    fn default() -> Self {
        Self::new(FormMode::Workflow)
    }
}

impl AliasesPanel {
    /// A file dialog, a question, a form, a test run or a save belongs to the panel.
    pub fn is_busy(&self) -> bool {
        self.browsing
            || self.saving
            || self.running_test
            || self.pending_confirm.is_some()
            || !matches!(self.view, PanelView::List)
    }

    pub fn new(mode: FormMode) -> Self {
        Self {
            mode,
            workflows: Vec::new(),
            search: TextBox::new(),
            view: PanelView::List,
            context: FormContext::default(),
            custom_icons: HashMap::new(),
            runs: HashMap::new(),
            error: String::new(),
            saving: false,
            running_test: false,
            browsing: false,
            pending_confirm: None,
            list_scroll: ScrollModel::default(),
            form_scroll: ScrollModel::default(),
            form_content_h: 0.0,
            selects: HashMap::new(),
            dropdown: None,
            row_menu: None,
            pending_context_menu: false,
            effects: Vec::new(),
            focus_first: false,
        }
    }

    pub fn size_dip(&self) -> (i32, i32) {
        let w = if self.mode == FormMode::Alias { 420 } else { 440 };
        let h = match &self.view {
            PanelView::List if self.workflows.is_empty() => 160,
            PanelView::List => {
                let rows = filter_workflows(&self.workflows, self.search.text()).len().min(6);
                (144 + rows as i32 * 52).clamp(220, 460)
            }
            PanelView::ConfirmDelete(_) | PanelView::ConfirmRun(_) => 154,
            PanelView::Form(_) => 540,
        };
        (w, if self.pending_confirm.is_some() { h.max(180) } else { h })
    }

    pub fn take_effects(&mut self) -> Vec<AliasEffect> {
        std::mem::take(&mut self.effects)
    }

    pub fn is_scrolling(&self) -> bool {
        self.list_scroll.is_moving()
            || self.form_scroll.is_moving()
            || self.dropdown.as_ref().is_some_and(|(_, s)| s.is_moving())
    }

    /// True while unsaved edits or an active delete/save/run-test operation should keep the chat popover open.
    pub fn hold_open(&self) -> bool {
        self.saving
            || self.browsing
            || self.running_test
            || matches!(&self.view, PanelView::Form(form) if form.is_dirty())
    }

    pub fn open_row_menu(&mut self, index: usize, rel_at: Point) {
        if index < self.workflows.len() {
            self.row_menu =
                Some(RowMenuState { index, rel_at, menu: MenuState { open: Vec::new(), highlight: Some(0) } });
        }
    }

    /// Queues keyboard context-menu activation (`Shift+F10` / `Apps`) on whichever row has focus.
    pub fn trigger_context_menu(&mut self) {
        if matches!(self.view, PanelView::List) && !self.workflows.is_empty() && self.row_menu.is_none() {
            self.pending_context_menu = true;
        }
    }

    pub fn set_workflows(&mut self, list: Vec<WorkflowAlias>) {
        self.workflows = list;
    }

    pub fn set_context(&mut self, ctx: FormContext) {
        self.context = ctx;
    }

    pub fn open_list(&mut self) {
        self.view = PanelView::List;
        self.error.clear();
        self.selects.clear();
        self.dropdown = None;
        self.row_menu = None;
        self.pending_context_menu = false;
        self.effects.push(AliasEffect::LoadContext);
    }

    pub fn open_new(&mut self) {
        self.open_form(AliasForm::new(self.mode));
    }

    pub fn open_template(&mut self, name: &str, types: &[StepType]) {
        self.open_form(AliasForm::from_template(name, types, self.mode));
    }

    pub fn open_edit(&mut self, wf: WorkflowAlias) {
        self.open_form(AliasForm::from_workflow(wf, self.mode));
    }

    fn open_form(&mut self, form: AliasForm) {
        self.error.clear();
        self.selects.clear();
        self.dropdown = None;
        self.row_menu = None;
        self.pending_context_menu = false;
        self.form_scroll = ScrollModel::default();
        self.form_content_h = 0.0;
        self.focus_first = true;
        self.view = PanelView::Form(Box::new(form));
        self.effects.push(AliasEffect::LoadContext);
    }

    pub fn set_browse_result(&mut self, step: usize, target: Option<String>) {
        self.browsing = false;
        if let PanelView::Form(form) = &mut self.view {
            if let Some(path) = target.filter(|s| !s.is_empty()) {
                if let Some(draft) = form.steps.get_mut(step) {
                    draft.target = TextBox::from_text(&path);
                }
            }
        }
    }

    pub fn set_image_result(&mut self, res: Result<Option<String>, String>) {
        self.browsing = false;
        if let PanelView::Form(form) = &mut self.view {
            match res {
                Ok(Some(data_url)) => {
                    form.set_icon(&data_url);
                }
                Ok(None) => {}
                Err(e) => form.icon_error = e,
            }
        }
    }

    pub fn set_save_result(&mut self, res: Result<(), String>) {
        self.saving = false;
        match res {
            Ok(()) => {
                self.selects.clear();
                self.dropdown = None;
                self.view = PanelView::List;
            }
            Err(e) => {
                if let PanelView::Form(form) = &mut self.view {
                    form.server_error = e;
                }
            }
        }
    }

    pub fn set_delete_result(&mut self, res: Result<(), String>) {
        self.saving = false;
        match res {
            Ok(()) => self.view = PanelView::List,
            Err(e) => self.error = e,
        }
    }

    pub fn set_run_progress(&mut self, id: &str, text: String) {
        self.runs.insert(id.to_string(), RunState::Running(Some(text.clone())));
        if self.running_test {
            if let PanelView::Form(form) = &mut self.view {
                form.run_result = text;
            }
        }
    }

    pub fn set_run_confirm(&mut self, id: &str, wf_name: String, prompt: WorkflowConfirmPrompt) {
        self.pending_confirm = Some(PendingConfirm { id: id.to_string(), wf_name, prompt });
    }

    pub fn set_run_result(&mut self, id: &str, res: Result<String, String>) {
        if self.pending_confirm.as_ref().is_some_and(|c| c.id == id) {
            self.pending_confirm = None;
        }
        let state = match res {
            Ok(_) => RunState::Success,
            Err(e) => RunState::Failed(e),
        };
        self.runs.insert(id.to_string(), state);
    }

    pub fn set_test_result(&mut self, id: &str, res: Result<String, String>) {
        if self.pending_confirm.as_ref().is_some_and(|c| c.id == id) {
            self.pending_confirm = None;
        }
        self.running_test = false;
        if let PanelView::Form(form) = &mut self.view {
            form.run_result = match res {
                Ok(msg) if !msg.trim().is_empty() => msg,
                Ok(_) => tr("Alias finished").to_string(),
                Err(e) => e,
            };
        }
    }

    pub fn escape(&mut self) -> bool {
        if self.row_menu.take().is_some() {
            return true;
        }
        if let Some(c) = self.pending_confirm.take() {
            self.effects.push(AliasEffect::ConfirmStep { id: c.id, approved: false });
            return true;
        }
        if self.saving || self.browsing || self.running_test {
            return true;
        }
        if self.selects.values().any(|s| s.open) || self.dropdown.is_some() {
            self.selects.values_mut().for_each(SelectState::close);
            self.dropdown = None;
            return true;
        }
        match self.view {
            PanelView::Form(_) | PanelView::ConfirmDelete(_) | PanelView::ConfirmRun(_) => {
                self.view = PanelView::List;
                self.error.clear();
                true
            }
            PanelView::List => false,
        }
    }

    /// Paints the panel into `rect`; returns true when internal state changed and another pass is due.
    pub fn paint<A: Clone>(&mut self, ui: &mut Ui<'_, A>, rect: Rect, noop: A) -> bool {
        let k = Palette::of(ui);
        ui.set_static_carets(true);
        if ui.events().iter().any(|e| matches!(e, UiEvent::Escape)) {
            if !self.escape() {
                self.effects.push(AliasEffect::Close);
            }
            return true;
        }
        if self.is_dropdown_list() {
            return self.paint_dropdown(ui, rect, &noop);
        }
        let inner = Rect::new(rect.x + PAD, rect.y + PAD, (rect.w - 2.0 * PAD).max(0.0), (rect.h - 2.0 * PAD).max(0.0));
        if self.pending_confirm.is_some() {
            return self.paint_pending_confirm(ui, &k, inner, &noop);
        }
        match &self.view {
            PanelView::List => self.paint_list(ui, &k, rect, inner, &noop),
            PanelView::ConfirmDelete(idx) => {
                let idx = *idx;
                self.paint_confirm(ui, &k, inner, &noop, idx, true)
            }
            PanelView::ConfirmRun(idx) => {
                let idx = *idx;
                self.paint_confirm(ui, &k, inner, &noop, idx, false)
            }
            PanelView::Form(_) => self.paint_form(ui, &k, rect, inner, &noop),
        }
    }

    pub(crate) fn draw_icon<A: Clone>(
        &self,
        ui: &mut Ui<'_, A>,
        icon: &str,
        r: Rect,
        size: f32,
        color: echo_ui::Color,
    ) {
        if let Some(id) = self.custom_icons.get(icon) {
            let box_ = Rect::new(r.x + (r.w - size) / 2.0, r.y + (r.h - size) / 2.0, size, size);
            ui.clip(box_, 4.0, |ui| ui.image(*id, box_));
        } else {
            alias_icons::draw_preset(ui, icon, r, size, color);
        }
    }

    pub(super) fn paint_row_menu<A: Clone>(
        &mut self,
        ui: &mut Ui<'_, A>,
        bounds: Rect,
        noop: &A,
    ) -> Option<Option<(usize, RowMenuAction)>> {
        let mut state = self.row_menu.take()?;
        if state.index >= self.workflows.len() {
            return Some(None);
        }
        let at = Point::new(bounds.x + state.rel_at.x, bounds.y + state.rel_at.y);
        let items = style::row_menu_items(noop);
        match ui.context_menu("alias-row-menu", at, bounds, &items, &mut state.menu) {
            MenuOutcome::None => {
                self.row_menu = Some(state);
                None
            }
            MenuOutcome::Close => Some(None),
            MenuOutcome::Activate(_) => {
                Some(style::row_menu_action(state.menu.highlight).map(|act| (state.index, act)))
            }
        }
    }
}

pub fn sample_panel(mode: FormMode) -> AliasesPanel {
    use echo_core::{
        projects::IdeFound,
        slash::{AppItem, ProjectItem},
        workflows::WorkflowStep,
    };
    let mut panel = AliasesPanel::new(mode);
    let sample_wf = WorkflowAlias {
        id: "wf_sample".into(),
        name: if language() == Language::Uk { "Робочий режим" } else { "Work mode" }.into(),
        alias: "work".into(),
        description: if language() == Language::Uk {
            "IDE, браузер і термінал"
        } else {
            "IDE, browser and terminal"
        }
        .into(),
        icon: "rocket".into(),
        project_path: r"D:\Code\site".into(),
        steps: vec![
            WorkflowStep {
                kind: StepType::Command,
                target: "git pull".into(),
                working_dir: r"D:\Code\site".into(),
                ..Default::default()
            },
            WorkflowStep { kind: StepType::App, target: "code".into(), delay_ms: 500, ..Default::default() },
        ],
        ..Default::default()
    };
    panel.workflows = vec![sample_wf.clone()];
    panel.context = FormContext {
        projects: vec![ProjectItem { name: "Website".into(), path: r"D:\Code\site".into(), kind: "Node/TS".into() }],
        ides: vec![IdeFound { slug: "code".into(), name: "VS Code".into(), path: String::new() }],
        apps: vec![AppItem { slug: "code".into(), name: "Visual Studio Code".into(), ..Default::default() }],
        commands: echo_core::slash::default_catalog(),
    };
    let mut form = AliasForm::from_workflow(sample_wf, mode);
    form.expanded_step = Some(0);
    if mode == FormMode::Alias {
        form.advanced_open = false;
    }
    panel.view = PanelView::Form(Box::new(form));
    panel
}

#[cfg(test)]
fn sample_panel_with_menu(mode: FormMode) -> AliasesPanel {
    let mut panel = AliasesPanel::new(mode);
    panel.workflows = vec![
        WorkflowAlias {
            id: "s1".into(),
            name: "Visual Studio Code".into(),
            alias: "code".into(),
            icon: "code".into(),
            ..Default::default()
        },
        WorkflowAlias {
            id: "s2".into(),
            name: "Clean temp".into(),
            alias: "clean".into(),
            icon: "terminal".into(),
            ..Default::default()
        },
    ];
    panel.open_row_menu(0, Point::new(140.0, if mode == FormMode::Alias { 68.0 } else { 96.0 }));
    panel
}
