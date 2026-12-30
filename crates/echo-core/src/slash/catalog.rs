use crate::catalog::slugify;
use crate::commands::CommandsConfig;
use crate::i18n::{language, tr, tr_args};
use crate::resolve::{generic, registry};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Widget,
    System,
    Model,
    Terminal,
    Project,
    Workflow,
}

impl Category {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Widget => "widget",
            Self::System => "system",
            Self::Model => "model",
            Self::Terminal => "terminal",
            Self::Project => "project",
            Self::Workflow => "workflow",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub example: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args_hint: Option<String>,
    pub category: Category,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    pub requires_args: bool,
    pub score: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppItem {
    pub slug: String,
    pub name: String,
    pub exec_path: String,
    pub source: String,
    pub usage_count: u32,
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectItem {
    pub name: String,
    pub path: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkflowItem {
    pub alias: String,
    pub name: String,
}

#[derive(Clone, Copy, Default)]
pub struct CatalogExtras<'a> {
    pub projects: &'a [ProjectItem],
    pub workflows: &'a [WorkflowItem],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SlashSuggestion<'a> {
    pub command: &'a SlashCommand,
    pub match_score: i64,
}

const BUILTIN_NAMES: &[&str] = &[
    "quota",
    "bin",
    "record",
    "wintheme",
    "weather",
    "wt",
    "browser",
    "settings",
    "model",
    "calc",
    "currency",
    "crypto",
    "timer",
    "remind",
    "stopwatch",
    "stats",
    "speedtest",
    "find",
    "project",
    "code",
    "cursor",
    "antigravity",
    "pass",
    "ip",
    "news",
    "screen",
    "ocr",
    "map",
    "sudoku",
    "workflow",
];

pub fn builtin_names() -> &'static [&'static str] {
    BUILTIN_NAMES
}

const LEGACY_SLASH_SYNONYMS: &[(&str, &[&str])] = &[
    ("record", &["запис", "rec", "dictaphone"]),
    ("weather", &["прогноз", "forecast"]),
    ("calc", &["порахуй", "calculate"]),
    ("remind", &["нагадай", "reminder"]),
    ("speedtest", &["speed", "спідтест"]),
    ("find", &["пошук", "знайти", "file", "search"]),
    ("project", &["проєкт", "проєкти", "projects", "dev"]),
    ("ip", &["маска", "ipcalc", "subnet"]),
    ("news", &["статті", "articles"]),
    ("screen", &["екран", "capture", "screenshot"]),
    ("ocr", &["розпізнати", "recognize"]),
    ("map", &["карта", "мапа"]),
    ("sudoku", &["судоку"]),
    ("workflow", &["аліас", "workflows", "alias"]),
    ("wintheme", &["тема-віндовс", "темавіндовс", "windowstheme"]),
];

static BUILTIN_KEYWORDS: LazyLock<HashMap<&'static str, Vec<String>>> = LazyLock::new(build_builtin_keywords);

fn build_builtin_keywords() -> HashMap<&'static str, Vec<String>> {
    let mut kw: HashMap<&'static str, Vec<String>> = HashMap::with_capacity(BUILTIN_NAMES.len());
    let mut seen: HashMap<&'static str, HashSet<String>> = HashMap::with_capacity(BUILTIN_NAMES.len());

    let mut add_kw = |target: &'static str, word: &str| {
        let lw = word.trim().to_lowercase();
        if lw.is_empty() || lw.contains(' ') || lw == target {
            return;
        }
        let set = seen.entry(target).or_default();
        if set.insert(lw.clone()) {
            kw.entry(target).or_default().push(lw);
        }
    };

    for cmd in &registry().commands {
        let raw_target = if !cmd.run.slash.is_empty() {
            cmd.run.slash.trim_start_matches('/').split_whitespace().next().unwrap_or("")
        } else if !cmd.run.dispatch.is_empty() {
            cmd.run.dispatch.as_str()
        } else if !cmd.run.ui.is_empty() {
            cmd.run.ui.as_str()
        } else if !cmd.complete.is_empty() {
            cmd.complete.trim_start_matches('/').split_whitespace().next().unwrap_or("")
        } else {
            ""
        };
        let target_lower = raw_target.trim().to_lowercase();
        let Some(&target) = BUILTIN_NAMES.iter().find(|&&n| n == target_lower) else {
            continue;
        };
        for name in &cmd.names {
            add_kw(target, name);
        }
        if target == "record" {
            for word in &cmd.keywords {
                add_kw(target, word);
            }
        }
    }

    for &(target, words) in LEGACY_SLASH_SYNONYMS {
        for &word in words {
            add_kw(target, word);
        }
    }

    kw
}

pub fn canonical_builtin(word: &str) -> Option<&'static str> {
    let lw = word.trim().to_lowercase();
    if let Some(&name) = BUILTIN_NAMES.iter().find(|&&n| n == lw) {
        return Some(name);
    }
    for (&name, keywords) in BUILTIN_KEYWORDS.iter() {
        if keywords.iter().any(|k| k == &lw) {
            return Some(name);
        }
    }
    None
}

pub fn canonicalize_command(cmd: &str) -> String {
    let cmd = cmd.trim();
    let Some(first_raw) = cmd.split_whitespace().next() else {
        return cmd.to_string();
    };
    let first = first_raw.to_lowercase();
    let Some(canonical) = canonical_builtin(&first) else {
        return cmd.to_string();
    };
    if canonical == "crypto"
        && matches!(first.as_str(), "btc" | "eth" | "bitcoin" | "біткоїн" | "біткоін" | "ethereum")
    {
        return format!("{canonical} {cmd}");
    }
    let rest = cmd.strip_prefix(first_raw).unwrap_or("");
    format!("{canonical}{rest}")
}

struct CatalogRow {
    name: &'static str,
    description_key: &'static str,
    example_key: &'static str,
    localize_example: bool,
    args_hint: Option<&'static str>,
}

const CATALOG_ROWS: &[CatalogRow] = &[
    CatalogRow {
        name: "/quota",
        description_key: "Used Claude and ChatGPT quotas",
        example_key: "/quota claude",
        localize_example: false,
        args_hint: Some("[claude|chatgpt]"),
    },
    CatalogRow {
        name: "/bin",
        description_key: "Open Recycle Bin",
        example_key: "/bin",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/record",
        description_key: "Voice recorder: start or stop recording",
        example_key: "/record",
        localize_example: false,
        args_hint: Some("[stop|pause|mic]"),
    },
    CatalogRow {
        name: "/wintheme",
        description_key: "Windows theme: toggle light/dark (/wintheme light|dark)",
        example_key: "/wintheme",
        localize_example: false,
        args_hint: Some("[light|dark|toggle]"),
    },
    CatalogRow {
        name: "/wintheme light",
        description_key: "Switch Windows to light theme",
        example_key: "/wintheme light",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/wintheme dark",
        description_key: "Switch Windows to dark theme",
        example_key: "/wintheme dark",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/weather",
        description_key: "Get weather forecast (or set default city: /weather set London)",
        example_key: "/weather",
        localize_example: false,
        args_hint: Some("[city | set <city>]"),
    },
    CatalogRow {
        name: "/wt",
        description_key: "Open Windows Terminal",
        example_key: "/wt",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/browser",
        description_key: "Open web browser",
        example_key: "/browser",
        localize_example: false,
        args_hint: Some("[url]"),
    },
    CatalogRow {
        name: "/settings",
        description_key: "Open Settings window",
        example_key: "/settings",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/model",
        description_key: "View or switch active AI model (/model gpt|claude|chatgpt|gemini|ollama)",
        example_key: "/model gpt",
        localize_example: false,
        args_hint: Some("[gpt|chatgpt|claude|claude_code|gemini|ollama|lmstudio]"),
    },
    CatalogRow {
        name: "/model gpt",
        description_key: "Switch AI model to OpenAI GPT (gpt-4o-mini)",
        example_key: "/model gpt",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/model chatgpt",
        description_key: "Switch AI model to ChatGPT (Plus/Pro subscription)",
        example_key: "/model chatgpt",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/model claude",
        description_key: "Switch AI model to Anthropic Claude (claude-3-5-sonnet)",
        example_key: "/model claude",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/model claude_code",
        description_key: "Switch AI model to Claude Code (local CLI)",
        example_key: "/model claude_code",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/model gemini",
        description_key: "Switch AI model to Google Gemini",
        example_key: "/model gemini",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/model ollama",
        description_key: "Switch AI model to local Ollama (qwen2.5:7b)",
        example_key: "/model ollama",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/model lmstudio",
        description_key: "Switch AI model to local LM Studio",
        example_key: "/model lmstudio",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/calc",
        description_key: "Quick math expression calculator",
        example_key: "/calc (145 * 12) / 4",
        localize_example: false,
        args_hint: Some("<expression>"),
    },
    CatalogRow {
        name: "/currency",
        description_key: "Currency exchange rates and converter",
        example_key: "/currency 100 USD EUR",
        localize_example: true,
        args_hint: Some("[amount] [from] [to]"),
    },
    CatalogRow {
        name: "/crypto",
        description_key: "Cryptocurrency rates and converter (CoinGecko)",
        example_key: "/crypto 1 BTC USD",
        localize_example: false,
        args_hint: Some("[amount] [coin] [quote]"),
    },
    CatalogRow {
        name: "/timer",
        description_key: "Set a countdown timer",
        example_key: "/timer 15m Tea",
        localize_example: true,
        args_hint: Some("<duration> [label]"),
    },
    CatalogRow {
        name: "/remind",
        description_key: "Set a system reminder",
        example_key: "/remind tomorrow at 10:00 Meeting",
        localize_example: true,
        args_hint: Some("<duration|time> [label]"),
    },
    CatalogRow {
        name: "/stopwatch",
        description_key: "Stopwatch (start, pause, lap)",
        example_key: "/stopwatch",
        localize_example: false,
        args_hint: Some("[start|pause|stop|reset|lap]"),
    },
    CatalogRow {
        name: "/stats",
        description_key: "Hardware monitor: CPU, RAM, disks",
        example_key: "/stats",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/speedtest",
        description_key: "Internet speed test: download, upload, ping",
        example_key: "/speedtest",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/find",
        description_key: "Quick file search on your PC",
        example_key: "/find main.go",
        localize_example: false,
        args_hint: Some("<query>"),
    },
    CatalogRow {
        name: "/project",
        description_key: "Projects and repositories launcher",
        example_key: "/project",
        localize_example: false,
        args_hint: Some("[name]"),
    },
    CatalogRow {
        name: "/code",
        description_key: "Open project in VS Code",
        example_key: "/code echo_assistant",
        localize_example: false,
        args_hint: Some("[project]"),
    },
    CatalogRow {
        name: "/cursor",
        description_key: "Open project in Cursor",
        example_key: "/cursor echo_assistant",
        localize_example: false,
        args_hint: Some("[project]"),
    },
    CatalogRow {
        name: "/antigravity",
        description_key: "Open project in Antigravity",
        example_key: "/antigravity echo_assistant",
        localize_example: false,
        args_hint: Some("[project]"),
    },
    CatalogRow {
        name: "/pass",
        description_key: "Generate a strong password (/pass [length])",
        example_key: "/pass 16",
        localize_example: false,
        args_hint: Some("[length]"),
    },
    CatalogRow {
        name: "/clipboard",
        description_key: "Clipboard history: what you copied lately",
        example_key: "/clipboard",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/shelf",
        description_key: "Shelf: files, pictures and texts you keep at hand",
        example_key: "/shelf",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/ip",
        description_key: "IP calculator and subnet mask tool (/ip 192.168.1.1/24)",
        example_key: "/ip 192.168.1.1/24",
        localize_example: false,
        args_hint: Some("[cidr]"),
    },
    CatalogRow {
        name: "/news",
        description_key: "Latest news and articles by topic (/news it|ai|world|science|business|gaming)",
        example_key: "/news it",
        localize_example: false,
        args_hint: Some("[topic]"),
    },
    CatalogRow {
        name: "/screen",
        description_key: "Open screen & screenshot analysis widget (OCR, translate, tables, code)",
        example_key: "/screen",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/ocr",
        description_key: "Recognize text from a screenshot or clipboard",
        example_key: "/ocr",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/map",
        description_key: "Open interactive map and search places",
        example_key: "/map Kyiv",
        localize_example: true,
        args_hint: Some("[city|query]"),
    },
    CatalogRow {
        name: "/sudoku",
        description_key: "Play Sudoku puzzle",
        example_key: "/sudoku",
        localize_example: false,
        args_hint: None,
    },
    CatalogRow {
        name: "/workflow",
        description_key: "Manage and run multi-command aliases (workflows)",
        example_key: "/workflow",
        localize_example: false,
        args_hint: Some("[name]"),
    },
];

pub fn default_catalog() -> Vec<SlashCommand> {
    CATALOG_ROWS
        .iter()
        .map(|row| {
            let word = row.name.trim_start_matches('/').split_whitespace().next().unwrap_or("");
            let category = match word {
                "record" | "wintheme" | "bin" => Category::System,
                "model" => Category::Model,
                _ => Category::Widget,
            };
            let aliases = BUILTIN_KEYWORDS.get(word).cloned().unwrap_or_default();
            let example = if row.localize_example { tr(row.example_key) } else { row.example_key };
            SlashCommand {
                name: row.name.to_string(),
                description: tr(row.description_key).to_string(),
                example: example.to_string(),
                args_hint: row.args_hint.map(str::to_string),
                category,
                aliases,
                requires_args: matches!(word, "timer" | "remind" | "find"),
                score: 0,
                source: String::new(),
            }
        })
        .collect()
}

fn find_app_for_alias<'a>(apps: &'a [AppItem], target: &str) -> Option<&'a AppItem> {
    let clean = slugify(target);
    if let Some(app) = apps.iter().find(|a| a.slug == target || a.slug == clean) {
        return Some(app);
    }
    if let Some(app) = apps.iter().find(|a| a.name.eq_ignore_ascii_case(target) || slugify(&a.name) == clean) {
        return Some(app);
    }
    if let Some(app) = apps
        .iter()
        .find(|a| !clean.is_empty() && a.slug.split('-').any(|part| part.eq_ignore_ascii_case(&clean)))
    {
        return Some(app);
    }
    let target_lower = target.trim().to_lowercase();
    if target_lower.is_empty() {
        return None;
    }
    let mut sorted: Vec<&AppItem> = apps.iter().collect();
    sorted.sort_by(|a, b| a.slug.cmp(&b.slug));
    for app in sorted {
        let base = app.exec_path.rsplit(['\\', '/']).next().unwrap_or(&app.exec_path).to_lowercase();
        let stem = base.strip_suffix(".exe").unwrap_or(&base);
        if !stem.is_empty() && stem == target_lower {
            return Some(app);
        }
    }
    None
}

pub fn aliases_by_slug(apps: &[AppItem], extra_aliases: &[(String, String)]) -> BTreeMap<String, Vec<String>> {
    let mut combined: Vec<(String, String)> = registry()
        .app_aliases
        .iter()
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        .collect();
    for (k, v) in extra_aliases {
        combined.push((k.trim().to_lowercase(), v.trim().to_string()));
    }

    let mut result: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (alias, target) in combined {
        if alias.is_empty() || target.is_empty() {
            continue;
        }
        let Some(app) = find_app_for_alias(apps, &target) else {
            continue;
        };
        if alias.eq_ignore_ascii_case(&app.slug) {
            continue;
        }
        let entry = result.entry(app.slug.clone()).or_default();
        if !entry.iter().any(|existing| existing == &alias) {
            entry.push(alias);
        }
    }
    for list in result.values_mut() {
        list.sort();
    }
    result
}

pub fn resolve_app<'a>(apps: &'a [AppItem], query: &str) -> Option<&'a AppItem> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    let slug = slugify(&lower);
    let aliased = registry()
        .app_aliases
        .iter()
        .find(|(k, _)| {
            let kl = k.trim().to_lowercase();
            kl == lower || kl == slug
        })
        .map(|(_, v)| v.trim());

    for candidate in aliased.into_iter().chain(std::iter::once(trimmed)) {
        if let Some(app) = find_app_for_alias(apps, candidate) {
            return Some(app);
        }
        let cand_lower = candidate.to_lowercase();
        if let Some(app) = apps
            .iter()
            .find(|a| a.aliases.iter().any(|al| al.trim().eq_ignore_ascii_case(&cand_lower)))
        {
            return Some(app);
        }
    }
    None
}

/// The app `query` names, for lines where a wrong guess would start a program nobody asked for:
/// by name, alias or exe, or by its name without maker, edition and version ("Telegram Desktop").
/// Unlike [`resolve_app`], one word shared with a longer name is not enough.
pub fn named_app<'a>(apps: &'a [AppItem], query: &str) -> Option<&'a AppItem> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    let slug = slugify(&query);
    let target = registry()
        .app_aliases
        .iter()
        .find(|(k, _)| {
            let k = k.trim().to_lowercase();
            k == query || k == slug
        })
        .map(|(_, v)| v.trim().to_lowercase());
    let full = |q: &str| {
        let slug = slugify(q);
        apps.iter()
            .find(|a| a.name.trim().to_lowercase() == q)
            .or_else(|| apps.iter().find(|a| a.aliases.iter().any(|al| al.trim().to_lowercase() == q)))
            .or_else(|| {
                let same = |s: &str| !slug.is_empty() && s.eq_ignore_ascii_case(&slug);
                apps.iter().find(|a| same(&a.slug) || same(&slugify(&a.name)))
            })
    };
    let wanted = || std::iter::once(query.as_str()).chain(target.as_deref());
    wanted()
        .find_map(full)
        .or_else(|| wanted().find_map(|q| app_by_exe(apps, q)))
        .or_else(|| wanted().find_map(|q| app_by_short_name(apps, q)))
}

/// `winword` or `winword.exe`, when only one app has that file.
fn app_by_exe<'a>(apps: &'a [AppItem], query: &str) -> Option<&'a AppItem> {
    let query = query.strip_suffix(".exe").unwrap_or(query);
    if generic(query) {
        return None;
    }
    let mut found = apps.iter().filter(|a| {
        let base = a.exec_path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
        base.strip_suffix(".exe") == Some(query)
    });
    found.next().filter(|_| found.next().is_none())
}

/// `telegram` for "Telegram Desktop": what the query leaves out says nothing of its own.
fn app_by_short_name<'a>(apps: &'a [AppItem], query: &str) -> Option<&'a AppItem> {
    fn words(s: &str) -> Vec<&str> {
        s.split(|c: char| !(c.is_alphanumeric() || c == '+')).filter(|w| !w.is_empty()).collect()
    }
    let asked = words(query);
    if asked.iter().all(|w| generic(w)) {
        return None;
    }
    let empty = |w: &str| {
        let version = w.starts_with(|c: char| c.is_ascii_digit()) || matches!(w, "x64" | "x86" | "bit");
        // "X Setup" and "X Tools" are not X.
        version || (generic(w) && !matches!(w, "setup" | "tools"))
    };
    apps.iter()
        .filter_map(|a| {
            let name = a.name.to_lowercase();
            let mut left = asked.iter().peekable();
            let mut extra = 0;
            for word in words(&name) {
                if left.peek() == Some(&&word) {
                    left.next();
                } else if empty(word) {
                    extra += 1;
                } else {
                    return None;
                }
            }
            left.next().is_none().then_some((extra, a))
        })
        .min_by_key(|(extra, _)| *extra)
        .map(|(_, a)| a)
}

/// Whether `word` names an installed app in full: a part of its name does not count.
pub fn names_app(apps: &[AppItem], word: &str) -> bool {
    let lower = word.trim().to_lowercase();
    let slug = slugify(&lower);
    if lower.is_empty() {
        return false;
    }
    apps.iter().any(|a| {
        a.slug.eq_ignore_ascii_case(&lower)
            || a.name.to_lowercase() == lower
            || slugify(&a.name) == lower
            || a.aliases.iter().any(|al| al.trim().to_lowercase() == lower)
    }) || registry().app_aliases.iter().any(|(k, v)| {
        let k = k.trim().to_lowercase();
        (k == lower || k == slug) && resolve_app(apps, v).is_some()
    })
}

/// What can follow `/`: Echo's commands, projects and the user's aliases. Installed apps are left
/// out: they are found by plain text.
pub fn full_catalog(cfg: Option<&CommandsConfig>, extras: CatalogExtras<'_>) -> Vec<SlashCommand> {
    let mut items = default_catalog();
    let mut seen: HashSet<String> = items.iter().map(|i| i.name.to_lowercase()).collect();

    if let Some(cfg) = cfg {
        let lang = language();
        for (name, def) in &cfg.commands {
            if matches!(name.as_str(), "wt" | "weather" | "browser" | "map" | "open_map" | "sudoku") {
                continue;
            }
            let cmd_name = format!("/{name}");
            if !seen.insert(cmd_name.to_lowercase()) {
                continue;
            }
            items.push(SlashCommand {
                name: cmd_name.clone(),
                description: def.localized_description(lang).to_string(),
                example: cmd_name,
                args_hint: None,
                category: if def.is_widget() { Category::Widget } else { Category::Terminal },
                aliases: Vec::new(),
                requires_args: def.requires_args(),
                score: 0,
                source: String::new(),
            });
        }
    }

    for proj in extras.projects {
        for prefix in ["code", "project", "cursor", "antigravity"] {
            let name = format!("/{prefix} {}", proj.name);
            if !seen.insert(name.to_lowercase()) {
                continue;
            }
            items.push(SlashCommand {
                description: tr_args("Open {name} ({kind})", &[("name", &proj.name), ("kind", &proj.kind)]),
                example: name.clone(),
                name,
                args_hint: None,
                category: Category::Project,
                aliases: Vec::new(),
                requires_args: false,
                score: 0,
                source: String::new(),
            });
        }
    }

    for wf in extras.workflows {
        let name = format!("/{}", wf.alias);
        if !seen.insert(name.to_lowercase()) {
            continue;
        }
        items.push(SlashCommand {
            description: tr_args("Workflow: {name}", &[("name", &wf.name)]),
            example: name.clone(),
            name,
            args_hint: None,
            category: Category::Workflow,
            aliases: if wf.name.is_empty() { Vec::new() } else { vec![wf.name.clone()] },
            requires_args: false,
            score: 0,
            source: String::new(),
        });
    }

    items
}

pub fn suggest<'a>(catalog: &'a [SlashCommand], prefix: &str) -> Vec<SlashSuggestion<'a>> {
    let q = prefix.trim().trim_start_matches('/').trim().to_lowercase();
    if q.is_empty() {
        return catalog
            .iter()
            .map(|command| SlashSuggestion { command, match_score: command.score })
            .collect();
    }

    let mut out = Vec::new();
    for command in catalog {
        let name_body = command.name.trim_start_matches('/').to_lowercase();
        let rank = if name_body == q {
            1000
        } else if name_body.starts_with(&q) {
            800
        } else if command.aliases.iter().any(|a| a.to_lowercase() == q) {
            750
        } else if command.aliases.iter().any(|a| a.to_lowercase().starts_with(&q)) {
            600
        } else if name_body.contains(&q) {
            400
        } else if command.aliases.iter().any(|a| a.to_lowercase().contains(&q)) {
            200
        } else {
            continue;
        };
        out.push(SlashSuggestion { command, match_score: rank + command.score });
    }

    out.sort_by(|a, b| {
        b.match_score
            .cmp(&a.match_score)
            .then_with(|| a.command.name.cmp(&b.command.name))
    });
    out
}

pub fn complete(catalog: &[SlashCommand], prefix: &str) -> Option<String> {
    let first = suggest(catalog, prefix).into_iter().next()?;
    if first.command.requires_args {
        Some(format!("{} ", first.command.name))
    } else {
        Some(first.command.name.clone())
    }
}
