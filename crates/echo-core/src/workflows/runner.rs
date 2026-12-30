use super::progress::{build_progress, format_final_message, WorkflowProgress};
use super::result::workflow_action_result_for_lang;
use super::steps::{
    effective_delay, finish_step, pick, prepare_step, CommandRequest, PreparedStep, SpeakStatus,
    StepAction, StepOutcome, StepPos, SysAction,
};
use super::store::{OnWorkflowsChange, ReservedProvider, WorkflowStore};
use super::types::{
    ActionResult, ExecStatus, StepType, TerminalExecResult, WorkflowAlias, WorkflowError,
    WorkflowRunResult, WorkflowStep, WorkflowStepResult,
};
use crate::i18n::{language, Language};
use crate::slash::{Action as SlashAction, RunContext};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum RunStep {
    Execute {
        step_idx: usize,
        total: usize,
        step: WorkflowStep,
        action: StepAction,
    },
    Confirm {
        step_idx: usize,
        total: usize,
        step: WorkflowStep,
        prompt: String,
        is_command: bool,
    },
    Immediate {
        step_idx: usize,
        total: usize,
        step: WorkflowStep,
        result: WorkflowStepResult,
    },
    Wait {
        step_idx: usize,
        total: usize,
        duration_ms: u64,
    },
    Finished(WorkflowRunResult),
    Cancelled,
}

pub type TerminalStartHook<'a> = &'a mut dyn FnMut(&str, &str);
pub type TerminalDoneHook<'a> = &'a mut dyn FnMut(&str, &TerminalExecResult);
pub type StepStartHook<'a> = &'a mut dyn FnMut(&WorkflowProgress);
pub type ConfirmHook<'a> = &'a mut dyn FnMut(usize, usize, &WorkflowStep, &str, bool) -> bool;
pub type ProgressCallback<'a> = &'a mut dyn FnMut(usize, usize, &WorkflowStep, Option<&str>);

#[derive(Default)]
pub struct WorkflowHooks<'a> {
    pub on_terminal_start: Option<TerminalStartHook<'a>>,
    pub on_terminal_done: Option<TerminalDoneHook<'a>>,
    pub on_step_start: Option<StepStartHook<'a>>,
    pub on_confirm: Option<ConfirmHook<'a>>,
}

pub trait WorkflowBackend {
    fn now_ms(&self) -> i64 {
        0
    }
    fn is_cancelled(&self) -> bool {
        false
    }
    fn run_slash(&mut self, action: &SlashAction, raw_cmd: &str) -> Result<Option<ActionResult>, String>;
    fn open_project_path(&mut self, path: &str, ide_or_args: &str) -> Result<(), String>;
    fn open_folder(&mut self, path: &str) -> Result<(), String>;
    fn speak(&mut self, phrase: &str) -> Result<(), String>;
    fn speak_step(&mut self, phrase: &str) -> Result<SpeakStatus, String> {
        self.speak(phrase).map(|()| SpeakStatus::Spoken)
    }
    fn run_sys_action(&mut self, action: SysAction) -> Result<(), String>;
    fn run_command(&mut self, req: &CommandRequest) -> Result<TerminalExecResult, String>;
    fn sleep_ms(&mut self, _ms: u64) -> bool {
        !self.is_cancelled()
    }
}

enum RunPhase {
    Ready,
    AwaitingConfirm {
        step_idx: usize,
        step: WorkflowStep,
        prompt: String,
        is_command: bool,
    },
    AwaitingStep {
        step_idx: usize,
        step: WorkflowStep,
        raw_cmd: String,
        default_ok_msg: String,
    },
    AwaitingDelay {
        step_idx: usize,
        duration_ms: u64,
    },
    Done,
}

pub struct WorkflowRun {
    wf: WorkflowAlias,
    lang: Language,
    start_ms: i64,
    next_step: usize,
    step_results: Vec<WorkflowStepResult>,
    final_result: Option<ActionResult>,
    overall_success: bool,
    interrupt_msg: String,
    cancelled: bool,
    phase: RunPhase,
    exec_seq: u64,
    confirmed_step: Option<usize>,
}

impl WorkflowRun {
    pub fn start(wf: WorkflowAlias, start_ms: i64, lang: Language) -> Self {
        Self {
            wf,
            lang,
            start_ms,
            next_step: 0,
            step_results: Vec::new(),
            final_result: None,
            overall_success: true,
            interrupt_msg: String::new(),
            cancelled: false,
            phase: RunPhase::Ready,
            exec_seq: 0,
            confirmed_step: None,
        }
    }

    pub fn confirm(&mut self, approved: bool) -> bool {
        if !matches!(self.phase, RunPhase::AwaitingConfirm { .. }) {
            return false;
        }
        let RunPhase::AwaitingConfirm { step_idx, step, is_command, .. } =
            std::mem::replace(&mut self.phase, RunPhase::Ready)
        else {
            return false;
        };
        if !approved {
            self.overall_success = false;
            self.step_results.push(WorkflowStepResult {
                step_idx,
                kind: step.kind,
                target: step.target,
                success: false,
                message: pick(self.lang, "Cancelled by user", "Скасовано користувачем"),
                status: Some(ExecStatus::Stopped),
            });
            self.interrupt_msg = stopped_msg(self.lang, &self.wf.name, step_idx + 1);
            self.next_step = step_idx + 1;
            self.phase = RunPhase::Done;
            return true;
        }
        if is_command {
            self.confirmed_step = Some(step_idx);
            self.phase = RunPhase::Ready;
        } else {
            let delay = effective_delay(&step);
            self.step_results.push(WorkflowStepResult {
                step_idx,
                kind: step.kind,
                target: step.target,
                success: true,
                message: pick(self.lang, "Confirmed", "Підтверджено"),
                status: None,
            });
            if delay > 0 {
                self.phase = RunPhase::AwaitingDelay { step_idx, duration_ms: delay };
            } else {
                self.next_step = step_idx + 1;
                self.phase = RunPhase::Ready;
            }
        }
        true
    }

    pub fn cancel(&mut self) {
        self.cancelled = true;
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    pub fn next_action(&mut self, now_ms: i64, ctx: &RunContext<'_>) -> RunStep {
        if self.cancelled {
            return RunStep::Cancelled;
        }
        let total = self.wf.steps.len();
        match &self.phase {
            RunPhase::AwaitingDelay { step_idx, duration_ms } => {
                return RunStep::Wait {
                    step_idx: *step_idx,
                    total,
                    duration_ms: *duration_ms,
                };
            }
            RunPhase::Done => return RunStep::Finished(self.build_result(now_ms)),
            RunPhase::AwaitingConfirm { step_idx, step, prompt, is_command } => {
                return RunStep::Confirm {
                    step_idx: *step_idx,
                    total,
                    step: step.clone(),
                    prompt: prompt.clone(),
                    is_command: *is_command,
                };
            }
            RunPhase::AwaitingStep { step_idx, step, .. } => {
                return RunStep::Immediate {
                    step_idx: *step_idx,
                    total,
                    step: step.clone(),
                    result: WorkflowStepResult {
                        step_idx: *step_idx,
                        kind: step.kind.clone(),
                        target: step.target.clone(),
                        success: false,
                        message: pick(self.lang, "Step is still pending", "Крок ще виконується"),
                        status: None,
                    },
                };
            }
            RunPhase::Ready => {}
        }

        if !self.interrupt_msg.is_empty() || self.next_step >= total {
            self.phase = RunPhase::Done;
            return RunStep::Finished(self.build_result(now_ms));
        }

        let step_idx = self.next_step;
        let step = self.wf.steps[step_idx].clone();
        let already_confirmed = self.confirmed_step.take() == Some(step_idx);
        let pos = StepPos { wf_id: &self.wf.id, step_idx, now_ms, confirmed: already_confirmed };
        match prepare_step(self.lang, pos, &step, &mut self.exec_seq, ctx) {
            PreparedStep::Action { action, raw_cmd, default_ok_msg } => {
                self.phase = RunPhase::AwaitingStep {
                    step_idx,
                    step: step.clone(),
                    raw_cmd,
                    default_ok_msg,
                };
                RunStep::Execute { step_idx, total, step, action }
            }
            PreparedStep::Confirm { prompt, is_command } => {
                self.phase = RunPhase::AwaitingConfirm {
                    step_idx,
                    step: step.clone(),
                    prompt: prompt.clone(),
                    is_command,
                };
                RunStep::Confirm { step_idx, total, step, prompt, is_command }
            }
            PreparedStep::Immediate { result, final_update } => {
                if let Some(f) = final_update {
                    self.final_result = Some(f);
                }
                if !result.success {
                    self.overall_success = false;
                }
                self.step_results.push(result.clone());
                let delay = effective_delay(&step);
                if delay > 0 {
                    self.phase = RunPhase::AwaitingDelay { step_idx, duration_ms: delay };
                } else {
                    self.next_step = step_idx + 1;
                    self.phase = RunPhase::Ready;
                }
                RunStep::Immediate { step_idx, total, step, result }
            }
        }
    }

    pub fn complete_delay(&mut self) {
        if let RunPhase::AwaitingDelay { step_idx, .. } = self.phase {
            self.next_step = step_idx + 1;
            self.phase = RunPhase::Ready;
        }
    }

    pub fn complete_step(&mut self, outcome: StepOutcome) -> Option<WorkflowStepResult> {
        if !matches!(self.phase, RunPhase::AwaitingStep { .. }) {
            return None;
        }
        let RunPhase::AwaitingStep { step_idx, step, raw_cmd, default_ok_msg } =
            std::mem::replace(&mut self.phase, RunPhase::Ready)
        else {
            return None;
        };

        let (res, final_update) =
            finish_step(self.lang, step_idx, &step, &raw_cmd, &default_ok_msg, outcome);
        if let Some(f) = final_update {
            self.final_result = Some(f);
        }
        if !res.success {
            self.overall_success = false;
        }
        self.step_results.push(res.clone());

        match res.status {
            Some(ExecStatus::Stopped) => {
                self.interrupt_msg = stopped_msg(self.lang, &self.wf.name, step_idx + 1);
                self.next_step = step_idx + 1;
            }
            Some(ExecStatus::Timeout) => {
                self.interrupt_msg = timeout_msg(self.lang, &self.wf.name, step_idx + 1);
                self.next_step = step_idx + 1;
            }
            _ => {
                let delay = effective_delay(&step);
                if delay > 0 {
                    self.phase = RunPhase::AwaitingDelay { step_idx, duration_ms: delay };
                } else {
                    self.next_step = step_idx + 1;
                }
            }
        }
        Some(res)
    }

    fn build_result(&self, now_ms: i64) -> WorkflowRunResult {
        let total = self.wf.steps.len();
        let duration_ms = (now_ms - self.start_ms).max(0);
        let message = format_final_message(
            &self.wf.name,
            total,
            self.overall_success,
            &self.interrupt_msg,
            self.lang,
        );

        WorkflowRunResult {
            workflow_id: self.wf.id.clone(),
            alias: self.wf.alias.clone(),
            success: self.overall_success,
            duration_ms,
            steps: self.step_results.clone(),
            message,
            final_result: self.final_result.clone(),
        }
    }
}

fn stopped_msg(lang: Language, name: &str, step_num: usize) -> String {
    if lang == Language::Uk {
        format!("Воркфлоу {name:?} зупинено користувачем на кроці {step_num}")
    } else {
        format!("Workflow {name:?} stopped by user at step {step_num}")
    }
}

fn timeout_msg(lang: Language, name: &str, step_num: usize) -> String {
    if lang == Language::Uk {
        format!("Воркфлоу {name:?} перервано: перевищено ліміт часу (5 хв) на кроці {step_num}")
    } else {
        format!("Workflow {name:?} interrupted: time limit (5 min) exceeded at step {step_num}")
    }
}

pub struct WorkflowRunner {
    lang: Language,
}

impl Default for WorkflowRunner {
    fn default() -> Self {
        Self { lang: language() }
    }
}

impl WorkflowRunner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_lang(lang: Language) -> Self {
        Self { lang }
    }

    pub fn execute<B: WorkflowBackend>(
        &self,
        wf: &WorkflowAlias,
        ctx: &RunContext<'_>,
        backend: &mut B,
        mut hooks: WorkflowHooks<'_>,
        mut progress: Option<ProgressCallback<'_>>,
    ) -> Result<WorkflowRunResult, WorkflowError> {
        let mut run = WorkflowRun::start(wf.clone(), backend.now_ms(), self.lang);
        let mut started_step: Option<usize> = None;
        loop {
            if backend.is_cancelled() {
                run.cancel();
            }
            match run.next_action(backend.now_ms(), ctx) {
                RunStep::Cancelled => return Err(WorkflowError::Cancelled),
                RunStep::Finished(res) => return Ok(res),
                RunStep::Immediate { step_idx, total, step, result } => {
                    if started_step != Some(step_idx) {
                        started_step = Some(step_idx);
                        if let Some(cb) = hooks.on_step_start.as_deref_mut() {
                            cb(&build_progress(step_idx, total, &step, self.lang));
                        }
                    }
                    if let Some(cb) = progress.as_deref_mut() {
                        let err = (!result.success).then_some(result.message.as_str());
                        cb(step_idx, total, &step, err);
                    }
                }
                RunStep::Confirm { step_idx, total, step, prompt, is_command } => {
                    if started_step != Some(step_idx) {
                        started_step = Some(step_idx);
                        if let Some(cb) = hooks.on_step_start.as_deref_mut() {
                            cb(&build_progress(step_idx, total, &step, self.lang));
                        }
                    }
                    let approved = hooks
                        .on_confirm
                        .as_deref_mut()
                        .is_some_and(|cb| cb(step_idx, total, &step, &prompt, is_command));
                    run.confirm(approved);
                    if !approved {
                        if let Some(cb) = progress.as_deref_mut() {
                            let cancel_msg = pick(self.lang, "Cancelled by user", "Скасовано користувачем");
                            cb(step_idx, total, &step, Some(&cancel_msg));
                        }
                    }
                }
                RunStep::Wait { duration_ms, .. } => {
                    if !backend.sleep_ms(duration_ms) {
                        run.cancel();
                    } else {
                        run.complete_delay();
                    }
                }
                RunStep::Execute { step_idx, total, step, action } => {
                    if started_step != Some(step_idx) {
                        started_step = Some(step_idx);
                        if let Some(cb) = hooks.on_step_start.as_deref_mut() {
                            cb(&build_progress(step_idx, total, &step, self.lang));
                        }
                    }
                    let outcome = dispatch_action(backend, &step, action, &mut hooks);
                    if let Some(result) = run.complete_step(outcome) {
                        if let Some(cb) = progress.as_deref_mut() {
                            let err = (!result.success).then_some(result.message.as_str());
                            cb(step_idx, total, &step, err);
                        }
                    }
                }
            }
        }
    }

    pub fn execute_step<B: WorkflowBackend>(
        &self,
        step: &WorkflowStep,
        ctx: &RunContext<'_>,
        backend: &mut B,
    ) -> WorkflowStepResult {
        let wf = WorkflowAlias { steps: vec![step.clone()], ..WorkflowAlias::default() };
        let mut run = WorkflowRun::start(wf, backend.now_ms(), self.lang);
        let mut hooks = WorkflowHooks::default();
        match run.next_action(backend.now_ms(), ctx) {
            RunStep::Immediate { result, .. } => result,
            RunStep::Execute { action, .. } => {
                let outcome = dispatch_action(backend, step, action, &mut hooks);
                run.complete_step(outcome).unwrap_or_else(|| WorkflowStepResult {
                    step_idx: 0,
                    kind: step.kind.clone(),
                    target: step.target.clone(),
                    success: false,
                    message: String::new(),
                    status: None,
                })
            }
            _ => WorkflowStepResult::default(),
        }
    }
}

fn dispatch_action<B: WorkflowBackend>(
    backend: &mut B,
    step: &WorkflowStep,
    action: StepAction,
    hooks: &mut WorkflowHooks<'_>,
) -> StepOutcome {
    match action {
        StepAction::Slash(slash_action) => {
            let raw = if step.kind == StepType::EchoCmd {
                let trimmed = step.target.trim();
                if trimmed.starts_with('/') {
                    trimmed.to_string()
                } else {
                    format!("/{trimmed}")
                }
            } else {
                match &slash_action {
                    SlashAction::OpenBrowser { url: Some(u) } => u.clone(),
                    SlashAction::LaunchTarget { target, .. } => target.clone(),
                    _ => step.target.clone(),
                }
            };
            match backend.run_slash(&slash_action, &raw) {
                Ok(res) if step.kind == StepType::EchoCmd => StepOutcome::EchoCmd(res),
                Ok(_) => StepOutcome::Ok(None),
                Err(e) => StepOutcome::Err(e),
            }
        }
        StepAction::OpenProjectPath { path, ide_or_args } => {
            match backend.open_project_path(&path, &ide_or_args) {
                Ok(()) => StepOutcome::Ok(None),
                Err(e) => StepOutcome::Err(e),
            }
        }
        StepAction::OpenFolder { path } => match backend.open_folder(&path) {
            Ok(()) => StepOutcome::Ok(None),
            Err(e) => StepOutcome::Err(e),
        },
        StepAction::Speak { phrase } => match backend.speak_step(&phrase) {
            Ok(SpeakStatus::Spoken) => StepOutcome::Ok(None),
            Ok(SpeakStatus::Skipped(note)) => StepOutcome::SpeakSkipped(note),
            Err(e) => StepOutcome::Err(e),
        },
        StepAction::System(sys) => match backend.run_sys_action(sys) {
            Ok(()) => StepOutcome::Ok(None),
            Err(e) => StepOutcome::Err(e),
        },
        StepAction::RunCommand(req) => {
            if let Some(cb) = hooks.on_terminal_start.as_deref_mut() {
                cb(&req.exec_id, &req.command);
            }
            match backend.run_command(&req) {
                Ok(exec_res) => {
                    if let Some(cb) = hooks.on_terminal_done.as_deref_mut() {
                        cb(&req.exec_id, &exec_res);
                    }
                    StepOutcome::Command(exec_res)
                }
                Err(err) => {
                    if let Some(cb) = hooks.on_terminal_done.as_deref_mut() {
                        cb(
                            &req.exec_id,
                            &TerminalExecResult {
                                exec_id: req.exec_id.clone(),
                                exit_code: 1,
                                duration_ms: 0,
                                success: false,
                                status: ExecStatus::Done,
                                output: vec![err.clone()],
                            },
                        );
                    }
                    StepOutcome::Err(err)
                }
            }
        }
    }
}

pub struct WorkflowService {
    store: WorkflowStore,
    runner: WorkflowRunner,
}

impl WorkflowService {
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self::open(crate::paths::workflows_path(data_dir))
    }

    pub fn open(storage_file: PathBuf) -> Self {
        Self {
            store: WorkflowStore::open(storage_file),
            runner: WorkflowRunner::new(),
        }
    }

    pub fn in_memory() -> Self {
        Self {
            store: WorkflowStore::in_memory(),
            runner: WorkflowRunner::new(),
        }
    }

    pub fn with_lang(mut self, lang: Language) -> Self {
        self.runner = WorkflowRunner::with_lang(lang);
        self
    }

    pub fn set_reserved_provider(&mut self, provider: ReservedProvider) {
        self.store.set_reserved_provider(provider);
    }

    pub fn set_on_change(&mut self, cb: OnWorkflowsChange) {
        self.store.set_on_change(cb);
    }

    pub fn get_workflows(&self) -> Vec<WorkflowAlias> {
        self.store.get_workflows()
    }

    pub fn get_workflow(&self, id_or_alias: &str) -> Option<WorkflowAlias> {
        self.store.get_workflow(id_or_alias)
    }

    pub fn save_workflow(&mut self, wf: WorkflowAlias) -> Result<(), WorkflowError> {
        self.store.save_workflow_for_lang(wf, self.runner.lang)
    }

    pub fn delete_workflow(&mut self, id: &str) -> Result<(), WorkflowError> {
        self.store.delete_workflow(id)
    }

    pub fn slash_items(&self) -> Vec<crate::slash::WorkflowItem> {
        self.store.slash_items()
    }

    pub fn catalog_flows(&self) -> Vec<crate::resolve::CatalogFlow> {
        self.store.catalog_flows()
    }

    pub fn execute<B: WorkflowBackend>(
        &self,
        id_or_alias: &str,
        ctx: &RunContext<'_>,
        backend: &mut B,
        hooks: WorkflowHooks<'_>,
        progress: Option<ProgressCallback<'_>>,
    ) -> Result<WorkflowRunResult, WorkflowError> {
        let wf = self
            .store
            .get_workflow(id_or_alias)
            .ok_or_else(|| WorkflowError::NotFound(id_or_alias.to_string()))?;
        self.runner.execute(&wf, ctx, backend, hooks, progress)
    }

    pub fn execute_action<B: WorkflowBackend>(
        &self,
        action_id: &str,
        id_or_alias: &str,
        ctx: &RunContext<'_>,
        backend: &mut B,
        hooks: WorkflowHooks<'_>,
        progress: Option<ProgressCallback<'_>>,
    ) -> Result<ActionResult, WorkflowError> {
        let wf = self
            .store
            .get_workflow(id_or_alias)
            .ok_or_else(|| WorkflowError::NotFound(id_or_alias.to_string()))?;
        let res = self.runner.execute(&wf, ctx, backend, hooks, progress)?;
        Ok(workflow_action_result_for_lang(
            action_id,
            &wf,
            &res,
            self.runner.lang,
        ))
    }
}
