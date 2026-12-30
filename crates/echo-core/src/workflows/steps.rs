use super::types::{
    ActionResult, ExecStatus, StepType, TerminalExecResult, WorkflowStep, WorkflowStepResult,
    COMMAND_TIMEOUT_MS,
};
use crate::commands::slash::parse_whitelist_args;
use crate::commands::Validated;
use crate::i18n::Language;
use crate::slash::{resolve_app, run as run_slash_cmd, Action as SlashAction, ProjectItem, RunContext};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SysAction {
    LockWorkstation,
    OpenTaskManager,
    OpenSettingsUri { uri: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CommandRequest {
    pub exec_id: String,
    pub command: String,
    pub working_dir: String,
    pub timeout_ms: u64,
    pub whitelisted: Option<Validated>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StepAction {
    Slash(SlashAction),
    OpenProjectPath { path: String, ide_or_args: String },
    OpenFolder { path: String },
    Speak { phrase: String },
    System(SysAction),
    RunCommand(CommandRequest),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SpeakStatus {
    Spoken,
    Skipped(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum StepOutcome {
    Ok(Option<String>),
    SpeakSkipped(String),
    Err(String),
    EchoCmd(Option<ActionResult>),
    Command(TerminalExecResult),
}

pub(super) enum PreparedStep {
    Action {
        action: StepAction,
        raw_cmd: String,
        default_ok_msg: String,
    },
    Confirm {
        prompt: String,
        is_command: bool,
    },
    Immediate {
        result: WorkflowStepResult,
        final_update: Option<ActionResult>,
    },
}

pub fn default_slash_action_result(action: &SlashAction) -> Option<ActionResult> {
    if let SlashAction::Calc { expression, result } = action {
        let mut data = serde_json::Map::new();
        data.insert("expression".into(), serde_json::Value::String(expression.clone()));
        let msg = if let Some(calc) = result {
            data.insert("result".into(), serde_json::json!(calc.value));
            data.insert("formatted".into(), serde_json::Value::String(calc.formatted.clone()));
            format!("{} = {}", calc.expression, calc.formatted)
        } else {
            format!("Calculator: {expression}")
        };
        return Some(ActionResult::widget(
            "calc",
            "calculator",
            serde_json::Value::Object(data),
            msg,
        ));
    }
    None
}

pub(super) fn pick(lang: Language, en: &str, uk: &str) -> String {
    if lang == Language::Uk { uk } else { en }.to_string()
}

pub(super) fn effective_delay(step: &WorkflowStep) -> u64 {
    if step.delay_ms <= 0 {
        if step.kind == StepType::Delay {
            1000
        } else {
            0
        }
    } else {
        u64::try_from(step.delay_ms).unwrap_or(0)
    }
}

fn find_project<'a>(projects: &'a [ProjectItem], query: &str) -> Option<&'a ProjectItem> {
    let clean = query.trim().to_lowercase();
    if clean.is_empty() {
        return None;
    }
    projects
        .iter()
        .find(|p| p.name.to_lowercase() == clean || p.path.to_lowercase() == clean)
        .or_else(|| projects.iter().find(|p| p.name.to_lowercase().contains(&clean)))
}

fn validate_whitelisted_command(cmd_str: &str, ctx: &RunContext<'_>) -> Option<Validated> {
    let cfg = ctx.config?;
    let mut words = cmd_str.split_whitespace();
    let first = words.next()?;
    let def = cfg.get(first)?;
    let rest: Vec<&str> = words.collect();
    let args = parse_whitelist_args(def, &rest);
    cfg.validate(first, &args).ok()
}

/// Where in a run the step stands.
#[derive(Clone, Copy)]
pub(super) struct StepPos<'a> {
    pub wf_id: &'a str,
    pub step_idx: usize,
    pub now_ms: i64,
    /// The user has already allowed this protected command.
    pub confirmed: bool,
}

pub(super) fn prepare_step(
    lang: Language,
    pos: StepPos<'_>,
    step: &WorkflowStep,
    exec_seq: &mut u64,
    ctx: &RunContext<'_>,
) -> PreparedStep {
    let StepPos { wf_id, step_idx, now_ms, confirmed: already_confirmed } = pos;
    let base_res = |success: bool, message: String| WorkflowStepResult {
        step_idx,
        kind: step.kind.clone(),
        target: step.target.clone(),
        success,
        message,
        status: None,
    };

    match &step.kind {
        StepType::App => prepare_app(lang, step, ctx),
        StepType::Url => prepare_url(lang, step),
        StepType::Project => prepare_project(lang, step, ctx),
        StepType::Folder => {
            let folder = step.target.trim().to_string();
            let ok_msg = if lang == Language::Uk {
                format!("Відкрито папку: {folder}")
            } else {
                format!("Opened folder: {folder}")
            };
            PreparedStep::Action {
                action: StepAction::OpenFolder { path: folder },
                raw_cmd: step.target.clone(),
                default_ok_msg: ok_msg,
            }
        }
        StepType::Speak => {
            let phrase = step.target.trim().to_string();
            let ok_msg = if lang == Language::Uk {
                format!("Озвучено: {phrase}")
            } else {
                format!("Spoken: {phrase}")
            };
            PreparedStep::Action {
                action: StepAction::Speak { phrase },
                raw_cmd: step.target.clone(),
                default_ok_msg: ok_msg,
            }
        }
        StepType::SysAction => prepare_sys_action(lang, step, &base_res),
        StepType::Confirm => {
            let text = step.target.trim();
            let prompt = if text.is_empty() {
                pick(lang, "Continue?", "Продовжити?")
            } else {
                text.to_string()
            };
            PreparedStep::Confirm { prompt, is_command: false }
        }
        StepType::Delay => {
            let msg = if lang == Language::Uk {
                format!("Пауза {} мс", step.delay_ms)
            } else {
                format!("Pause {} ms", step.delay_ms)
            };
            PreparedStep::Immediate { result: base_res(true, msg), final_update: None }
        }
        StepType::Command => {
            let cmd_str = step.target.trim().to_string();
            if cmd_str.is_empty() {
                return PreparedStep::Immediate {
                    result: base_res(false, pick(lang, "empty command", "порожня команда")),
                    final_update: None,
                };
            }
            let whitelisted = validate_whitelisted_command(&cmd_str, ctx);
            if !already_confirmed && whitelisted.as_ref().is_some_and(|v| v.requires_confirm) {
                return PreparedStep::Confirm {
                    prompt: pick(
                        lang,
                        "This command requires your permission before running",
                        "Команда вимагає дозволу користувача перед виконанням",
                    ),
                    is_command: true,
                };
            }
            *exec_seq += 1;
            let wf_tag = if wf_id.is_empty() { "wf" } else { wf_id };
            let exec_id = format!("{wf_tag}-{step_idx}-{now_ms}-{}", *exec_seq);
            PreparedStep::Action {
                action: StepAction::RunCommand(CommandRequest {
                    exec_id,
                    command: cmd_str,
                    working_dir: step.working_dir.trim().to_string(),
                    timeout_ms: COMMAND_TIMEOUT_MS,
                    whitelisted,
                }),
                raw_cmd: step.target.clone(),
                default_ok_msg: String::new(),
            }
        }
        StepType::EchoCmd => prepare_echo_cmd(lang, step, ctx, &base_res),
        StepType::Unknown(kind) => {
            let msg = if lang == Language::Uk {
                format!("невідомий тип кроку: {kind}")
            } else {
                format!("unknown step type: {kind}")
            };
            PreparedStep::Immediate { result: base_res(false, msg), final_update: None }
        }
    }
}

fn prepare_app(lang: Language, step: &WorkflowStep, ctx: &RunContext<'_>) -> PreparedStep {
    if let Some(app) = resolve_app(ctx.apps, &step.target) {
        let ok_msg = if lang == Language::Uk {
            format!("Запущено додаток {}", step.target)
        } else {
            format!("Launched app {}", step.target)
        };
        return PreparedStep::Action {
            action: StepAction::Slash(SlashAction::LaunchApp {
                slug: app.slug.clone(),
                args: step.args.clone(),
            }),
            raw_cmd: step.target.clone(),
            default_ok_msg: ok_msg,
        };
    }
    let ok_msg = if lang == Language::Uk {
        format!("Запущено {}", step.target)
    } else {
        format!("Launched {}", step.target)
    };
    PreparedStep::Action {
        action: StepAction::Slash(SlashAction::LaunchTarget {
            target: step.target.clone(),
            args: step.args.clone(),
        }),
        raw_cmd: step.target.clone(),
        default_ok_msg: ok_msg,
    }
}

fn prepare_url(lang: Language, step: &WorkflowStep) -> PreparedStep {
    let trimmed = step.target.trim();
    let target_url = if !trimmed.contains("://") && !trimmed.starts_with("www.") {
        format!("https://{trimmed}")
    } else {
        trimmed.to_string()
    };
    let ok_msg = if lang == Language::Uk {
        format!("Відкрито URL {target_url}")
    } else {
        format!("Opened URL {target_url}")
    };
    PreparedStep::Action {
        action: StepAction::Slash(SlashAction::OpenBrowser { url: Some(target_url) }),
        raw_cmd: step.target.clone(),
        default_ok_msg: ok_msg,
    }
}

fn prepare_project(lang: Language, step: &WorkflowStep, ctx: &RunContext<'_>) -> PreparedStep {
    if let Some(proj) = find_project(ctx.projects, &step.target) {
        let ide = if step.args.trim().is_empty() {
            None
        } else {
            Some(step.args.trim().to_string())
        };
        let ok_msg = if lang == Language::Uk {
            format!("Відкрито проєкт {}", proj.name)
        } else {
            format!("Opened project {}", proj.name)
        };
        return PreparedStep::Action {
            action: StepAction::Slash(SlashAction::OpenProject {
                name: proj.name.clone(),
                path: proj.path.clone(),
                ide,
            }),
            raw_cmd: step.target.clone(),
            default_ok_msg: ok_msg,
        };
    }
    let ok_msg = if lang == Language::Uk {
        format!("Відкрито {}", step.target)
    } else {
        format!("Opened {}", step.target)
    };
    PreparedStep::Action {
        action: StepAction::OpenProjectPath {
            path: step.target.clone(),
            ide_or_args: step.args.clone(),
        },
        raw_cmd: step.target.clone(),
        default_ok_msg: ok_msg,
    }
}

fn prepare_sys_action(
    lang: Language,
    step: &WorkflowStep,
    base_res: &dyn Fn(bool, String) -> WorkflowStepResult,
) -> PreparedStep {
    let act = step.target.trim().to_lowercase();
    let (sys, ok_msg) = if act == "lock" || act == "блокування" {
        (SysAction::LockWorkstation, pick(lang, "Computer locked", "Комп'ютер заблоковано"))
    } else if act == "taskmgr" || act == "диспетчер" {
        (SysAction::OpenTaskManager, pick(lang, "Opened Task Manager", "Відкрито Диспетчер завдань"))
    } else if let Some(rest) = act.strip_prefix("settings:") {
        let uri = format!("ms-settings:{rest}");
        let msg = if lang == Language::Uk {
            format!("Відкрито параметри: {uri}")
        } else {
            format!("Opened settings: {uri}")
        };
        (SysAction::OpenSettingsUri { uri }, msg)
    } else {
        let msg = if lang == Language::Uk {
            format!("невідома системна дія: {}", step.target)
        } else {
            format!("unknown system action: {}", step.target)
        };
        return PreparedStep::Immediate { result: base_res(false, msg), final_update: None };
    };
    PreparedStep::Action {
        action: StepAction::System(sys),
        raw_cmd: step.target.clone(),
        default_ok_msg: ok_msg,
    }
}

fn prepare_echo_cmd(
    lang: Language,
    step: &WorkflowStep,
    ctx: &RunContext<'_>,
    base_res: &dyn Fn(bool, String) -> WorkflowStepResult,
) -> PreparedStep {
    let trimmed = step.target.trim();
    let cmd_str = if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    };
    match run_slash_cmd(&cmd_str, ctx) {
        Ok(SlashAction::Unknown { input }) => {
            let msg = if lang == Language::Uk {
                format!("Невідома команда: {input}")
            } else {
                format!("Unknown command: {input}")
            };
            PreparedStep::Immediate {
                result: base_res(false, msg.clone()),
                final_update: Some(ActionResult::error(cmd_str, msg)),
            }
        }
        Ok(SlashAction::Empty) => {
            let msg = pick(lang, "empty command", "порожня команда");
            PreparedStep::Immediate {
                result: base_res(false, msg.clone()),
                final_update: Some(ActionResult::error(cmd_str, msg)),
            }
        }
        Ok(slash_action) => {
            let ok_msg = if lang == Language::Uk {
                format!("Виконано: {cmd_str}")
            } else {
                format!("Executed: {cmd_str}")
            };
            PreparedStep::Action {
                action: StepAction::Slash(slash_action),
                raw_cmd: cmd_str,
                default_ok_msg: ok_msg,
            }
        }
        Err(err) => {
            let msg = err.to_string();
            PreparedStep::Immediate {
                result: base_res(false, msg.clone()),
                final_update: Some(ActionResult::error(cmd_str, msg)),
            }
        }
    }
}

pub(super) fn finish_step(
    lang: Language,
    step_idx: usize,
    step: &WorkflowStep,
    raw_cmd: &str,
    default_ok_msg: &str,
    outcome: StepOutcome,
) -> (WorkflowStepResult, Option<ActionResult>) {
    let mut res = WorkflowStepResult {
        step_idx,
        kind: step.kind.clone(),
        target: step.target.clone(),
        success: true,
        message: String::new(),
        status: None,
    };

    if step.kind == StepType::EchoCmd {
        return finish_echo_cmd(lang, res, raw_cmd, default_ok_msg, outcome);
    }
    if step.kind == StepType::Command {
        return finish_command(lang, res, outcome);
    }
    match outcome {
        StepOutcome::Ok(msg_opt) => {
            res.message = msg_opt.unwrap_or_else(|| default_ok_msg.to_string());
        }
        StepOutcome::SpeakSkipped(note) => {
            res.success = true;
            res.message = note;
        }
        StepOutcome::Err(msg) => {
            res.success = false;
            res.message = msg;
        }
        StepOutcome::EchoCmd(_) | StepOutcome::Command(_) => {
            res.message = default_ok_msg.to_string();
        }
    }
    (res, None)
}

fn finish_echo_cmd(
    lang: Language,
    mut res: WorkflowStepResult,
    raw_cmd: &str,
    default_ok_msg: &str,
    outcome: StepOutcome,
) -> (WorkflowStepResult, Option<ActionResult>) {
    match outcome {
        StepOutcome::Err(msg) => {
            res.success = false;
            res.message = msg.clone();
            (res, Some(ActionResult::error(raw_cmd, msg)))
        }
        StepOutcome::EchoCmd(None) => {
            res.message = default_ok_msg.to_string();
            (res, None)
        }
        StepOutcome::EchoCmd(Some(action_res)) => {
            if action_res.kind == "error" {
                let msg = if action_res.message.trim().is_empty() {
                    if lang == Language::Uk {
                        format!("Не вдалося виконати: {raw_cmd}")
                    } else {
                        format!("Failed to execute: {raw_cmd}")
                    }
                } else {
                    action_res.message.clone()
                };
                res.success = false;
                res.message = msg;
                return (res, Some(action_res));
            }
            if action_res.kind == "terminal"
                && action_res.terminal_result.as_ref().is_some_and(|t| !t.success)
            {
                let msg = if action_res.message.trim().is_empty() {
                    if lang == Language::Uk {
                        format!("Команда {raw_cmd} завершилась з помилкою")
                    } else {
                        format!("Command {raw_cmd} exited with error")
                    }
                } else {
                    action_res.message.clone()
                };
                res.success = false;
                res.message = msg.clone();
                return (res, Some(ActionResult::error(raw_cmd, msg)));
            }
            res.message = if action_res.message.is_empty() {
                default_ok_msg.to_string()
            } else {
                action_res.message.clone()
            };
            let final_out = if action_res.kind == "widget" || action_res.kind == "text" {
                Some(action_res)
            } else {
                None
            };
            (res, final_out)
        }
        StepOutcome::Ok(msg_opt) => {
            res.message = msg_opt.unwrap_or_else(|| default_ok_msg.to_string());
            (res, None)
        }
        StepOutcome::SpeakSkipped(note) => {
            res.message = note;
            (res, None)
        }
        StepOutcome::Command(_) => {
            res.message = default_ok_msg.to_string();
            (res, None)
        }
    }
}

fn finish_command(
    lang: Language,
    mut res: WorkflowStepResult,
    outcome: StepOutcome,
) -> (WorkflowStepResult, Option<ActionResult>) {
    match outcome {
        StepOutcome::Err(msg) => {
            res.success = false;
            res.message = msg;
            (res, None)
        }
        StepOutcome::Command(exec_res) => {
            res.status = Some(exec_res.status);
            match exec_res.status {
                ExecStatus::Stopped => {
                    res.success = false;
                    res.message = pick(lang, "Command stopped by user", "Команду зупинено користувачем");
                }
                ExecStatus::Timeout => {
                    res.success = false;
                    res.message = pick(
                        lang,
                        "Command execution timed out (5 min)",
                        "Перевищено ліміт часу виконання команди (5 хв)",
                    );
                }
                ExecStatus::Done => {
                    res.success = exec_res.success;
                    res.message = if lang == Language::Uk {
                        format!("Команду завершено з кодом {}", exec_res.exit_code)
                    } else {
                        format!("Command exited with code {}", exec_res.exit_code)
                    };
                }
            }
            (res, None)
        }
        StepOutcome::Ok(msg_opt) => {
            res.message = msg_opt.unwrap_or_default();
            (res, None)
        }
        StepOutcome::SpeakSkipped(note) => {
            res.message = note;
            (res, None)
        }
        StepOutcome::EchoCmd(_) => (res, None),
    }
}
