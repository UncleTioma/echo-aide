use super::{ActionResult, CommandDispatcher, RouterError, SlashExecutor, WidgetPayload};
use echo_core::commands::timer_parse::LocalClock;
use echo_core::commands::{args_from_json, Action as WhitelistAction, ActionOrigin, CommandsConfig};
use echo_core::i18n::Language;
use echo_core::slash::{run as slash_run, Action as SlashAction, AppItem, ProjectItem, RunContext, WorkflowItem};
use serde_json::{json, Value};
use std::sync::{Arc, RwLock};

use super::prompts::pick;

pub type EventSink = Arc<dyn Fn(&str, &WidgetPayload) + Send + Sync>;

pub struct CoreSlashExecutor {
    pub config: Option<CommandsConfig>,
    pub apps: Vec<AppItem>,
    pub projects: Vec<ProjectItem>,
    pub workflows: Vec<WorkflowItem>,
    pub clock: LocalClock,
}

impl Default for CoreSlashExecutor {
    fn default() -> Self {
        Self {
            config: Some(echo_core::commands::user::active().clone()),
            apps: Vec::new(),
            projects: Vec::new(),
            workflows: Vec::new(),
            clock: LocalClock { unix_ms: 0, ms_of_day: 0 },
        }
    }
}

impl SlashExecutor for CoreSlashExecutor {
    fn execute(&self, input: &str, lang: Language) -> Result<ActionResult, RouterError> {
        let ctx = RunContext {
            config: self.config.as_ref(),
            apps: &self.apps,
            projects: &self.projects,
            workflows: &self.workflows,
            clock: self.clock,
        };
        let action = slash_run(input, &ctx)?;
        Ok(action_result_from_slash(action, lang))
    }
}

pub fn action_result_from_slash(action: SlashAction, lang: Language) -> ActionResult {
    match &action {
        SlashAction::Empty => ActionResult {
            command_name: "empty".into(),
            kind: "text".into(),
            message: pick(
                lang,
                "Empty command. Type / to view the list.",
                "Порожня команда. Введіть / для перегляду списку.",
            )
            .into(),
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::OpenSettings => ActionResult {
            command_name: "settings".into(),
            kind: "ui".into(),
            message: pick(lang, "Opened Settings", "Відкрито налаштування").into(),
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::OpenTerminal => ActionResult {
            command_name: "wt".into(),
            kind: "widget".into(),
            widget_type: "text".into(),
            message: pick(lang, "Opened Windows Terminal", "Відкрито Windows Terminal").into(),
            is_app_launch: true,
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::OpenBrowser { url } => ActionResult {
            command_name: "browser".into(),
            kind: "widget".into(),
            widget_type: "text".into(),
            widget_data: json!({ "url": url }),
            message: match url {
                Some(u) => format!("{}: {u}", pick(lang, "Opened browser", "Відкрито браузер")),
                None => pick(lang, "Opened browser", "Відкрито браузер").into(),
            },
            is_app_launch: true,
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::OpenRecycleBin => ActionResult {
            command_name: "bin".into(),
            kind: "widget".into(),
            widget_type: "text".into(),
            is_app_launch: true,
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::Calc { expression, result } => {
            let message = result
                .as_ref()
                .map(|r| format!("{} = {}", r.expression, r.formatted))
                .unwrap_or_else(|| expression.clone());
            ActionResult {
                command_name: "calc".into(),
                kind: "widget".into(),
                widget_type: "calculator".into(),
                widget_data: json!({ "expression": expression }),
                message,
                slash_action: Some(action),
                ..Default::default()
            }
        }
        SlashAction::LaunchApp { slug, .. } => ActionResult {
            command_name: "open_app".into(),
            kind: "widget".into(),
            widget_type: "open_app".into(),
            message: slug.clone(),
            is_app_launch: true,
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::LaunchTarget { target, .. } => ActionResult {
            command_name: target.clone(),
            kind: "widget".into(),
            widget_type: "text".into(),
            message: target.clone(),
            is_app_launch: true,
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::RunWorkflow { target } => ActionResult {
            command_name: target.clone(),
            kind: "widget".into(),
            widget_type: "workflow".into(),
            message: target.clone(),
            slash_action: Some(action),
            ..Default::default()
        },
        SlashAction::Whitelisted(validated) => {
            let v = validated.clone();
            let is_app_launch = matches!(v.name.as_str(), "open_app" | "browser" | "wt");
            let kind = match &v.action {
                WhitelistAction::Exec { .. } => "terminal",
                WhitelistAction::Widget { .. } => "widget",
            };
            let widget_type = if v.name == "open_app" { "open_app" } else { widget_type_for_command(&v.name) };
            ActionResult {
                command_name: v.name.clone(),
                kind: kind.into(),
                widget_type: widget_type.into(),
                message: v.preview.clone(),
                is_app_launch,
                slash_action: Some(action),
                validated: Some(v),
                ..Default::default()
            }
        }
        other => ActionResult {
            command_name: slash_command_name(other).into(),
            kind: "widget".into(),
            widget_type: widget_type_for_command(slash_command_name(other)).into(),
            is_app_launch: matches!(other, SlashAction::OpenProject { .. }),
            slash_action: Some(action),
            ..Default::default()
        },
    }
}

fn slash_command_name(action: &SlashAction) -> &str {
    match action {
        SlashAction::Empty => "empty",
        SlashAction::OpenSettings => "settings",
        SlashAction::OpenTerminal => "wt",
        SlashAction::OpenBrowser { .. } => "browser",
        SlashAction::OpenRecycleBin => "bin",
        SlashAction::SetWindowsTheme { .. } => "wintheme",
        SlashAction::Record { .. } => "record",
        SlashAction::ShowQuota { .. } => "quota",
        SlashAction::ShowModel | SlashAction::SwitchModel { .. } => "model",
        SlashAction::Weather { .. } => "weather",
        SlashAction::Calc { .. } => "calc",
        SlashAction::Currency { .. } => "currency",
        SlashAction::Crypto { .. } => "crypto",
        SlashAction::StartTimer(t) => {
            if t.is_remind {
                "remind"
            } else {
                "timer"
            }
        }
        SlashAction::Stopwatch { .. } => "stopwatch",
        SlashAction::ShowStats => "stats",
        SlashAction::SpeedTest { .. } => "speedtest",
        SlashAction::FindFiles { .. } => "find",
        SlashAction::ProjectLauncher | SlashAction::OpenProject { .. } => "project",
        SlashAction::GeneratePassword { .. } => "pass",
        SlashAction::IpCalc { .. } => "ip",
        SlashAction::ShowNews { .. } => "news",
        SlashAction::ScreenCapture { .. } => "screen",
        SlashAction::Clipboard { shelf: false } => "clipboard",
        SlashAction::Clipboard { shelf: true } => "shelf",
        SlashAction::Map { .. } => "map",
        SlashAction::Sudoku => "sudoku",
        SlashAction::ListWorkflows | SlashAction::RunWorkflow { .. } => "workflow",
        SlashAction::Whitelisted(v) => &v.name,
        SlashAction::LaunchApp { .. } => "open_app",
        SlashAction::LaunchTarget { target, .. } => target,
        SlashAction::AskAi { .. } => "ask",
        SlashAction::Unknown { .. } => "unknown",
    }
}

pub fn widget_type_for_command(name: &str) -> &'static str {
    match name {
        "calc" => "calculator",
        "find" => "filesearch",
        "pass" => "password",
        "hardware" | "stats" => "hardware",
        "open_map" | "map" => "map",
        "sudoku" => "sudoku",
        "screen" | "ocr" | "capture" | "screenshot" => "screen",
        "weather" | "open_weather" => "weather",
        "currency" | "convert_currency" => "currency",
        "timer" | "remind" => "timer",
        "stopwatch" => "stopwatch",
        "news" => "news",
        "quota" => "quota",
        "ip" => "ipcalc",
        "project" => "projects",
        "workflow" => "workflow",
        _ => "text",
    }
}

pub struct CoreCommandDispatcher {
    cfg: RwLock<CommandsConfig>,
    emit_event: Option<EventSink>,
}

impl CoreCommandDispatcher {
    pub fn new(cfg: CommandsConfig, emit_event: Option<EventSink>) -> Self {
        Self { cfg: RwLock::new(cfg), emit_event }
    }
}

impl CommandDispatcher for CoreCommandDispatcher {
    fn dispatch(
        &self,
        cmd_name: &str,
        args: &Value,
        _lang: Language,
        origin: ActionOrigin,
    ) -> Result<ActionResult, RouterError> {
        let map_args = args_from_json(args);
        let validated =
            self.cfg.read().unwrap_or_else(|e| e.into_inner()).validate_from(cmd_name, &map_args, origin).map_err(
                |err| {
                    if origin == ActionOrigin::Model && matches!(cmd_name, "browser" | "open_browser") {
                        RouterError::Dispatch(echo_core::i18n::tr("Only HTTP or HTTPS addresses can be opened").into())
                    } else {
                        err.into()
                    }
                },
            )?;
        let is_app_launch =
            matches!(cmd_name, "wt" | "terminal" | "open_terminal" | "browser" | "open_browser" | "open_app" | "rdp");
        match &validated.action {
            WhitelistAction::Exec { plan } => {
                let preview = plan.preview();
                if let Some(emit) = &self.emit_event {
                    emit(
                        "widget:render",
                        &WidgetPayload {
                            widget_type: "terminal".into(),
                            data: json!({ "command": preview, "running": !validated.requires_confirm }),
                        },
                    );
                }
                Ok(ActionResult {
                    command_name: cmd_name.into(),
                    kind: "terminal".into(),
                    widget_type: "terminal".into(),
                    widget_data: json!({ "command": preview }),
                    message: preview,
                    is_app_launch,
                    validated: Some(validated),
                    ..Default::default()
                })
            }
            WhitelistAction::Widget { args: clean_args } => {
                let widget_type = widget_type_for_command(cmd_name);
                let data = serde_json::to_value(clean_args).unwrap_or(Value::Null);
                if !is_app_launch {
                    if let Some(emit) = &self.emit_event {
                        emit("widget:render", &WidgetPayload { widget_type: widget_type.into(), data: data.clone() });
                    }
                }
                Ok(ActionResult {
                    command_name: cmd_name.into(),
                    kind: "widget".into(),
                    widget_type: widget_type.into(),
                    widget_data: data,
                    message: validated.preview.clone(),
                    is_app_launch,
                    validated: Some(validated),
                    ..Default::default()
                })
            }
        }
    }

    fn update_commands(&self, cfg: &CommandsConfig) {
        *self.cfg.write().unwrap_or_else(|e| e.into_inner()) = cfg.clone();
    }
}
