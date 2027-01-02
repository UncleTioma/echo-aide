//! Widgets shown inside answers: data, state and actions. Drawing lives in the app; work that
//! leaves the process is returned as an `Effect` and comes back as an `Update`.

pub mod ipcalc;
pub mod map;
pub mod password;
pub mod sudoku;

use crate::commands::config::Action as ConfigAction;
use crate::commands::plan::ExecPlan;
use crate::commands::timers::Stopwatch;
use crate::i18n::{language, tr, Language};
use crate::slash::{Action, CryptoQuery, CurrencyQuery, StopwatchOp, WeatherQuery};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[cfg(test)]
mod tests;

/// Lines of command output kept in a widget.
pub const MAX_LINES: usize = 200;

pub fn format_money(value: f64) -> String {
    if value.abs() >= 1.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.6}")
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RateRow {
    pub code: String,
    pub rate: f64,
    pub quote: String,
    #[serde(default)]
    pub buy: Option<f64>,
    #[serde(default)]
    pub sell: Option<f64>,
    #[serde(default)]
    pub change_24h: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    /// "100 USD = 4 150 UAH"; empty for a plain list.
    pub headline: String,
    pub note: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub rows: Vec<(String, String)>,
    #[serde(default)]
    pub items: Vec<RateRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsArticle {
    pub title: String,
    pub link: String,
    pub source: String,
    pub pub_date: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsData {
    pub topic: String,
    #[serde(default)]
    pub stale: bool,
    pub articles: Vec<NewsArticle>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileRow {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hardware {
    pub cpu: f64,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    /// Drive, used GB, total GB.
    pub disks: Vec<(String, f64, f64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProjectRow {
    pub name: String,
    pub path: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Weather {
    #[serde(default)]
    pub sky: crate::hub::SkyData,
    #[serde(default)]
    pub hourly: Vec<crate::hub::Hour>,
    pub city: String,
    pub temp: f64,
    pub min: f64,
    pub max: f64,
    pub condition: String,
    pub wind: f64,
    pub humidity: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FlowRow {
    pub alias: String,
    pub name: String,
    pub description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TermStatus {
    /// Waiting for the user's click: nothing has run.
    Ready,
    Running,
    Done,
    Failed,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum Widget {
    Calculator {
        expression: String,
        result: Option<String>,
    },
    Currency {
        crypto: bool,
        query: (f64, String, String),
        state: Load<Rates>,
    },
    Files {
        query: String,
        state: Load<Vec<FileRow>>,
    },
    Hardware {
        state: Load<Hardware>,
    },
    IpCalc {
        query: String,
        info: Option<ipcalc::SubnetInfo>,
    },
    Map {
        query: String,
        state: Load<Option<map::MapLocation>>,
    },
    News {
        topic: String,
        state: Load<NewsData>,
    },
    Password {
        mode: password::PassMode,
        pass_opts: password::PasswordOptions,
        phrase_opts: password::PassphraseOptions,
        state: Load<String>,
        #[serde(default)]
        history: Vec<String>,
    },
    Projects {
        state: Load<Vec<ProjectRow>>,
    },
    Stopwatch {
        watch: Stopwatch,
    },
    Sudoku {
        difficulty: sudoku::Difficulty,
        clues: usize,
    },
    LaunchConfirmation {
        address: String,
        /// A saved card cannot authorize a new launch.
        #[serde(skip)]
        launch: Option<(String, String)>,
    },
    Terminal {
        command: String,
        lines: Vec<String>,
        status: TermStatus,
        /// Not saved: an old chat can never start a command again.
        #[serde(skip)]
        plan: Option<ExecPlan>,
    },
    Text {
        title: String,
        body: String,
    },
    Timer {
        title: String,
        total_sec: u64,
        /// Absolute deadline, unix ms; also identifies the app's timer.
        ends_ms: i64,
        created_ms: i64,
        is_remind: bool,
        cancelled: bool,
    },
    Weather {
        city: Option<String>,
        state: Load<Weather>,
    },
    Workflow {
        flows: Load<Vec<FlowRow>>,
        /// Alias being run and what it reported.
        run: Option<(String, Load<String>)>,
        #[serde(default)]
        progress: Option<String>,
        #[serde(skip)]
        confirm: Option<WorkflowConfirmPrompt>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowConfirmPrompt {
    pub step: usize,
    pub total: usize,
    pub step_label: String,
    pub prompt: String,
    pub is_command: bool,
}

/// Work the shell has to do for a widget.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Copy(String),
    /// A password: marked so that clipboard histories leave it out.
    CopySecret(String),
    Open(String),
    Launch {
        target: String,
        args: String,
    },
    Reveal(String),
    OpenProject(String),
    Rates {
        crypto: bool,
        amount: f64,
        from: String,
        to: String,
    },
    Weather(Option<String>),
    Geocode(String),
    News {
        topic: String,
        force: bool,
    },
    GeneratePassword {
        mode: password::PassMode,
        pass_opts: password::PasswordOptions,
        phrase_opts: password::PassphraseOptions,
    },
    Files(String),
    Hardware,
    Projects,
    Workflows,
    RunWorkflow(String),
    ConfirmWorkflow(bool),
    Run(ExecPlan),
    /// Internet speed test; `confirmed`: also on a metered connection.
    SpeedTest {
        confirmed: bool,
    },
    Abort,
    StartTimer {
        total_sec: u64,
        title: String,
        is_remind: bool,
        created_ms: i64,
    },
    CancelTimer {
        ends_ms: i64,
    },
}

/// A button press inside a widget.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    Copy(String),
    Open(String),
    OpenTab(String),
    Reveal(String),
    OpenProject(String),
    Refresh,
    SelectRate(String),
    NewsTopic(String),
    IpCidrDelta(i8),
    IpPreset(String),
    PasswordMode(password::PassMode),
    PasswordPreset(password::PassPreset),
    Stopwatch(StopwatchOp),
    StartTimer(u64),
    CancelTimer,
    Run,
    ConfirmLaunch,
    Stop,
    RunWorkflow(String),
    ConfirmWorkflow(bool),
}

/// Results of effects.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Rates(Result<Rates, String>),
    Weather(Result<Weather, String>),
    Geocode(Result<Option<map::MapLocation>, String>),
    News(Result<NewsData, String>),
    Password(Result<String, String>),
    Files(Result<Vec<FileRow>, String>),
    Hardware(Result<Hardware, String>),
    Projects(Result<Vec<ProjectRow>, String>),
    Workflows(Result<Vec<FlowRow>, String>),
    WorkflowProgress(String),
    WorkflowConfirm(WorkflowConfirmPrompt),
    WorkflowDone(Result<String, String>),
    Line(String),
    Exit { code: i32, stopped: bool },
    RunFailed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub label: String,
    pub value: String,
    pub detail: String,
    pub selected: bool,
    pub click: Option<Cmd>,
    pub actions: Vec<(String, Cmd)>,
}

/// What a widget looks like: the one layout every widget is drawn with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub title: String,
    /// The one big value.
    pub hero: String,
    pub note: String,
    pub date: String,
    /// Label, share in 0..=1, value.
    pub meters: Vec<(String, f32, String)>,
    pub rows: Vec<Row>,
    pub mono: Vec<String>,
    pub full_mono: bool,
    pub buttons: Vec<(String, Cmd)>,
}

fn button(label: &str, cmd: Cmd) -> (String, Cmd) {
    (label.to_string(), cmd)
}

fn clock_text(total_sec: u64) -> String {
    let (h, m, s) = (total_sec / 3600, total_sec / 60 % 60, total_sec % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// `mm:ss.t`, the stopwatch's face.
pub fn stopwatch_text(ms: i64) -> String {
    let ms = ms.max(0) as u64;
    format!("{}.{}", clock_text(ms / 1000), ms % 1000 / 100)
}

fn stopwatch_op(op: StopwatchOp) -> &'static str {
    match op {
        StopwatchOp::Start => "start",
        StopwatchOp::Pause => "pause",
        StopwatchOp::Stop => "stop",
        StopwatchOp::Reset => "reset",
        StopwatchOp::Lap => "lap",
    }
}

impl Widget {
    /// The widget answering a slash action and the work it needs; `None` for other actions.
    pub fn from_action(action: &Action, now_ms: i64) -> Option<(Widget, Option<Effect>)> {
        Some(match action {
            Action::Calc { expression, result } => (
                Widget::Calculator {
                    expression: expression.clone(),
                    result: result.as_ref().map(|r| r.formatted.clone()),
                },
                None,
            ),
            Action::Currency { query } => match query {
                CurrencyQuery::Rates => Self::rates(false, 1.0, String::new(), String::new()),
                CurrencyQuery::Convert { amount, from, to } => {
                    Self::rates(false, *amount, from.clone(), to.clone().unwrap_or_default())
                }
            },
            Action::Crypto { query } => match query {
                CryptoQuery::Rates => Self::rates(true, 1.0, String::new(), String::new()),
                CryptoQuery::Convert { amount, from, to } => {
                    Self::rates(true, *amount, from.clone(), to.clone().unwrap_or_default())
                }
            },
            Action::Weather { query } => {
                let WeatherQuery::Forecast { city } = query else { return None };
                (Widget::Weather { city: city.clone(), state: Load::Loading }, Some(Effect::Weather(city.clone())))
            }
            Action::FindFiles { query } => {
                let state = if query.trim().is_empty() {
                    Load::Failed(tr("Type a file name after /find.").into())
                } else {
                    Load::Loading
                };
                let effect = (state == Load::Loading).then(|| Effect::Files(query.clone()));
                (Widget::Files { query: query.clone(), state }, effect)
            }
            Action::ShowStats => (Widget::Hardware { state: Load::Loading }, Some(Effect::Hardware)),
            Action::IpCalc { query } => {
                let info = ipcalc::calculate_subnet(query, None);
                (Widget::IpCalc { query: query.clone(), info }, None)
            }
            Action::ShowNews { topic } => {
                let topic = normalize_news_topic(topic);
                (
                    Widget::News { topic: topic.clone(), state: Load::Loading },
                    Some(Effect::News { topic, force: false }),
                )
            }
            Action::GeneratePassword { length } => {
                let pass_opts = password::PasswordOptions {
                    length: (*length).clamp(4, 64),
                    ..password::PasswordOptions::default()
                };
                let phrase_opts = password::PassphraseOptions::default();
                let mode = password::PassMode::Password;
                (
                    Widget::Password {
                        mode,
                        pass_opts: pass_opts.clone(),
                        phrase_opts: phrase_opts.clone(),
                        state: Load::Loading,
                        history: Vec::new(),
                    },
                    Some(Effect::GeneratePassword { mode, pass_opts, phrase_opts }),
                )
            }
            Action::ProjectLauncher => (Widget::Projects { state: Load::Loading }, Some(Effect::Projects)),
            Action::Stopwatch { op } => {
                let mut watch = Stopwatch::default();
                watch.act(now_ms, stopwatch_op(*op));
                (Widget::Stopwatch { watch }, None)
            }
            Action::StartTimer(timer) => {
                let total_sec = timer.duration.as_secs();
                let widget = Self::timer(total_sec, &timer.label, timer.is_remind, now_ms);
                let effect = Effect::StartTimer {
                    total_sec,
                    title: timer.label.clone(),
                    is_remind: timer.is_remind,
                    created_ms: now_ms,
                };
                (widget, Some(effect))
            }
            Action::ScreenCapture { .. } => return None,
            Action::Map { query } => {
                let q = query.as_deref().unwrap_or("").trim();
                if q.is_empty() {
                    (
                        Widget::Map {
                            query: "Kyiv".into(),
                            state: Load::Ready(Some(map::MapLocation {
                                lat: map::DEFAULT_LAT,
                                lon: map::DEFAULT_LON,
                                display_name: map::DEFAULT_LOCATION_NAME.into(),
                            })),
                        },
                        None,
                    )
                } else {
                    (Widget::Map { query: q.to_string(), state: Load::Loading }, Some(Effect::Geocode(q.to_string())))
                }
            }
            Action::Sudoku => (
                Widget::Sudoku { difficulty: sudoku::Difficulty::Medium, clues: sudoku::Difficulty::Medium.clues() },
                None,
            ),
            Action::ListWorkflows => (
                Widget::Workflow { flows: Load::Loading, run: None, progress: None, confirm: None },
                Some(Effect::Workflows),
            ),
            Action::RunWorkflow { target } => (
                Widget::Workflow {
                    flows: Load::Ready(Vec::new()),
                    run: Some((target.clone(), Load::Loading)),
                    progress: None,
                    confirm: None,
                },
                Some(Effect::RunWorkflow(target.clone())),
            ),
            Action::Whitelisted(valid) => {
                if valid.requires_confirm {
                    if let ConfigAction::Widget { args } = &valid.action {
                        let (address, target, cli) = match valid.name.as_str() {
                            "browser" | "open_browser" => {
                                let url = crate::commands::params::model_browser_url(args.get("url")?).ok()?;
                                (url.clone(), url, String::new())
                            }
                            "rdp" => {
                                let cli = crate::commands::params::rdp_arguments(
                                    args.get("host")?,
                                    args.get("username").map(String::as_str),
                                )
                                .ok()?;
                                (format!("mstsc.exe {cli}"), "mstsc.exe".into(), cli)
                            }
                            _ => return None,
                        };
                        return Some((Widget::LaunchConfirmation { address, launch: Some((target, cli)) }, None));
                    }
                }
                let ConfigAction::Exec { plan } = &valid.action else { return None };
                let status = if valid.requires_confirm { TermStatus::Ready } else { TermStatus::Running };
                let widget = Widget::Terminal {
                    command: valid.preview.clone(),
                    lines: Vec::new(),
                    status,
                    plan: Some(plan.clone()),
                };
                (widget, (!valid.requires_confirm).then(|| Effect::Run(plan.clone())))
            }
            _ => return None,
        })
    }

    fn rates(crypto: bool, amount: f64, from: String, to: String) -> (Widget, Option<Effect>) {
        let effect = Effect::Rates { crypto, amount, from: from.clone(), to: to.clone() };
        (Widget::Currency { crypto, query: (amount, from, to), state: Load::Loading }, Some(effect))
    }

    pub fn timer(total_sec: u64, title: &str, is_remind: bool, now_ms: i64) -> Widget {
        Widget::Timer {
            title: title.to_string(),
            total_sec,
            ends_ms: now_ms.saturating_add((total_sec as i64).saturating_mul(1000)),
            created_ms: now_ms,
            is_remind,
            cancelled: false,
        }
    }

    /// How often the picture changes by itself; `None` for a still widget.
    pub fn tick_every(&self, now_ms: i64) -> Option<Duration> {
        match self {
            Widget::Stopwatch { watch } if watch.running => Some(Duration::from_millis(100)),
            Widget::Timer { ends_ms, cancelled: false, total_sec, .. } if *total_sec > 0 && *ends_ms > now_ms => {
                Some(Duration::from_millis(((*ends_ms - now_ms - 1) % 1000 + 1) as u64))
            }
            _ => None,
        }
    }

    /// Where a surface without the side panel sends `Cmd::OpenTab`: the chat, by slash command.
    pub fn tab_command(&self, tab: &str) -> String {
        match self {
            Widget::Map { query, .. } => format!("/{tab} {query}"),
            _ => format!("/{tab}"),
        }
    }

    /// Waiting for a worker.
    pub fn is_pending(&self) -> bool {
        match self {
            Widget::Currency { state, .. } => *state == Load::Loading,
            Widget::Files { state, .. } => *state == Load::Loading,
            Widget::Hardware { state } => *state == Load::Loading,
            Widget::Map { state, .. } => *state == Load::Loading,
            Widget::News { state, .. } => *state == Load::Loading,
            Widget::Password { state, .. } => *state == Load::Loading,
            Widget::Projects { state } => *state == Load::Loading,
            Widget::Weather { state, .. } => *state == Load::Loading,
            Widget::Workflow { flows, run, .. } => *flows == Load::Loading || matches!(run, Some((_, Load::Loading))),
            Widget::Terminal { status, .. } => *status == TermStatus::Running,
            _ => false,
        }
    }

    /// Runs inside this panel, so closing would lose it.
    pub fn runs_here(&self) -> bool {
        match self {
            Widget::Stopwatch { watch } => watch.running,
            Widget::Terminal { status, .. } => *status == TermStatus::Running,
            Widget::Workflow { run, progress, confirm, .. } => {
                matches!(run, Some((_, Load::Loading))) || progress.is_some() || confirm.is_some()
            }
            _ => false,
        }
    }

    /// A widget read back from disk has no worker any more.
    pub fn settle(&mut self) {
        let gone = || tr("Interrupted").to_string();
        match self {
            Widget::Currency { state, .. } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::Files { state, .. } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::Hardware { state } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::Map { state, .. } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::News { state, .. } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::Password { state, .. } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::Projects { state } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::Weather { state, .. } if *state == Load::Loading => *state = Load::Failed(gone()),
            Widget::Workflow { flows, run, progress, confirm } => {
                if *flows == Load::Loading {
                    *flows = Load::Failed(gone());
                }
                if let Some((_, state @ Load::Loading)) = run {
                    *state = Load::Failed(gone());
                }
                *progress = None;
                *confirm = None;
            }
            Widget::Terminal { status, .. } if *status == TermStatus::Running => *status = TermStatus::Stopped,
            _ => {}
        }
    }

    pub fn press(&mut self, cmd: &Cmd, now_ms: i64) -> Option<Effect> {
        match (cmd, &mut *self) {
            (Cmd::Copy(text), Widget::Password { .. }) => Some(Effect::CopySecret(text.clone())),
            (Cmd::Copy(text), _) => Some(Effect::Copy(text.clone())),
            (Cmd::Open(path), _) => Some(Effect::Open(path.clone())),
            (Cmd::OpenTab(_), _) => None,
            (Cmd::Reveal(path), _) => Some(Effect::Reveal(path.clone())),
            (Cmd::OpenProject(path), _) => Some(Effect::OpenProject(path.clone())),
            (Cmd::Stopwatch(op), Widget::Stopwatch { watch }) => {
                watch.act(now_ms, stopwatch_op(*op));
                None
            }
            (Cmd::StartTimer(sec), Widget::Timer { .. }) => {
                *self = Self::timer(*sec, "", false, now_ms);
                Some(Effect::StartTimer { total_sec: *sec, title: String::new(), is_remind: false, created_ms: now_ms })
            }
            (Cmd::CancelTimer, Widget::Timer { cancelled, ends_ms, .. }) => {
                *cancelled = true;
                Some(Effect::CancelTimer { ends_ms: *ends_ms })
            }
            (Cmd::ConfirmLaunch, Widget::LaunchConfirmation { launch, .. }) => {
                let (target, args) = launch.take()?;
                Some(Effect::Launch { target, args })
            }
            (Cmd::Run, Widget::Terminal { status, plan, lines, .. }) if *status != TermStatus::Running => {
                let plan = plan.clone()?;
                *status = TermStatus::Running;
                lines.clear();
                Some(Effect::Run(plan))
            }
            (Cmd::Stop, Widget::Terminal { status: TermStatus::Running, .. }) => Some(Effect::Abort),
            (Cmd::RunWorkflow(alias), Widget::Workflow { run, progress, confirm, .. }) => {
                if matches!(run, Some((_, Load::Loading))) {
                    return None;
                }
                *run = Some((alias.clone(), Load::Loading));
                *progress = None;
                *confirm = None;
                Some(Effect::RunWorkflow(alias.clone()))
            }
            (Cmd::ConfirmWorkflow(approved), Widget::Workflow { confirm, .. }) => {
                confirm.take()?;
                Some(Effect::ConfirmWorkflow(*approved))
            }
            (Cmd::Refresh, Widget::Currency { crypto, query, state }) => {
                *state = Load::Loading;
                Some(Effect::Rates { crypto: *crypto, amount: query.0, from: query.1.clone(), to: query.2.clone() })
            }
            (Cmd::SelectRate(code), Widget::Currency { crypto, query, state: Load::Ready(rates) }) => {
                if let Some(item) = rates.items.iter().find(|r| r.code.eq_ignore_ascii_case(code)).cloned() {
                    let quote = if item.quote.is_empty() { query.2.clone() } else { item.quote.clone() };
                    let amount = if rates.amount > 0.0 {
                        rates.amount
                    } else if query.0 > 0.0 {
                        query.0
                    } else {
                        1.0
                    };
                    let result = amount * item.rate;
                    query.1 = item.code.clone();
                    if !quote.is_empty() {
                        query.2 = quote.clone();
                    }
                    rates.from = item.code.clone();
                    rates.to = quote.clone();
                    rates.headline =
                        format!("{} {} = {} {}", format_money(amount), item.code, format_money(result), quote);
                    if let (true, Some(ch)) = (*crypto, item.change_24h) {
                        rates.date = format!("{ch:+.2}% / 24h");
                    }
                }
                None
            }
            (Cmd::Refresh, Widget::Weather { city, state }) => {
                *state = Load::Loading;
                Some(Effect::Weather(city.clone()))
            }
            (Cmd::Refresh, Widget::Map { query, state }) => {
                *state = Load::Loading;
                Some(Effect::Geocode(query.clone()))
            }
            (Cmd::Refresh, Widget::News { topic, state }) => {
                *state = Load::Loading;
                Some(Effect::News { topic: topic.clone(), force: true })
            }
            (Cmd::NewsTopic(next), Widget::News { topic, state }) => {
                *topic = normalize_news_topic(next);
                *state = Load::Loading;
                Some(Effect::News { topic: topic.clone(), force: false })
            }
            (Cmd::IpCidrDelta(delta), Widget::IpCalc { query, info }) => {
                let cidr = info.as_ref().map_or(24, |i| i.cidr);
                let next = (i16::from(cidr) + i16::from(*delta)).clamp(1, 32) as u8;
                let base_ip = info.as_ref().map_or_else(
                    || query.split('/').next().unwrap_or("192.168.1.1").trim().to_string(),
                    |i| i.ip.clone(),
                );
                *query = format!("{base_ip}/{next}");
                *info = ipcalc::calculate_subnet(query, None);
                None
            }
            (Cmd::IpPreset(preset), Widget::IpCalc { query, info }) => {
                *query = preset.clone();
                *info = ipcalc::calculate_subnet(query, None);
                None
            }
            (Cmd::Refresh, Widget::Password { mode, pass_opts, phrase_opts, state, .. }) => {
                *state = Load::Loading;
                Some(Effect::GeneratePassword {
                    mode: *mode,
                    pass_opts: pass_opts.clone(),
                    phrase_opts: phrase_opts.clone(),
                })
            }
            (Cmd::PasswordMode(next_mode), Widget::Password { mode, pass_opts, phrase_opts, state, .. }) => {
                *mode = *next_mode;
                *state = Load::Loading;
                Some(Effect::GeneratePassword {
                    mode: *mode,
                    pass_opts: pass_opts.clone(),
                    phrase_opts: phrase_opts.clone(),
                })
            }
            (Cmd::PasswordPreset(preset), Widget::Password { mode, pass_opts, phrase_opts, state, .. }) => {
                *mode = password::PassMode::Password;
                *pass_opts = password::PasswordOptions::from_preset(*preset);
                *state = Load::Loading;
                Some(Effect::GeneratePassword {
                    mode: *mode,
                    pass_opts: pass_opts.clone(),
                    phrase_opts: phrase_opts.clone(),
                })
            }
            (Cmd::Refresh, Widget::Hardware { state }) => {
                *state = Load::Loading;
                Some(Effect::Hardware)
            }
            (Cmd::Refresh, Widget::Projects { state }) => {
                *state = Load::Loading;
                Some(Effect::Projects)
            }
            _ => None,
        }
    }

    pub fn apply(&mut self, update: Update) {
        fn load<T>(result: Result<T, String>) -> Load<T> {
            result.map_or_else(Load::Failed, Load::Ready)
        }
        match (&mut *self, update) {
            (Widget::Currency { state, .. }, Update::Rates(r)) => *state = load(r),
            (Widget::Weather { state, .. }, Update::Weather(r)) => *state = load(r),
            (Widget::Map { state, .. }, Update::Geocode(r)) => *state = load(r),
            (Widget::News { state, .. }, Update::News(r)) => *state = load(r),
            (Widget::Password { state, history, .. }, Update::Password(r)) => {
                *state = load(r);
                if let Load::Ready(pw) = state {
                    history.retain(|h| h != pw);
                    history.insert(0, pw.clone());
                    history.truncate(6);
                }
            }
            (Widget::Files { state, .. }, Update::Files(r)) => *state = load(r),
            (Widget::Hardware { state }, Update::Hardware(r)) => *state = load(r),
            (Widget::Projects { state }, Update::Projects(r)) => *state = load(r),
            (Widget::Workflow { flows, .. }, Update::Workflows(r)) => *flows = load(r),
            (Widget::Workflow { progress, confirm, .. }, Update::WorkflowProgress(text)) => {
                *progress = Some(text);
                *confirm = None;
            }
            (Widget::Workflow { confirm, .. }, Update::WorkflowConfirm(prompt)) => {
                *confirm = Some(prompt);
            }
            (Widget::Workflow { run: Some((_, state)), progress, confirm, .. }, Update::WorkflowDone(r)) => {
                *state = load(r);
                *progress = None;
                *confirm = None;
            }
            (Widget::Terminal { lines, .. }, Update::Line(line)) => {
                if lines.len() == MAX_LINES {
                    lines.remove(0);
                }
                lines.push(line);
            }
            (Widget::Terminal { status, lines, .. }, Update::Exit { code, stopped }) => {
                *status = match (stopped, code) {
                    (true, _) => TermStatus::Stopped,
                    (false, 0) => TermStatus::Done,
                    _ => TermStatus::Failed,
                };
                if *status == TermStatus::Failed {
                    lines.push(format!("{} {code}", tr("Exit code")));
                }
            }
            (Widget::Terminal { status, lines, .. }, Update::RunFailed(e)) => {
                *status = TermStatus::Failed;
                lines.push(e);
            }
            _ => {}
        }
    }

    pub fn card(&self, now_ms: i64) -> Card {
        let mut card = Card::default();
        match self {
            Widget::Calculator { expression, result } => {
                card.title = tr("Calculator").into();
                card.note = expression.clone();
                match result {
                    Some(result) => {
                        card.hero = result.clone();
                        card.buttons.push(button(tr("Copy"), Cmd::Copy(result.clone())));
                    }
                    None => card.note = format!("{}: {expression}", tr("Cannot calculate")),
                }
            }
            Widget::Currency { crypto, query, state } => {
                card.title = if *crypto { tr("Crypto") } else { tr("Currency") }.into();
                if let Some(rates) = loaded(state, &mut card) {
                    card.hero = rates.headline.clone();
                    card.note = rates.note.clone();
                    card.date = rates.date.clone();
                    if !rates.items.is_empty() {
                        let active_from = if rates.from.is_empty() { &query.1 } else { &rates.from };
                        card.rows = rates
                            .items
                            .iter()
                            .map(|item| {
                                let detail = match (item.buy, item.sell, item.change_24h) {
                                    (Some(b), Some(s), _) => format!("{}: {b:.2}  {}: {s:.2}", tr("B"), tr("S")),
                                    (_, _, Some(ch)) => format!("{ch:+.2}%"),
                                    _ => String::new(),
                                };
                                Row {
                                    label: item.code.clone(),
                                    value: format!("{} {}", format_money(item.rate), item.quote),
                                    detail,
                                    selected: item.code.eq_ignore_ascii_case(active_from),
                                    click: Some(Cmd::SelectRate(item.code.clone())),
                                    actions: Vec::new(),
                                }
                            })
                            .collect();
                    } else {
                        card.rows = rates
                            .rows
                            .iter()
                            .map(|(l, v)| Row { label: l.clone(), value: v.clone(), ..Row::default() })
                            .collect();
                    }
                    if !rates.headline.is_empty() {
                        card.buttons.push(button(tr("Copy"), Cmd::Copy(rates.headline.clone())));
                    }
                }
                if !self.is_pending() {
                    card.buttons.push(button(tr("Refresh"), Cmd::Refresh));
                }
            }
            Widget::Files { query, state } => {
                card.title = format!("{}: {query}", tr("Files"));
                if let Some(files) = loaded(state, &mut card) {
                    if files.is_empty() {
                        card.note = tr("Nothing found").into();
                    }
                    card.rows = files
                        .iter()
                        .map(|f| Row {
                            label: f.name.clone(),
                            value: f.path.clone(),
                            actions: vec![
                                button(tr("Open"), Cmd::Open(f.path.clone())),
                                button(tr("Show"), Cmd::Reveal(f.path.clone())),
                                button(tr("Copy"), Cmd::Copy(f.path.clone())),
                            ],
                            ..Row::default()
                        })
                        .collect();
                }
            }
            Widget::Hardware { state } => {
                card.title = tr("System").into();
                if let Some(hw) = loaded(state, &mut card) {
                    let share = |used: f64, total: f64| (used / total.max(0.001)).clamp(0.0, 1.0) as f32;
                    let gb = |used: f64, total: f64| format!("{used:.1} / {total:.1} {}", tr("GB"));
                    card.meters.push(("CPU".into(), share(hw.cpu, 100.0), format!("{:.0}%", hw.cpu)));
                    card.meters.push((
                        "RAM".into(),
                        share(hw.ram_used_gb, hw.ram_total_gb),
                        gb(hw.ram_used_gb, hw.ram_total_gb),
                    ));
                    card.meters.extend(
                        hw.disks.iter().map(|(d, used, total)| (d.clone(), share(*used, *total), gb(*used, *total))),
                    );
                }
                if !self.is_pending() {
                    card.buttons.push(button(tr("Refresh"), Cmd::Refresh));
                }
            }
            Widget::IpCalc { info, .. } => {
                card.title = tr("IP Calculator").into();
                if let Some(info) = info {
                    card.hero = format!("{}/{}", info.network_address, info.cidr);
                    card.note = format!("/{} ({})", info.cidr, info.subnet_mask);
                    let row = |label: &str, value: String, copy: bool| Row {
                        label: label.into(),
                        actions: if copy { vec![button(tr("Copy"), Cmd::Copy(value.clone()))] } else { Vec::new() },
                        value,
                        ..Row::default()
                    };
                    let range = format!("{} — {}", info.first_usable_host, info.last_usable_host);
                    card.rows = vec![
                        row(tr("Network"), info.network_address.clone(), true),
                        row(tr("Broadcast"), info.broadcast_address.clone(), true),
                        row(tr("Host range"), range.clone(), true),
                        row(tr("Subnet mask"), info.subnet_mask.clone(), true),
                        row(tr("Wildcard"), info.wildcard_mask.clone(), true),
                        row(
                            tr("Usable hosts"),
                            format!(
                                "{} / {}",
                                ipcalc::format_count(info.usable_hosts),
                                ipcalc::format_count(info.total_hosts)
                            ),
                            false,
                        ),
                        row(tr("Class / Type"), format!("{} · {}", tr(&info.ip_class), tr(&info.ip_type)), false),
                    ];
                    let summary = format!(
                        "{}/{} ({})\n{}: {}\n{}: {}\n{}: {}",
                        info.network_address,
                        info.cidr,
                        info.subnet_mask,
                        tr("Network"),
                        info.network_address,
                        tr("Broadcast"),
                        info.broadcast_address,
                        tr("Host range"),
                        range
                    );
                    card.buttons.push(button("/−", Cmd::IpCidrDelta(-1)));
                    card.buttons.push(button("/+", Cmd::IpCidrDelta(1)));
                    card.buttons.push(button(tr("Copy"), Cmd::Copy(summary)));
                } else {
                    card.note = tr("Invalid IP address (e.g. 192.168.1.1/24)").into();
                }
                for preset in ["192.168.1.1/24", "10.0.0.1/16", "172.16.0.1/12", "10.10.10.1/30"] {
                    card.buttons.push(button(preset, Cmd::IpPreset(preset.into())));
                }
            }
            Widget::Map { query, state } => {
                card.title = tr("Map").into();
                if let Some(found) = loaded(state, &mut card) {
                    match found {
                        Some(loc) => {
                            card.hero = loc.display_name.clone();
                            card.note = map::format_coords(loc.lat, loc.lon);
                            card.rows.push(Row {
                                label: tr("Coordinates").into(),
                                value: card.note.clone(),
                                actions: vec![button(tr("Copy"), Cmd::Copy(card.note.clone()))],
                                ..Row::default()
                            });
                            card.buttons.push(button(tr("Open Map"), Cmd::OpenTab("map".into())));
                            card.buttons
                                .push(button(tr("Google Maps"), Cmd::Open(map::google_maps_url(loc.lat, loc.lon))));
                        }
                        None => {
                            card.note = format!("{}: {query}", tr("Location not found"));
                            card.buttons.push(button(tr("Open Map"), Cmd::OpenTab("map".into())));
                            if !query.trim().is_empty() {
                                card.buttons
                                    .push(button(tr("Google Maps"), Cmd::Open(map::google_maps_search_url(query))));
                            }
                        }
                    }
                }
                if !self.is_pending() {
                    card.buttons.push(button(tr("Refresh"), Cmd::Refresh));
                }
            }
            Widget::News { topic, state } => {
                card.title = format!("{} · {}", tr("News"), tr(news_topic_label(topic)));
                if let Some(data) = loaded(state, &mut card) {
                    if data.stale {
                        card.note = tr("Cached (offline)").into();
                    } else if data.articles.is_empty() {
                        card.note = tr("Nothing found").into();
                    }
                    card.rows = data
                        .articles
                        .iter()
                        .take(8)
                        .map(|a| Row {
                            label: a.title.clone(),
                            value: if a.pub_date.is_empty() {
                                a.source.clone()
                            } else {
                                format!("{} · {}", a.source, a.pub_date)
                            },
                            actions: if a.link.is_empty() {
                                Vec::new()
                            } else {
                                vec![button(tr("Open"), Cmd::Open(a.link.clone()))]
                            },
                            ..Row::default()
                        })
                        .collect();
                }
                if !self.is_pending() {
                    card.buttons.push(button(tr("Refresh"), Cmd::Refresh));
                    for id in news_topics(language() == Language::Uk) {
                        card.buttons.push(button(tr(news_topic_label(id)), Cmd::NewsTopic((*id).into())));
                    }
                }
            }
            Widget::Password { mode, pass_opts, phrase_opts, state, history } => {
                card.title = tr("Passwords").into();
                if let Some(pw) = loaded(state, &mut card) {
                    card.hero = pw.clone();
                    card.note = match mode {
                        password::PassMode::Password => {
                            format!("{} · {} {}", tr("Password"), pass_opts.length, tr("chars"))
                        }
                        password::PassMode::Passphrase => {
                            format!("{} · {} {}", tr("Passphrase"), phrase_opts.word_count, tr("words"))
                        }
                    };
                    card.rows = history
                        .iter()
                        .skip(1)
                        .take(5)
                        .map(|prev| Row {
                            label: prev.clone(),
                            actions: vec![button(tr("Copy"), Cmd::Copy(prev.clone()))],
                            ..Row::default()
                        })
                        .collect();
                    card.buttons.push(button(tr("Copy"), Cmd::Copy(pw.clone())));
                }
                if !self.is_pending() {
                    card.buttons.push(button(tr("New"), Cmd::Refresh));
                    let (mode_label, next_mode) = match mode {
                        password::PassMode::Password => (tr("Passphrase"), password::PassMode::Passphrase),
                        password::PassMode::Passphrase => (tr("Password"), password::PassMode::Password),
                    };
                    card.buttons.push(button(mode_label, Cmd::PasswordMode(next_mode)));
                    card.buttons.push(button(tr("PIN (6)"), Cmd::PasswordPreset(password::PassPreset::Pin)));
                    card.buttons
                        .push(button(tr("No similar (16)"), Cmd::PasswordPreset(password::PassPreset::Readable)));
                    card.buttons
                        .push(button(tr("Letters + digits"), Cmd::PasswordPreset(password::PassPreset::Balanced)));
                    card.buttons.push(button(tr("Max (24)"), Cmd::PasswordPreset(password::PassPreset::Secure)));
                }
            }
            Widget::Projects { state } => {
                card.title = tr("Projects").into();
                if let Some(list) = loaded(state, &mut card) {
                    if list.is_empty() {
                        card.note = tr("Nothing found").into();
                    }
                    card.rows = list
                        .iter()
                        .map(|p| Row {
                            label: p.name.clone(),
                            value: p.kind.clone(),
                            actions: vec![button(tr("Open"), Cmd::OpenProject(p.path.clone()))],
                            ..Row::default()
                        })
                        .collect();
                }
                if !self.is_pending() {
                    card.buttons.push(button(tr("Refresh"), Cmd::Refresh));
                }
            }
            Widget::Stopwatch { watch } => {
                card.title = tr("Stopwatch").into();
                card.hero = stopwatch_text(watch.elapsed_ms(now_ms));
                card.rows = watch
                    .laps
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(i, ms)| Row {
                        label: format!("{} {}", tr("Lap"), i + 1),
                        value: stopwatch_text(*ms),
                        ..Row::default()
                    })
                    .collect();
                if watch.running {
                    card.buttons.push(button(tr("Pause"), Cmd::Stopwatch(StopwatchOp::Pause)));
                    card.buttons.push(button(tr("Lap"), Cmd::Stopwatch(StopwatchOp::Lap)));
                } else {
                    card.buttons.push(button(tr("Start"), Cmd::Stopwatch(StopwatchOp::Start)));
                }
                card.buttons.push(button(tr("Reset"), Cmd::Stopwatch(StopwatchOp::Reset)));
            }
            Widget::Sudoku { difficulty, clues } => {
                card.title = tr("Sudoku").into();
                card.hero = tr(difficulty.label()).into();
                card.note = format!("{clues} / 81 {}", tr("clues"));
                card.buttons.push(button(tr("Play Sudoku"), Cmd::OpenTab("sudoku".into())));
            }
            Widget::LaunchConfirmation { address, launch } => {
                card.title = tr("Confirmation required").into();
                card.full_mono = true;
                let chars: Vec<_> = address.chars().collect();
                card.mono = chars.chunks(20).map(|line| line.iter().collect()).collect();
                if launch.is_some() {
                    card.buttons.push(button(tr("Open"), Cmd::ConfirmLaunch));
                }
            }
            Widget::Terminal { command, lines, status, plan } => {
                card.title = tr("Terminal").into();
                card.note = format!("> {command}");
                card.mono = lines.clone();
                card.hero = match status {
                    TermStatus::Ready => String::new(),
                    TermStatus::Running => tr("Running").into(),
                    TermStatus::Done => tr("Done").into(),
                    TermStatus::Failed => tr("Failed").into(),
                    TermStatus::Stopped => tr("Stopped").into(),
                };
                if *status == TermStatus::Running {
                    card.buttons.push(button(tr("Stop"), Cmd::Stop));
                } else if plan.is_some() {
                    card.buttons.push(button(tr("Run"), Cmd::Run));
                }
                if !lines.is_empty() {
                    card.buttons.push(button(tr("Copy"), Cmd::Copy(lines.join("\n"))));
                }
            }
            Widget::Text { title, body } => {
                card.title = title.clone();
                card.mono = body.lines().map(str::to_string).collect();
            }
            Widget::Timer { title, total_sec, ends_ms, is_remind, cancelled, .. } => {
                card.title = if *is_remind { tr("Reminder") } else { tr("Timer") }.into();
                card.note = title.clone();
                if *total_sec == 0 {
                    for minutes in [1, 5, 15, 25] {
                        card.buttons.push((format!("{minutes} {}", tr("min")), Cmd::StartTimer(minutes * 60)));
                    }
                } else if *cancelled {
                    card.hero = tr("Cancelled").into();
                } else {
                    // Rounded up, so "00:00" appears only when it is over.
                    let left = ((*ends_ms - now_ms).max(0) as u64).div_ceil(1000);
                    let done = (1.0 - left as f32 / *total_sec as f32).clamp(0.0, 1.0);
                    card.hero = if left == 0 { tr("Time is up").into() } else { clock_text(left) };
                    card.meters.push((String::new(), done, clock_text(*total_sec)));
                    if left > 0 {
                        card.buttons.push(button(tr("Cancel"), Cmd::CancelTimer));
                    }
                }
            }
            Widget::Weather { city, state } => {
                card.title = tr("Weather").into();
                card.note = city.clone().unwrap_or_default();
                if let Some(w) = loaded(state, &mut card) {
                    card.title = format!("{} · {}", tr("Weather"), w.city);
                    card.hero = format!("{:.0}°", w.temp);
                    card.note = w.condition.clone();
                    let row = |label: &str, value: String| Row { label: label.into(), value, ..Row::default() };
                    card.rows = vec![
                        row(tr("Min / max"), format!("{:.0}° / {:.0}°", w.min, w.max)),
                        row(tr("Wind"), format!("{:.0} {}", w.wind, tr("km/h"))),
                        row(tr("Humidity"), format!("{}%", w.humidity)),
                    ];
                    card.rows.extend(w.sky.daily.iter().skip(1).take(7).map(|d| {
                        let label = crate::weather::weekday(&d.date).unwrap_or(d.date.as_str());
                        row(label, crate::weather::temp_range(d.min, d.max))
                    }));
                }
                if !self.is_pending() {
                    card.buttons.push(button(tr("Refresh"), Cmd::Refresh));
                }
            }
            Widget::Workflow { flows, run, progress, confirm } => {
                card.title = tr("Workflows").into();
                match run {
                    Some((alias, Load::Loading)) => {
                        if let Some(c) = confirm {
                            let (title, ok_lbl, cancel_lbl) = crate::workflows::confirm_labels(c.is_command);
                            card.note = if c.step > 0 && c.total > 0 {
                                format!("{alias}: {title} ({}/{})", c.step, c.total)
                            } else {
                                format!("{alias}: {title}")
                            };
                            card.rows.push(Row {
                                label: c.prompt.clone(),
                                value: c.step_label.clone(),
                                ..Row::default()
                            });
                            card.buttons.push((ok_lbl.into(), Cmd::ConfirmWorkflow(true)));
                            card.buttons.push((cancel_lbl.into(), Cmd::ConfirmWorkflow(false)));
                        } else if let Some(p) = progress {
                            card.note = format!("{alias}: {p}");
                        } else {
                            card.note = format!("{alias}: {}", tr("Running"));
                        }
                    }
                    Some((alias, Load::Ready(text) | Load::Failed(text))) => card.note = format!("{alias}: {text}"),
                    None => {}
                }
                if confirm.is_none() {
                    if let Some(list) = loaded(flows, &mut card) {
                        if list.is_empty() && run.is_none() {
                            card.note = tr("No workflows yet").into();
                        }
                        card.rows = list
                            .iter()
                            .map(|f| Row {
                                label: f.name.clone(),
                                value: f.description.clone(),
                                actions: vec![button(tr("Run"), Cmd::RunWorkflow(f.alias.clone()))],
                                ..Row::default()
                            })
                            .collect();
                    }
                }
            }
        }
        card
    }

    /// The password this card shows: a copy with it must stay out of clipboard histories.
    pub fn secret(&self) -> Option<&str> {
        match self {
            Widget::Password { state: Load::Ready(value), .. } => Some(value),
            _ => None,
        }
    }

    /// Plain text of the card: for voice, hand-offs and the model's history.
    pub fn summary(&self, now_ms: i64) -> String {
        let card = self.card(now_ms);
        let mut out = vec![card.title, card.hero, card.note, card.date];
        out.extend(card.meters.into_iter().map(|(l, _, v)| format!("{l} {v}")));
        out.extend(card.rows.into_iter().take(10).map(|r| format!("{} {}", r.label, r.value)));
        out.extend(card.mono.into_iter().take(20));
        out.retain(|s| !s.trim().is_empty());
        out.join("\n")
    }
}

pub fn normalize_news_topic(raw: &str) -> String {
    match raw.trim().to_lowercase().as_str() {
        "ai" | "штучний інтелект" | "ші" => "ai".into(),
        "ua" | "ukraine" | "україна" | "укр" => "ua".into(),
        "world" | "світ" => "world".into(),
        "science" | "наука" | "космос" => "science".into(),
        "business" | "finance" | "бізнес" | "фінанси" => "business".into(),
        "gaming" | "games" | "геймінг" | "ігри" => "gaming".into(),
        _ => "it".into(),
    }
}

fn news_topic_label(topic: &str) -> &'static str {
    match topic {
        "ai" => "AI",
        "ua" => "Ukraine",
        "world" => "World",
        "science" => "Science",
        "business" => "Business",
        "gaming" => "Gaming",
        _ => "IT",
    }
}

fn news_topics(uk: bool) -> &'static [&'static str] {
    if uk {
        &["it", "ai", "ua", "science", "business", "gaming"]
    } else {
        &["it", "ai", "world", "science", "business", "gaming"]
    }
}

/// The value when it is there; otherwise the card says why not.
fn loaded<'a, T>(state: &'a Load<T>, card: &mut Card) -> Option<&'a T> {
    match state {
        Load::Ready(value) => Some(value),
        Load::Loading => {
            card.note = tr("Loading…").into();
            None
        }
        Load::Failed(e) => {
            card.note = e.clone();
            None
        }
    }
}
