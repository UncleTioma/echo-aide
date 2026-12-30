use echo_brain::{
    http::CancelToken,
    quota::{format_quota_report, Snapshot},
    router::ActionResult,
};
use echo_core::{
    bar_faces,
    catalog::{CatalogEntry, Launch},
    commands::{timer_parse::LocalClock, Action as ConfigAction},
    i18n::{self, tr, tr_args, Language},
    projects::{ides_from_catalog, AliasActionPlan, AliasStore, ProjectInfo, ProjectLauncher},
    settings_store,
    slash::{
        self, QuotaProvider as SlashQuotaProvider, RecordAction, RunContext, ScreenMode, Surface, SurfaceRoute,
        WeatherQuery, WindowsThemeMode,
    },
    spotlight,
    widgets::{Effect, TermStatus, Widget},
    workflows::WorkflowService,
};
use echo_platform::{bar_metrics, launcher, quick, screen, uiloop, warn};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use super::{chat::provider, widgets};

#[derive(Debug)]
pub enum ActionExec {
    Widget {
        widget: Box<Widget>,
        effect: Option<Effect>,
        settings_changed: bool,
    },
    Performed,
    OpenSettings,
    Record {
        action: RecordAction,
        arg: String,
    },
    ScreenCapture {
        mode: ScreenMode,
        words: String,
    },
    HandOffChat(String),
    AskAi(String),
    Failed(String),
}

pub fn local_clock() -> LocalClock {
    let (h, m, s, _) = uiloop::local_time();
    LocalClock {
        unix_ms: widgets::now_ms(),
        ms_of_day: u32::from(h) * 3_600_000 + u32::from(m) * 60_000 + u32::from(s) * 1000,
    }
}

pub fn lang_code() -> &'static str {
    match i18n::language() {
        Language::Uk => "uk",
        Language::En => "en",
    }
}

pub fn all_workflows(dir: &Path, aliases: &AliasStore) -> Vec<slash::WorkflowItem> {
    let mut items = aliases.to_workflow_items();
    for wf in WorkflowService::in_data_dir(dir).slash_items() {
        if !items.iter().any(|existing| existing.alias.eq_ignore_ascii_case(&wf.alias)) {
            items.push(wf);
        }
    }
    items
}

pub fn split_catalog(catalog: &[CatalogEntry]) -> (Vec<slash::AppItem>, Vec<slash::ProjectItem>) {
    let non_project: Vec<_> = catalog
        .iter()
        .filter(|e| !matches!(e.launch, Launch::Project { .. }))
        .cloned()
        .collect();
    (spotlight::apps(&non_project), spotlight::projects(catalog))
}

pub fn run_line(
    line: &str,
    dir: &Path,
    catalog: &[CatalogEntry],
    aliases: &AliasStore,
) -> Result<slash::Action, String> {
    let (apps, projects) = split_catalog(catalog);
    let workflows = all_workflows(dir, aliases);
    let ctx = RunContext {
        config: Some(slash::builtin_commands()),
        apps: &apps,
        projects: &projects,
        workflows: &workflows,
        clock: local_clock(),
    };
    let action = slash::run(line, &ctx).map_err(|e| e.to_string())?;
    normalize(action, &ctx)
}

pub fn perform_alias(alias: &str, catalog: &[CatalogEntry], aliases: &AliasStore, admin: bool) -> bool {
    let apps = spotlight::apps(catalog);
    match aliases.plan_action(alias, &apps) {
        Some(AliasActionPlan::LaunchApp { target, resolved_slug, args }) => {
            let resolved =
                apps.iter().find(|a| a.slug == resolved_slug).map_or(target.as_str(), |a| a.exec_path.as_str());
            open_target(resolved, &args, None, admin)
        }
        Some(AliasActionPlan::OpenFolder { path }) => open_target(&path, "", None, admin),
        Some(AliasActionPlan::OpenUrl { url }) => open_target(&url, "", None, false),
        Some(AliasActionPlan::RunCommand { command, args, working_dir }) => {
            open_target(&command, &args, working_dir.as_deref(), admin)
        }
        None => false,
    }
}

fn json_arg(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn first_arg(data: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|k| json_arg(data.get(*k)))
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

/// The slash line that does what a widget command asks for.
fn tool_line(name: &str, data: &Value) -> String {
    let arg = |key: &str| json_arg(data.get(key));
    let (command, args): (&str, Vec<String>) = match name {
        "weather" | "open_weather" => ("weather", vec![arg("city"), arg("date")]),
        "currency" | "convert_currency" => ("currency", vec![arg("amount"), arg("from"), arg("to")]),
        "crypto" => ("crypto", vec![first_arg(data, &["coin", "symbol"])]),
        "wt" | "terminal" | "open_terminal" => ("wt", vec![]),
        "hardware" | "stats" => ("stats", vec![]),
        "browser" | "open_browser" => ("browser", vec![arg("url")]),
        "open_map" | "map" => ("map", vec![first_arg(data, &["target", "query"])]),
        "timer" => ("timer", vec![arg("duration"), arg("label")]),
        "remind" => ("remind", vec![arg("duration"), arg("label")]),
        "stopwatch" => ("stopwatch", vec![arg("action")]),
        "calc" => ("calc", vec![arg("expression")]),
        "find" => ("find", vec![arg("query")]),
        "pass" => ("pass", vec![arg("length")]),
        "news" => ("news", vec![first_arg(data, &["category", "topic"])]),
        "screen" | "capture" | "screenshot" => ("screen", vec![]),
        other => (other, vec![]),
    };
    args.into_iter()
        .filter(|v| !v.is_empty())
        .fold(format!("/{command}"), |line, v| format!("{line} {v}"))
}

/// An unconfirmed-safe widget command of the whitelist as the action that shows it.
/// Gated commands, processes, `rdp` and `open_app` keep their validated form.
fn normalize(action: slash::Action, ctx: &RunContext<'_>) -> Result<slash::Action, String> {
    let slash::Action::Whitelisted(valid) = &action else { return Ok(action) };
    let ConfigAction::Widget { args } = &valid.action else { return Ok(action) };
    if valid.requires_confirm || matches!(valid.name.as_str(), "rdp" | "open_app") {
        return Ok(action);
    }
    let data = Value::Object(args.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect());
    slash::run(&tool_line(&valid.name, &data), ctx).map_err(|e| e.to_string())
}

/// What the router decided on, as a slash action; `None` when there is nothing to run.
pub fn action_from_result(result: &ActionResult, ctx: &RunContext<'_>) -> Result<Option<slash::Action>, String> {
    let action = match (&result.slash_action, &result.validated) {
        (Some(action), _) => action.clone(),
        (None, Some(valid)) => slash::Action::Whitelisted(valid.clone()),
        (None, None) => return Ok(None),
    };
    normalize(action, ctx).map(Some)
}

/// True when running `action` needs the scanned apps or projects.
pub fn needs_catalog(action: &slash::Action) -> bool {
    match action {
        slash::Action::Unknown { .. } | slash::Action::LaunchApp { .. } | slash::Action::RunWorkflow { .. } => true,
        // `/start notepad` and `/open services` name an app first, if there is one.
        slash::Action::OpenProject { .. } | slash::Action::LaunchTarget { .. } => true,
        slash::Action::Whitelisted(valid) => valid.name == "open_app",
        _ => false,
    }
}

/// The line the chat runs to take a capture asked for elsewhere: a spoken or plain request
/// becomes the command with those words, so the model is not asked to route it a second time.
fn capture_line(raw_line: &str, mode: ScreenMode) -> String {
    let raw = raw_line.trim();
    if raw.starts_with('/') {
        return raw.to_string();
    }
    let word = if mode == ScreenMode::Ocr { "/ocr" } else { "/screen" };
    format!("{word} {raw}").trim_end().to_string()
}

pub fn execute_action(
    action: slash::Action,
    raw_line: &str,
    surface: Surface,
    dir: &Path,
    catalog: &[CatalogEntry],
    aliases: &AliasStore,
    admin: bool,
) -> ActionExec {
    let (apps, _) = split_catalog(catalog);
    if let slash::Action::RunWorkflow { ref target } = action {
        let has_service_flow = WorkflowService::in_data_dir(dir)
            .get_workflows()
            .into_iter()
            .any(|w| w.alias.eq_ignore_ascii_case(target));
        if !has_service_flow && perform_alias(target, catalog, aliases, admin) {
            return ActionExec::Performed;
        }
    }

    match slash::route_action(&action, surface) {
        SurfaceRoute::Empty => {
            ActionExec::Failed(tr("Empty command. Type / to view the list.").into())
        }
        SurfaceRoute::Unknown => {
            let input = match action {
                slash::Action::Unknown { input } => input,
                _ => raw_line.to_string(),
            };
            ActionExec::Failed(tr_args("Unknown command: {input}", &[("input", &input)]))
        }
        SurfaceRoute::AskAi => match action {
            slash::Action::AskAi { prompt } => {
                if prompt.trim().is_empty() {
                    ActionExec::Failed(tr("Usage: /ask <question>").into())
                } else {
                    ActionExec::AskAi(prompt)
                }
            }
            _ => ActionExec::AskAi(raw_line.to_string()),
        },
        SurfaceRoute::OpenSettings => ActionExec::OpenSettings,
        SurfaceRoute::Record => match action {
            slash::Action::Record { action, arg } => ActionExec::Record { action, arg },
            _ => ActionExec::Record { action: RecordAction::Toggle, arg: String::new() },
        },
        SurfaceRoute::ScreenCapture | SurfaceRoute::HandOffChat => match (surface, action) {
            (Surface::Chat, slash::Action::ScreenCapture { mode }) => {
                ActionExec::ScreenCapture { mode, words: String::new() }
            }
            (_, slash::Action::ScreenCapture { mode }) => ActionExec::HandOffChat(capture_line(raw_line, mode)),
            _ => ActionExec::HandOffChat(raw_line.trim().to_string()),
        },
        SurfaceRoute::Launch => perform_launch(&action, dir, catalog, &apps, admin),
        SurfaceRoute::Widget => perform_widget(action, dir),
    }
}

fn perform_launch(
    action: &slash::Action,
    dir: &Path,
    catalog: &[CatalogEntry],
    apps: &[slash::AppItem],
    admin: bool,
) -> ActionExec {
    match action {
        slash::Action::OpenTerminal => open_result("wt.exe", "", None, admin),
        slash::Action::OpenBrowser { url } => {
            open_result(url.as_deref().unwrap_or("https://www.google.com"), "", None, false)
        }
        slash::Action::Clipboard { shelf } => {
            uiloop::post(uiloop::Event::ClipboardShow { shelf: *shelf });
            ActionExec::Performed
        }
        slash::Action::OpenRecycleBin => open_result("shell:RecycleBinFolder", "", None, false),
        slash::Action::LaunchTarget { target, args } => open_result(target, args, None, admin),
        slash::Action::LaunchApp { slug, args } => match apps.iter().find(|a| &a.slug == slug) {
            Some(a) => open_result(&a.exec_path, args, None, admin),
            None => ActionExec::Failed(tr_args("App not found: {slug}", &[("slug", slug)])),
        },
        slash::Action::OpenProject { name, path, ide } => {
            let settings = settings_store::load(dir).0;
            let mut launcher_svc = ProjectLauncher::new(Some(dir), &*settings.project_roots, &*settings.preferred_ide);
            let ides = ides_from_catalog(catalog);
            let proj = ProjectInfo {
                name: name.clone(),
                path: path.clone(),
                project_type: launcher_svc.detect_type(Path::new(path)),
                last_opened: None,
            };
            let plan = launcher_svc.plan_launch(proj, ide.as_deref(), &ides, apps, "");
            let target = plan.exec_path.as_deref().unwrap_or(&plan.fallback_target);
            let args = plan
                .args
                .iter()
                .map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a.clone() })
                .collect::<Vec<_>>()
                .join(" ");
            open_result(target, &args, None, admin)
        }
        slash::Action::Whitelisted(valid) => {
            if valid.requires_confirm {
                return not_run(&valid.preview);
            }
            match (&valid.name as &str, &valid.action) {
                ("rdp", ConfigAction::Widget { args }) => {
                    let host = args.get("host").map(String::as_str).unwrap_or("");
                    if host.is_empty() {
                        return ActionExec::Failed(tr("Usage: /rdp <host> [username]").into());
                    }
                    let mut cli = format!("/v:{host}");
                    if let Some(user) = args.get("username").filter(|u| !u.is_empty()) {
                        cli.push_str(&format!(" /u:{user}"));
                    }
                    open_result("mstsc.exe", &cli, None, admin)
                }
                ("open_app", ConfigAction::Widget { args }) => {
                    let query = args.get("app").map(String::as_str).unwrap_or("");
                    match slash::resolve_app(apps, query) {
                        Some(app) => open_result(&app.exec_path, "", None, admin),
                        None => match echo_core::system_tools::find(query) {
                            Some(tool) => {
                                let l = tool.launch(admin);
                                open_result(&l.target, &l.args, None, l.admin)
                            }
                            None => ActionExec::Failed(tr_args("App not found: {slug}", &[("slug", query)])),
                        },
                    }
                }
                _ => ActionExec::Failed(tr("This command is unavailable").into()),
            }
        }
        _ => ActionExec::Failed(tr("This command is unavailable").into()),
    }
}

fn not_run(preview: &str) -> ActionExec {
    ActionExec::Failed(tr_args("Not run, it needs a confirmation: {input}", &[("input", preview)]))
}

fn perform_widget(action: slash::Action, dir: &Path) -> ActionExec {
    if let Some((widget, effect)) = Widget::from_action(&action, widgets::now_ms()) {
        return ActionExec::Widget { widget: Box::new(widget), effect, settings_changed: false };
    }
    match action {
        slash::Action::SpeedTest { confirmed } if super::speedtest::app().ask_popup(confirmed) => ActionExec::Performed,
        slash::Action::SpeedTest { confirmed } => ActionExec::Widget {
            widget: Box::new(Widget::Terminal {
                command: "/speedtest".into(),
                lines: Vec::new(),
                status: TermStatus::Running,
                plan: None,
            }),
            effect: Some(Effect::SpeedTest { confirmed }),
            settings_changed: false,
        },
        slash::Action::SetWindowsTheme { mode } => text_widget(tr("Windows Theme"), run_wintheme(mode)),
        slash::Action::ShowQuota { provider } => text_widget(tr("Quota"), run_quota(provider)),
        slash::Action::ShowModel => text_widget(tr("AI Model"), Ok(show_model(dir))),
        slash::Action::SwitchModel { target } => switch_model(dir, &target),
        slash::Action::Weather { query: WeatherQuery::SetDefault { city } } => {
            if let Err(e) = settings_store::update(dir, |s| s.default_city = city.clone()) {
                return ActionExec::Failed(e.to_string());
            }
            let forecast = slash::Action::Weather { query: WeatherQuery::Forecast { city: Some(city) } };
            match Widget::from_action(&forecast, widgets::now_ms()) {
                Some((widget, effect)) => {
                    ActionExec::Widget { widget: Box::new(widget), effect, settings_changed: true }
                }
                None => ActionExec::Failed(tr("Could not load weather").into()),
            }
        }
        slash::Action::GeneratePassword { length } => match generate_password(length) {
            Ok(pwd) => text_widget(tr("Password"), Ok(pwd)),
            Err(e) => ActionExec::Failed(e),
        },
        slash::Action::IpCalc { query } => {
            let title = format!("{} · {query}", tr("IP Calculator"));
            text_widget(&title, slash::ip_calc_report(&query))
        }
        slash::Action::ShowNews { topic } => {
            let title = format!("{} · {topic}", tr("News"));
            text_widget(&title, fetch_news_text(dir, &topic))
        }
        slash::Action::Whitelisted(valid) if valid.requires_confirm => not_run(&valid.preview),
        _ => ActionExec::Failed(tr("This command is unavailable").into()),
    }
}

fn text_widget(title: &str, body: Result<String, String>) -> ActionExec {
    match body {
        Ok(body) => ActionExec::Widget {
            widget: Box::new(Widget::Text { title: title.into(), body }),
            effect: None,
            settings_changed: false,
        },
        Err(err) => ActionExec::Failed(err),
    }
}

fn open_target(target: &str, args: &str, cwd: Option<&str>, admin: bool) -> bool {
    if cfg!(test) || std::env::var_os("ECHO_TEST").is_some() {
        return !target.trim().is_empty();
    }
    match launcher::open(target, args, cwd, admin) {
        Ok(()) => true,
        Err(e) => {
            warn!("slash launch: {e}");
            false
        }
    }
}

fn open_result(target: &str, args: &str, cwd: Option<&str>, admin: bool) -> ActionExec {
    if cfg!(test) || std::env::var_os("ECHO_TEST").is_some() {
        return if target.trim().is_empty() {
            ActionExec::Failed(tr("This command is unavailable").into())
        } else {
            ActionExec::Performed
        };
    }
    match launcher::open(target, args, cwd, admin) {
        Ok(()) => ActionExec::Performed,
        Err(e) => ActionExec::Failed(e.to_string()),
    }
}

fn run_wintheme(mode: WindowsThemeMode) -> Result<String, String> {
    if cfg!(test) || std::env::var_os("ECHO_TEST").is_some() {
        let next = matches!(mode, WindowsThemeMode::Dark | WindowsThemeMode::Toggle);
        return Ok(if next {
            tr("Windows theme switched to Dark").to_string()
        } else {
            tr("Windows theme switched to Light").to_string()
        });
    }
    let current = quick::windows_dark().unwrap_or(false);
    let next = match mode {
        WindowsThemeMode::Dark => true,
        WindowsThemeMode::Light => false,
        WindowsThemeMode::Toggle => !current,
    };
    quick::set_windows_dark(next).ok_or_else(|| tr("Could not change the Windows theme").to_string())?;
    Ok(if next {
        tr("Windows theme switched to Dark").to_string()
    } else {
        tr("Windows theme switched to Light").to_string()
    })
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(super) fn local_tz_offset_secs(now_unix: i64) -> i64 {
    let (h, m, _, _) = uiloop::local_time();
    let local_min = i64::from(h) * 60 + i64::from(m);
    let utc_min = now_unix.rem_euclid(86_400) / 60;
    let mut diff = (local_min - utc_min) * 60;
    if diff > 50_400 {
        diff -= 86_400;
    } else if diff < -43_200 {
        diff += 86_400;
    }
    diff
}

fn run_quota(provider: SlashQuotaProvider) -> Result<String, String> {
    if cfg!(test) || std::env::var_os("ECHO_TEST").is_some() {
        return Ok(format!("{}: {provider:?}", tr("Quota")));
    }
    let lang = lang_code();
    let now = unix_now();
    let cancel = CancelToken::new();
    let cache = super::quota_sources::shared(lang);
    let mut snaps: BTreeMap<String, Snapshot> = BTreeMap::new();

    if matches!(provider, SlashQuotaProvider::All | SlashQuotaProvider::Claude) {
        let mut claude = cache.read("claude", false, &cancel);
        if !claude.available {
            let known = super::quota_sources::view(claude.clone());
            claude.error = echo_core::quota_view::reason(0, &known).into();
        }
        snaps.insert("claude".into(), claude);
    }
    if matches!(provider, SlashQuotaProvider::All | SlashQuotaProvider::ChatGpt) {
        snaps.insert("chatgpt".into(), cache.read("chatgpt", false, &cancel));
    }

    let filter = match provider {
        SlashQuotaProvider::All => "",
        SlashQuotaProvider::Claude => "claude",
        SlashQuotaProvider::ChatGpt => "chatgpt",
    };
    format_quota_report(filter, &snaps, lang, local_tz_offset_secs(now))
}

fn show_model(dir: &Path) -> String {
    let s = settings_store::load(dir).0;
    let label = provider::label(&s.ai_provider);
    let model = provider::model_of(&s, &s.ai_provider);
    if model.is_empty() {
        format!("{}: {label}", tr("Active provider"))
    } else {
        format!("{}: {label} ({model})", tr("Active provider"))
    }
}

fn switch_model(dir: &Path, target: &str) -> ActionExec {
    let clean = target.trim().to_lowercase();
    let next = match clean.as_str() {
        "gemini" => Some("gemini"),
        "chatgpt" | "codex" => Some("chatgpt"),
        "openai" | "gpt" => Some("openai"),
        "claude" | "anthropic" => Some("claude"),
        "claude_code" | "claude-code" => Some("claude_code"),
        "ollama" => Some("ollama"),
        "lmstudio" | "lm-studio" | "lm" => Some("lmstudio"),
        "local" | "builtin" | "built-in" => Some("local"),
        _ => None,
    };
    let Some(id) = next else {
        return ActionExec::Failed(
            tr("Usage: /model [gemini|chatgpt|claude|claude_code|openai|ollama|lmstudio|local]").into(),
        );
    };
    match settings_store::update(dir, |s| s.ai_provider = id.to_string()) {
        Ok(s) => {
            let label = provider::label(&s.ai_provider);
            let model = provider::model_of(&s, &s.ai_provider);
            let body = if model.is_empty() {
                format!("{}: {label}", tr("Switched AI provider to"))
            } else {
                format!("{}: {label} ({model})", tr("Switched AI provider to"))
            };
            ActionExec::Widget {
                widget: Box::new(Widget::Text { title: tr("AI Model").into(), body }),
                effect: None,
                settings_changed: true,
            }
        }
        Err(e) => ActionExec::Failed(e.to_string()),
    }
}

fn generate_password(length: usize) -> Result<String, String> {
    let len = length.clamp(4, 64);
    let mut entropy = Vec::with_capacity(128);
    let a = bar_metrics::random_bytes::<64>().ok_or_else(|| tr("Could not generate random bytes").to_string())?;
    let b = bar_metrics::random_bytes::<64>().ok_or_else(|| tr("Could not generate random bytes").to_string())?;
    entropy.extend_from_slice(&a);
    entropy.extend_from_slice(&b);
    let pwd = bar_faces::password(&entropy, len).ok_or_else(|| tr("Could not generate password").to_string())?;
    if !cfg!(test) && std::env::var_os("ECHO_TEST").is_none() {
        let _ = screen::set_private_text(&pwd);
    }
    Ok(pwd)
}

fn fetch_news_text(dir: &Path, topic: &str) -> Result<String, String> {
    if cfg!(test) || std::env::var_os("ECHO_TEST").is_some() {
        return Ok(format!("• {topic} (test)"));
    }
    let settings = settings_store::load(dir).0;
    let lang = match settings.news_language.trim().to_ascii_lowercase().as_str() {
        "uk" => "uk",
        "en" => "en",
        _ => lang_code(),
    };
    let articles = super::widgets::news_feed(dir, topic, lang, false)?.value;
    let lines: Vec<String> = articles
        .into_iter()
        .take(6)
        .map(|a| format!("• {} ({})", a.title, a.source))
        .collect();
    if lines.is_empty() {
        Err(tr("No news available").into())
    } else {
        Ok(lines.join("\n"))
    }
}
