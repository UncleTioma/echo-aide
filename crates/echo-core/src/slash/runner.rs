use super::catalog::{canonicalize_command, named_app, resolve_app, AppItem, ProjectItem, WorkflowItem};
use super::parse::{
    args_after, parse_crypto_slash, parse_currency_slash, parse_input, parse_pass_length, parse_quota_provider,
    parse_record_action, parse_stopwatch_op, parse_weather_args, parse_windows_theme_mode, strip_prefix_ci,
    CryptoQuery, CurrencyQuery, QuotaProvider, RecordAction, StopwatchOp, WeatherQuery, WindowsThemeMode,
};
use crate::catalog::is_editor_slug;
use crate::commands::slash::{parse_whitelist_args, split_app_args};
use crate::commands::timer_parse::{parse_timer_input, LocalClock, ParsedTimer};
use crate::commands::{CommandError, CommandsConfig, Validated};
use crate::i18n::{language, tr};
use crate::resolve::{evaluate_calc, strip_launch_verb};
use std::fmt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScreenMode {
    Screen,
    Ocr,
    Capture,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalcResult {
    pub expression: String,
    pub formatted: String,
    pub value: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Empty,
    OpenSettings,
    OpenTerminal,
    OpenBrowser {
        url: Option<String>,
    },
    OpenRecycleBin,
    SetWindowsTheme {
        mode: WindowsThemeMode,
    },
    Record {
        action: RecordAction,
        arg: String,
    },
    ShowQuota {
        provider: QuotaProvider,
    },
    ShowModel,
    SwitchModel {
        target: String,
    },
    Weather {
        query: WeatherQuery,
    },
    Calc {
        expression: String,
        result: Option<CalcResult>,
    },
    Currency {
        query: CurrencyQuery,
    },
    Crypto {
        query: CryptoQuery,
    },
    StartTimer(ParsedTimer),
    Stopwatch {
        op: StopwatchOp,
    },
    ShowStats,
    /// `confirmed`: also on a metered connection.
    SpeedTest {
        confirmed: bool,
    },
    FindFiles {
        query: String,
    },
    ProjectLauncher,
    OpenProject {
        name: String,
        path: String,
        ide: Option<String>,
    },
    GeneratePassword {
        length: usize,
    },
    IpCalc {
        query: String,
    },
    ShowNews {
        topic: String,
    },
    ScreenCapture {
        mode: ScreenMode,
    },
    /// The popup with the clipboard history, or its shelf.
    Clipboard {
        shelf: bool,
    },
    Map {
        query: Option<String>,
    },
    Sudoku,
    ListWorkflows,
    RunWorkflow {
        target: String,
    },
    Whitelisted(Validated),
    LaunchApp {
        slug: String,
        args: String,
    },
    LaunchTarget {
        target: String,
        args: String,
    },
    AskAi {
        prompt: String,
    },
    Unknown {
        input: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SlashError {
    Usage(String),
    InvalidArgs { command: String, message: String },
    Command(CommandError),
}

impl fmt::Display for SlashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(msg) => f.write_str(msg),
            Self::InvalidArgs { command, message } => write!(f, "{command}: {message}"),
            Self::Command(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for SlashError {}

pub struct RunContext<'a> {
    pub config: Option<&'a CommandsConfig>,
    pub apps: &'a [AppItem],
    pub projects: &'a [ProjectItem],
    pub workflows: &'a [WorkflowItem],
    pub clock: LocalClock,
}

impl Default for RunContext<'_> {
    fn default() -> Self {
        Self { config: None, apps: &[], projects: &[], workflows: &[], clock: LocalClock { unix_ms: 0, ms_of_day: 0 } }
    }
}

fn find_project<'a>(projects: &'a [ProjectItem], query: &str) -> Option<&'a ProjectItem> {
    let clean = query.trim().to_lowercase();
    if clean.is_empty() {
        return None;
    }
    if let Some(p) = projects.iter().find(|p| p.name.to_lowercase() == clean) {
        return Some(p);
    }
    projects.iter().find(|p| p.name.to_lowercase().contains(&clean))
}

fn find_workflow<'a>(workflows: &'a [WorkflowItem], query: &str) -> Option<&'a WorkflowItem> {
    let clean = query.trim();
    if clean.is_empty() {
        return None;
    }
    workflows.iter().find(|w| w.alias.eq_ignore_ascii_case(clean) || w.name.eq_ignore_ascii_case(clean))
}

fn match_browser(text: &str) -> Option<Option<String>> {
    for word in ["browser", "браузер"] {
        if let Some(rest) = strip_prefix_ci(text, word) {
            if rest.is_empty() {
                return Some(None);
            }
            if rest.starts_with(char::is_whitespace) {
                let url = rest.trim();
                return Some(if url.is_empty() { None } else { Some(super::normalize_browser_target(url)) });
            }
        }
    }
    None
}

pub fn run(input: &str, ctx: &RunContext<'_>) -> Result<Action, SlashError> {
    let (raw_cmd, is_run_app) = parse_input(input);
    if raw_cmd.is_empty() {
        return Ok(Action::Empty);
    }

    let cmd = canonicalize_command(&raw_cmd);
    let cleaned = strip_launch_verb(&cmd);

    if cmd.eq_ignore_ascii_case("wt")
        || cmd.eq_ignore_ascii_case("terminal")
        || cleaned.eq_ignore_ascii_case("wt")
        || cleaned.eq_ignore_ascii_case("terminal")
    {
        return Ok(Action::OpenTerminal);
    }

    if let Some(url) = match_browser(&cmd).or_else(|| match_browser(&cleaned)) {
        return Ok(Action::OpenBrowser { url });
    }

    let words: Vec<&str> = cmd.split_whitespace().collect();
    let Some(&first_raw) = words.first() else {
        return Ok(Action::Empty);
    };
    let first = first_raw.to_lowercase();
    let rest = args_after(&cmd, first_raw);

    match first.as_str() {
        "weather" => return Ok(Action::Weather { query: parse_weather_args(&rest) }),
        "model" => {
            return if rest.is_empty() { Ok(Action::ShowModel) } else { Ok(Action::SwitchModel { target: rest }) };
        }
        "record" => {
            return Ok(Action::Record { action: parse_record_action(&rest), arg: rest });
        }
        "quota" => {
            return match parse_quota_provider(&rest) {
                Some(provider) => Ok(Action::ShowQuota { provider }),
                None => Err(SlashError::Usage(tr("Usage: /quota [claude|chatgpt]").to_string())),
            };
        }
        "bin" => {
            return if rest.trim().is_empty() {
                Ok(Action::OpenRecycleBin)
            } else {
                Err(SlashError::Usage(tr("Usage: /bin").to_string()))
            };
        }
        "wintheme" => {
            return match parse_windows_theme_mode(&rest) {
                Some(mode) => Ok(Action::SetWindowsTheme { mode }),
                None => {
                    Err(SlashError::Usage(tr("Usage: /wintheme [light|dark] (empty argument toggles)").to_string()))
                }
            };
        }
        "settings" => return Ok(Action::OpenSettings),
        "calc" => {
            let calc = evaluate_calc(&rest);
            let expression = calc.as_ref().map(|(norm, _, _)| norm.clone()).unwrap_or_else(|| rest.clone());
            let result = calc.map(|(expression, formatted, value)| CalcResult { expression, formatted, value });
            return Ok(Action::Calc { expression, result });
        }
        "currency" | "valuta" | "валюта" | "курс" => {
            return Ok(Action::Currency { query: parse_currency_slash(&cmd) });
        }
        "crypto" | "крипта" | "криптовалюта" | "btc" | "eth" => {
            return Ok(Action::Crypto { query: parse_crypto_slash(&cmd) });
        }
        "timer" => {
            return parse_timer_input(&cmd, language(), ctx.clock)
                .map(Action::StartTimer)
                .map_err(|message| SlashError::InvalidArgs { command: "timer".into(), message });
        }
        "remind" => {
            return parse_timer_input(&cmd, language(), ctx.clock)
                .map(|mut parsed| {
                    parsed.is_remind = true;
                    Action::StartTimer(parsed)
                })
                .map_err(|message| SlashError::InvalidArgs { command: "remind".into(), message });
        }
        "stopwatch" => {
            return match parse_stopwatch_op(&rest) {
                Some(op) => Ok(Action::Stopwatch { op }),
                None => Err(SlashError::Usage(tr("Usage: /stopwatch [start|pause|stop|reset|lap]").to_string())),
            };
        }
        "stats" | "top" => return Ok(Action::ShowStats),
        "speedtest" | "speed" => {
            let confirmed = match rest.trim().to_lowercase().as_str() {
                "" => false,
                "now" => true,
                _ => return Err(SlashError::Usage(tr("Usage: /speedtest").to_string())),
            };
            return Ok(Action::SpeedTest { confirmed });
        }
        "find" | "file" => return Ok(Action::FindFiles { query: rest }),
        "pass" | "password" | "пароль" => {
            return Ok(Action::GeneratePassword { length: parse_pass_length(&rest) });
        }
        "ip" | "ipcalc" | "mask" | "subnet" => {
            let query = if rest.trim().is_empty() { "192.168.1.1/24".to_string() } else { rest.trim().to_string() };
            return Ok(Action::IpCalc { query });
        }
        "clipboard" | "clip" | "буфер" => return Ok(Action::Clipboard { shelf: false }),
        "shelf" | "полиця" => return Ok(Action::Clipboard { shelf: true }),
        "news" | "новини" | "статті" => {
            let topic = if rest.trim().is_empty() { "it".to_string() } else { rest.trim().to_string() };
            return Ok(Action::ShowNews { topic });
        }
        "screen" | "ocr" | "capture" | "скріншот" => {
            let mode = match first.as_str() {
                "ocr" => ScreenMode::Ocr,
                "capture" => ScreenMode::Capture,
                _ => ScreenMode::Screen,
            };
            return Ok(Action::ScreenCapture { mode });
        }
        "map" | "карта" | "мапа" => {
            let q = rest.trim();
            return Ok(Action::Map { query: if q.is_empty() { None } else { Some(q.to_string()) } });
        }
        "sudoku" | "судоку" => return Ok(Action::Sudoku),
        "ask" | "спитай" | "запитай" => return Ok(Action::AskAi { prompt: rest }),
        "workflow" | "workflows" | "аліас" | "аліаси" | "воркфлоу" => {
            let target = rest.trim();
            return if target.is_empty() {
                Ok(Action::ListWorkflows)
            } else {
                Ok(Action::RunWorkflow { target: target.to_string() })
            };
        }
        "run" if words.len() > 1 => {
            let target = words[1..].join(" ");
            if find_workflow(ctx.workflows, &target).is_some() {
                return Ok(Action::RunWorkflow { target });
            }
        }
        _ => {}
    }

    if first == "project" || first == "dev" || is_editor_slug(&first) {
        if rest.is_empty() && (first == "project" || first == "dev") {
            return Ok(Action::ProjectLauncher);
        }
        if !rest.is_empty() {
            if let Some(proj) = find_project(ctx.projects, &rest) {
                let ide = if first == "project" || first == "dev" { None } else { Some(first.clone()) };
                return Ok(Action::OpenProject { name: proj.name.clone(), path: proj.path.clone(), ide });
            }
        }
    }

    if find_workflow(ctx.workflows, &cmd).is_some() {
        return Ok(Action::RunWorkflow { target: cmd });
    }
    if find_workflow(ctx.workflows, &first).is_some() {
        return Ok(Action::RunWorkflow { target: first });
    }

    if let Some(cfg) = ctx.config {
        if let Some(def) = cfg.get(&first) {
            let args = parse_whitelist_args(def, &words[1..]);
            let validated = cfg.validate(&first, &args).map_err(SlashError::Command)?;
            return Ok(Action::Whitelisted(validated));
        }
    }

    if let Some(app) = resolve_app(ctx.apps, &cmd) {
        return Ok(Action::LaunchApp { slug: app.slug.clone(), args: String::new() });
    }
    // A Windows tool by its exact name or command: `/regedit`, `/open device manager`. After a
    // launch verb an app of exactly that name still comes first.
    if let Some(tool) = crate::system_tools::find(&cleaned) {
        let slug = crate::catalog::slugify(&cleaned);
        if let Some(app) = ctx.apps.iter().find(|a| a.slug == slug || a.name.eq_ignore_ascii_case(&cleaned)) {
            return Ok(Action::LaunchApp { slug: app.slug.clone(), args: String::new() });
        }
        let launch = tool.launch(false);
        return Ok(Action::LaunchTarget { target: launch.target, args: launch.args });
    }

    // `/open notepad foo.txt`: the verb itself never names the app.
    let launch_verb = cleaned != cmd;
    if launch_verb {
        if let Some((app, args)) = split_app_args(&cleaned, |name| named_app(ctx.apps, name)) {
            return Ok(Action::LaunchApp { slug: app.slug.clone(), args });
        }
    } else if let Some(app) = resolve_app(ctx.apps, &first) {
        return Ok(Action::LaunchApp { slug: app.slug.clone(), args: words[1..].join(" ") });
    }

    // Of the verbs only `start` hands an unknown name to Windows.
    if is_run_app && (!launch_verb || first == "start") {
        let target_line = strip_prefix_ci(&cmd, "start ").map(str::trim).unwrap_or(&cmd);
        let mut it = target_line.split_whitespace();
        let target = it.next().unwrap_or("").to_string();
        let args = it.collect::<Vec<_>>().join(" ");
        return Ok(Action::LaunchTarget { target, args });
    }

    Ok(Action::Unknown { input: cmd })
}
