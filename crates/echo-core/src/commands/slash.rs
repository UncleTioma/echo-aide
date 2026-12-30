//! Slash input: parsing, synonym canonicalisation, routing and the command catalog
//! (port of Go `slash_runner.go` / `slash_catalog.go`). Routing only decides WHAT to run; any
//! process goes through `CommandsConfig::validate` and `echo-platform::exec`. Unlike Go, text
//! that matches nothing is never handed to a shell: it is `Unknown`.

use super::config::{Args, CommandDef, CommandsConfig};
use crate::i18n::Language;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct SlashCommandInfo {
    pub name: String,
    pub description: String,
    pub example: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub requires_args: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub score: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// Names the app handles itself (Go `builtinNames`).
pub const BUILTIN_NAMES: &[&str] = &[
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
    "find",
    "project",
    "code",
    "cursor",
    "antigravity",
    "pass",
    "ip",
    "map",
    "sudoku",
    "news",
    "screen",
    "ocr",
    "workflow",
];

/// Single-word synonyms per built-in command. Derived from the single-word `names` of
/// `launcher.yaml` commands plus Go's `legacySlashSynonyms`; the launcher registry can
/// replace this table later.
const SYNONYMS: &[(&str, &[&str])] = &[
    ("record", &["диктофон", "recording", "запис", "rec", "dictaphone"]),
    ("wt", &["термінал", "terminal", "консоль", "cmd"]),
    ("browser", &["браузер"]),
    ("weather", &["погода", "прогноз", "forecast"]),
    ("currency", &["курс", "валюта"]),
    ("crypto", &["крипта", "криптовалюта", "біткоїн", "біткоін", "bitcoin", "btc", "eth", "ethereum"]),
    ("calc", &["калькулятор", "calculator", "порахуй", "calculate"]),
    ("timer", &["таймер"]),
    ("remind", &["нагадування", "reminder", "нагадай"]),
    ("stopwatch", &["секундомір", "хронометр"]),
    ("stats", &["залізо", "моніторинг", "top", "cpu", "ram", "процесор", "оперативка"]),
    ("map", &["карта", "мапа"]),
    ("screen", &["скріншот", "screenshot", "екран", "capture"]),
    ("ocr", &["розпізнати", "recognize"]),
    ("find", &["пошук", "знайти", "file", "search"]),
    ("settings", &["налаштування", "настройки", "preferences"]),
    ("quota", &["квоти", "квота", "ліміти", "ліміт", "limits"]),
    ("bin", &["кошик", "корзина", "trash"]),
    ("wintheme", &["тема-віндовс", "темавіндовс", "windowstheme"]),
    ("pass", &["пароль", "password"]),
    ("clipboard", &["буфер", "clip"]),
    ("shelf", &["полиця"]),
    ("ip", &["ipcalc", "підмережа", "subnet", "маска"]),
    ("sudoku", &["судоку"]),
    ("news", &["новини", "статті", "articles"]),
    ("project", &["проєкт", "проєкти", "projects", "dev"]),
    ("workflow", &["аліас", "workflows", "alias"]),
];

/// First words Go matched in `Execute` that are not catalog keywords.
const FIRST_WORD_EXTRA: &[(&str, &str)] =
    &[("valuta", "currency"), ("mask", "ip"), ("аліаси", "workflow"), ("воркфлоу", "workflow")];

pub(crate) const LAUNCH_VERBS: &[&str] = &[
    "перейди на",
    "зайди на",
    "відкрий",
    "відкрити",
    "запусти",
    "запустити",
    "увімкни",
    "увімкнути",
    "включи",
    "включити",
    "вруби",
    "врубай",
    "go to",
    "launch",
    "start",
    "open",
    "run",
];

const EDITOR_KEYWORDS: &[&str] = &[
    "code",
    "vscode",
    "visual-studio-code",
    "vscodium",
    "cursor",
    "windsurf",
    "trae",
    "positron",
    "zed",
    "antigravity",
    "antigravity-ide",
    "phpstorm",
    "goland",
    "idea",
    "intellij",
    "pycharm",
    "webstorm",
    "rider",
    "clion",
    "rustrover",
    "datagrip",
    "rubymine",
    "fleet",
    "android-studio",
    "studio64",
    "sublime",
    "subl",
    "sublime-text",
    "notepad++",
    "notepadplusplus",
    "notepad-plus-plus",
    "npp",
    "notepad",
    "notepad2",
    "notepad3",
    "devenv",
    "visual-studio",
    "visualstudio",
    "kate",
    "geany",
    "atom",
    "brackets",
    "eclipse",
    "netbeans",
    "nvim",
    "neovim",
    "gvim",
    "vim",
    "emacs",
];

/// Go `isEditorSlug` (prefix match, as there).
pub fn is_editor_slug(slug: &str) -> bool {
    let s = slug.trim().to_lowercase();
    if s.is_empty() || s == "explorer" {
        return false;
    }
    EDITOR_KEYWORDS.iter().any(|k| s.starts_with(k))
}

fn keywords_for(name: &str) -> Vec<String> {
    SYNONYMS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, w)| w.iter().map(|s| s.to_string()).collect())
        .unwrap_or_default()
}

/// `(command, is_run_app)` for raw input: strips `/`, the legacy `echo ` prefix, and flags
/// `.exe` / `start ` targets.
pub fn parse_input(input: &str) -> (String, bool) {
    let mut cmd = input.trim().trim_start_matches('/').trim().to_string();
    let lower = cmd.to_lowercase();
    if lower.starts_with("echo ") {
        cmd = cmd[5..].trim().to_string();
    } else if lower == "echo" {
        cmd.clear();
    }
    let lower = cmd.to_lowercase();
    let is_run_app = lower.ends_with(".exe") || lower.starts_with("start ");
    (cmd, is_run_app)
}

/// Remainder of `cmd` after its leading `keyword`, trimmed.
pub fn args_after(cmd: &str, keyword: &str) -> String {
    if cmd.len() > keyword.len() && cmd.is_char_boundary(keyword.len()) {
        cmd[keyword.len()..].trim().to_string()
    } else {
        String::new()
    }
}

fn canonical_builtin(word: &str) -> Option<&'static str> {
    if let Some(n) = BUILTIN_NAMES.iter().find(|n| **n == word) {
        return Some(n);
    }
    SYNONYMS.iter().find(|(_, words)| words.contains(&word)).map(|(name, _)| *name)
}

/// Rewrites a leading synonym (`погода`, `таймер`) to the built-in name. Crypto tickers stay in
/// the arguments because they pick the coin: `eth 2 usd` -> `crypto eth 2 usd`.
pub fn canonicalize_command(cmd: &str) -> String {
    let cmd = cmd.trim();
    let Some(first_raw) = cmd.split_whitespace().next() else {
        return cmd.to_string();
    };
    let first = first_raw.to_lowercase();
    let Some(canonical) = canonical_builtin(&first) else {
        return cmd.to_string();
    };
    if canonical == "crypto" && matches!(first.as_str(), "btc" | "eth" | "bitcoin" | "біткоїн" | "біткоін" | "ethereum")
    {
        return format!("{canonical} {cmd}");
    }
    format!("{canonical}{}", &cmd[first_raw.len()..])
}

/// Go `resolve.StripLaunchVerb`.
pub fn strip_launch_verb(s: &str) -> String {
    let t = s.trim();
    let lower = t.to_lowercase();
    for verb in LAUNCH_VERBS {
        if lower.strip_prefix(verb).is_some_and(|rest| rest.starts_with(' ')) && t.is_char_boundary(verb.len()) {
            return t[verb.len()..].trim().to_string();
        }
    }
    t.to_string()
}

/// The app that `line`, without its launch verb, names and the arguments after it; the longest
/// name wins. `named` knows full names. After a shorter name the rest has to look like arguments:
/// `visual studio code` must not start Visual Studio when the other is not installed.
pub fn split_app_args<T>(line: &str, named: impl Fn(&str) -> Option<T>) -> Option<(T, String)> {
    let line = line.trim();
    if let Some(app) = named(line) {
        return Some((app, String::new()));
    }
    line.rmatch_indices(char::is_whitespace).find_map(|(at, _)| {
        let args = line[at..].trim_start();
        let first = args.split_whitespace().next()?;
        let looks = first.starts_with(['-', '"']) || first.contains(['.', ':', '\\', '/', '=']);
        looks.then(|| named(line[..at].trim_end())).flatten().map(|app| (app, args.to_string()))
    })
}

/// Where a slash line goes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SlashRoute {
    Empty,
    /// `/wt`, `/terminal`: open Windows Terminal (UI only, never confirmed).
    OpenTerminal,
    Browser {
        url: String,
    },
    /// A command the app implements itself; `args` is the text after the command word. For
    /// `project` it is the whole line (`code name`, `pycharm name`); if no project matches, the
    /// app falls back to launching an application, as Go did.
    Builtin {
        name: String,
        args: String,
    },
    /// A whitelisted command; run `CommandsConfig::validate(name, &args)` next.
    Whitelist {
        name: String,
        args: Args,
    },
    /// A saved workflow by alias or name.
    Workflow {
        name: String,
    },
    /// A discovered application (name as typed + extra arguments).
    App {
        name: String,
        args: String,
    },
    /// `x.exe` / `start x`: user-typed launch target. The platform must open it with ShellExecute
    /// (never through a shell string).
    Launch {
        target: String,
        args: String,
    },
    /// Nothing matched. Go ran this text in `cmd.exe`; Echo does not.
    Unknown {
        input: String,
    },
}

/// Lookups the router needs from services; closures keep this module free of I/O.
pub struct RouteContext<'a> {
    pub config: Option<&'a CommandsConfig>,
    pub is_workflow: &'a dyn Fn(&str) -> bool,
    pub is_app: &'a dyn Fn(&str) -> bool,
}

impl<'a> RouteContext<'a> {
    pub fn with_config(config: &'a CommandsConfig) -> Self {
        Self { config: Some(config), is_workflow: &|_| false, is_app: &|_| false }
    }
}

fn builtin_for_first_word(first: &str) -> Option<String> {
    if let Some(n) = canonical_builtin(first) {
        return Some(n.to_string());
    }
    FIRST_WORD_EXTRA.iter().find(|(w, _)| *w == first).map(|(_, n)| n.to_string())
}

/// Maps `/word a b key=value` onto declared parameters: `key=value` by name, other words by
/// position in declaration order; the last positional parameter takes the rest of the line.
pub fn parse_whitelist_args(def: &CommandDef, words: &[&str]) -> Args {
    let names: Vec<&str> = def.params.iter().map(|(n, _)| n.trim_end_matches('?')).collect();
    let mut args = Args::new();
    let mut pos = 0usize;
    for (i, w) in words.iter().enumerate() {
        if let Some(eq) = w.find('=').filter(|e| *e > 0) {
            args.insert(w[..eq].to_string(), w[eq + 1..].to_string());
            continue;
        }
        if pos >= names.len() {
            continue;
        }
        if pos == names.len() - 1 {
            let rest: Vec<&str> =
                words[i..].iter().copied().filter(|x| !x.contains('=') || x.starts_with('=')).collect();
            args.insert(names[pos].to_string(), rest.join(" "));
            break;
        }
        args.insert(names[pos].to_string(), (*w).to_string());
        pos += 1;
    }
    args
}

pub fn route(input: &str, ctx: &RouteContext) -> SlashRoute {
    let (cmd, is_run_app) = parse_input(input);
    if cmd.is_empty() {
        return SlashRoute::Empty;
    }
    let cmd = canonicalize_command(&cmd);
    let cleaned = strip_launch_verb(&cmd);
    let lower_cmd = cmd.to_lowercase();
    let lower_cleaned = cleaned.to_lowercase();

    if ["wt", "terminal"].iter().any(|w| lower_cmd == *w || lower_cleaned == *w) {
        return SlashRoute::OpenTerminal;
    }
    for (text, lower) in [(&cmd, &lower_cmd), (&cleaned, &lower_cleaned)] {
        for word in ["browser", "браузер"] {
            if lower == word {
                return SlashRoute::Browser { url: String::new() };
            }
            if lower.starts_with(&format!("{word} ")) {
                return SlashRoute::Browser { url: text[word.len()..].trim().to_string() };
            }
        }
    }

    let parts: Vec<&str> = cmd.split_whitespace().collect();
    let first_raw = parts[0];
    let first = first_raw.to_lowercase();

    let builtin = builtin_for_first_word(&first);
    // Project commands keep the whole line: the first word says which editor to use.
    let is_project = match builtin.as_deref() {
        Some(name) => matches!(name, "project" | "code" | "cursor" | "antigravity"),
        None => is_editor_slug(&first),
    };
    if is_project {
        return SlashRoute::Builtin { name: "project".into(), args: cmd.clone() };
    }
    if let Some(name) = builtin {
        return SlashRoute::Builtin { name, args: args_after(&cmd, first_raw) };
    }

    if first == "run" && parts.len() > 1 {
        let target = parts[1..].join(" ");
        if (ctx.is_workflow)(&target) {
            return SlashRoute::Workflow { name: target };
        }
    }
    if (ctx.is_workflow)(&cmd) {
        return SlashRoute::Workflow { name: cmd };
    }
    if (ctx.is_workflow)(&first) {
        return SlashRoute::Workflow { name: first };
    }

    if let Some(cfg) = ctx.config {
        if let Some(def) = cfg.get(&first) {
            return SlashRoute::Whitelist { name: first.clone(), args: parse_whitelist_args(def, &parts[1..]) };
        }
    }

    if (ctx.is_app)(&cmd) {
        return SlashRoute::App { name: cmd, args: String::new() };
    }
    if let Some(tool) = crate::system_tools::find(&cleaned) {
        if (ctx.is_app)(&cleaned) {
            return SlashRoute::App { name: cleaned, args: String::new() };
        }
        let launch = tool.launch(false);
        return SlashRoute::Launch { target: launch.target, args: launch.args };
    }
    let launch_verb = cleaned != cmd;
    if launch_verb {
        let named = |name: &str| (ctx.is_app)(name).then(|| name.to_string());
        if let Some((name, args)) = split_app_args(&cleaned, named) {
            return SlashRoute::App { name, args };
        }
    } else if (ctx.is_app)(&first) {
        return SlashRoute::App { name: first, args: parts[1..].join(" ") };
    }

    // Of the verbs only `start` hands an unknown name to Windows.
    if is_run_app && (!launch_verb || first == "start") {
        let target = if lower_cmd.starts_with("start ") { cmd[6..].trim().to_string() } else { cmd.clone() };
        let mut it = target.split_whitespace();
        let program = it.next().unwrap_or("").to_string();
        let rest: Vec<&str> = it.collect();
        return SlashRoute::Launch { target: program, args: rest.join(" ") };
    }
    SlashRoute::Unknown { input: cmd }
}

// ---- catalog ----

fn pick(lang: Language, en: &str, uk: &str) -> String {
    if lang == Language::Uk { uk } else { en }.to_string()
}

/// `(name, en, uk, example_en, example_uk)`; an empty example_uk means "same as English".
type Row = (&'static str, &'static str, &'static str, &'static str, &'static str);

#[rustfmt::skip]
const ROWS: &[Row] = &[
    ("/quota", "Remaining Claude and ChatGPT quotas", "Залишки квот Claude і ChatGPT", "/quota claude", ""),
    ("/bin", "Open Recycle Bin", "Відкрити кошик", "/bin", ""),
    ("/record", "Voice recorder: start or stop recording", "Диктофон: почати або зупинити запис", "/record", ""),
    ("/wintheme", "Windows theme: toggle light/dark (/wintheme light|dark)", "Тема Windows: перемкнути світлу/темну (/wintheme light|dark)", "/wintheme", ""),
    ("/wintheme light", "Switch Windows to light theme", "Увімкнути світлу тему Windows", "/wintheme light", ""),
    ("/wintheme dark", "Switch Windows to dark theme", "Увімкнути темну тему Windows", "/wintheme dark", ""),
    ("/weather", "Get weather forecast (or set default city: /weather set London)", "Отримати прогноз погоди (або встановити місто: /weather set Львів)", "/weather", ""),
    ("/wt", "Open Windows Terminal", "Відкрити Windows Terminal", "/wt", ""),
    ("/browser", "Open web browser", "Відкрити веб-браузер", "/browser", ""),
    ("/settings", "Open Settings window", "Відкрити вікно налаштувань", "/settings", ""),
    ("/model", "View or switch active AI model (/model gpt|claude|chatgpt|gemini|ollama)", "Переглянути або змінити активну модель ШІ (/model gpt|claude|chatgpt|gemini|ollama)", "/model gpt", ""),
    ("/model gpt", "Switch AI model to OpenAI GPT (gpt-4o-mini)", "Перемкнути модель ШІ на OpenAI GPT (gpt-4o-mini)", "/model gpt", ""),
    ("/model chatgpt", "Switch AI model to ChatGPT (Plus/Pro subscription)", "Перемкнути модель ШІ на ChatGPT (підписка Plus/Pro)", "/model chatgpt", ""),
    ("/model claude", "Switch AI model to Anthropic Claude (claude-3-5-sonnet)", "Перемкнути модель ШІ на Anthropic Claude (claude-3-5-sonnet)", "/model claude", ""),
    ("/model gemini", "Switch AI model to Google Gemini", "Перемкнути модель ШІ на Google Gemini", "/model gemini", ""),
    ("/model ollama", "Switch AI model to local Ollama (qwen2.5:7b)", "Перемкнути модель ШІ на локальний Ollama (qwen2.5:7b)", "/model ollama", ""),
    ("/model lmstudio", "Switch AI model to local LM Studio", "Перемкнути модель ШІ на локальний LM Studio", "/model lmstudio", ""),
    ("/calc", "Quick math expression calculator", "Швидкий розрахунок математичного виразу", "/calc (145 * 12) / 4", ""),
    ("/currency", "Currency exchange rates and converter", "Курси та конвертер валют", "/currency 100 USD EUR", "/currency 100 USD UAH"),
    ("/crypto", "Cryptocurrency rates and converter (CoinGecko)", "Курси та конвертер криптовалют (CoinGecko)", "/crypto 1 BTC USD", ""),
    ("/timer", "Set a countdown timer", "Встановити таймер зворотного відліку", "/timer 15m Tea", "/timer 15m Чайник"),
    ("/remind", "Set a system reminder", "Встановити системне нагадування", "/remind tomorrow at 10:00 Meeting", "/remind tomorrow at 10:00 Мітап"),
    ("/stopwatch", "Stopwatch (start, pause, lap)", "Секундомір (старт, пауза, коло)", "/stopwatch", ""),
    ("/stats", "Hardware monitor: CPU, RAM, disks", "Моніторинг заліза: CPU, RAM, диски", "/stats", ""),
    ("/find", "Quick file search on your PC", "Швидкий пошук файлів на комп'ютері", "/find main.go", ""),
    ("/project", "Projects and repositories launcher", "Лаунчер проєктів та репозиторіїв", "/project", ""),
    ("/code", "Open project in VS Code", "Відкрити проєкт у VS Code", "/code echo_assistant", ""),
    ("/cursor", "Open project in Cursor", "Відкрити проєкт у Cursor", "/cursor echo_assistant", ""),
    ("/antigravity", "Open project in Antigravity", "Відкрити проєкт в Antigravity", "/antigravity echo_assistant", ""),
    ("/pass", "Generate a strong password (/pass [length])", "Генерація надійного пароля (/pass [довжина])", "/pass 16", ""),
    ("/clipboard", "Clipboard history: what you copied lately", "Історія буфера обміну: що ви копіювали", "/clipboard", ""),
    ("/shelf", "Shelf: files, pictures and texts you keep at hand", "Полиця: файли, картинки й тексти під рукою", "/shelf", ""),
    ("/ip", "IP calculator and subnet mask tool (/ip 192.168.1.1/24)", "IP калькулятор та розрахунок підмереж (/ip 192.168.1.1/24)", "/ip 192.168.1.1/24", ""),
    ("/map", "Interactive map and location search (/map Kyiv)", "Інтерактивна мапа та пошук локацій (/map Київ)", "/map Kyiv", "/map Київ"),
    ("/sudoku", "Open 9x9 Sudoku puzzle", "Відкрити головоломку Судоку 9x9", "/sudoku", ""),
    ("/news", "Latest news and articles by topic (/news it|ai|world|science|business|gaming)", "Свіжі новини та статті за темами (/news it|ai|ua|science|business|gaming)", "/news it", ""),
    ("/screen", "Open screen & screenshot analysis widget (OCR, translate, tables, code)", "Відкрити віджет аналізу екрана та скріншотів (OCR, переклад, таблиці, код)", "/screen", ""),
    ("/ocr", "Recognize text from a screenshot or clipboard", "Розпізнавання тексту зі знімка екрана або буфера обміну", "/ocr", ""),
    ("/workflow", "Manage and run multi-command aliases (workflows)", "Керування та запуск мульти-командних аліасів (воркфлоу)", "/workflow", ""),
];

/// The built-in catalog (Go `DefaultSlashCommandsForLang`).
pub fn default_slash_commands(lang: Language) -> Vec<SlashCommandInfo> {
    ROWS.iter()
        .map(|(name, en, uk, ex_en, ex_uk)| {
            let word = name.trim_start_matches('/').split_whitespace().next().unwrap_or("");
            let category = match word {
                "record" | "wintheme" | "bin" => "system",
                "model" => "model",
                _ => "widget",
            };
            let example = if lang == Language::Uk && !ex_uk.is_empty() { ex_uk } else { ex_en };
            SlashCommandInfo {
                name: (*name).to_string(),
                description: pick(lang, en, uk),
                example: (*example).to_string(),
                category: category.to_string(),
                keywords: keywords_for(word),
                requires_args: matches!(word, "timer" | "remind" | "find"),
                ..Default::default()
            }
        })
        .collect()
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AppEntry {
    pub slug: String,
    pub name: String,
    /// `start_menu`, `apps_folder`, `ide`, `registry`, `programs`, `steam`, …
    pub source: String,
    pub usage_count: u32,
    /// Alias words that resolve to this app.
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectEntry {
    pub name: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkflowEntry {
    pub alias: String,
    pub name: String,
}

#[derive(Clone, Copy, Default)]
pub struct CatalogExtras<'a> {
    pub apps: &'a [AppEntry],
    pub projects: &'a [ProjectEntry],
    pub workflows: &'a [WorkflowEntry],
}

/// Go `appAcronym`: first alphanumeric of each word, lowercase, for names of 2+ words.
pub fn app_acronym(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.len() < 2 {
        return String::new();
    }
    let acr: String =
        words.iter().filter_map(|w| w.chars().find(|c| c.is_ascii_alphanumeric())).collect::<String>().to_lowercase();
    if acr.len() < 2 {
        String::new()
    } else {
        acr
    }
}

fn source_priority(src: &str) -> i64 {
    match src {
        "start_menu" | "apps_folder" | "ide" => 3,
        "registry" => 2,
        _ => 1,
    }
}

/// Full catalog: built-ins, whitelist commands, apps, project shortcuts, workflows.
pub fn get_commands(lang: Language, cfg: Option<&CommandsConfig>, extras: CatalogExtras) -> Vec<SlashCommandInfo> {
    let mut items = default_slash_commands(lang);
    let mut seen: HashSet<String> = items.iter().map(|i| i.name.to_lowercase()).collect();

    if let Some(cfg) = cfg {
        // BTreeMap iteration is already sorted by name.
        for (name, def) in &cfg.commands {
            if matches!(name.as_str(), "wt" | "weather" | "browser") {
                continue;
            }
            let cmd_name = format!("/{name}");
            if !seen.insert(cmd_name.to_lowercase()) {
                continue;
            }
            items.push(SlashCommandInfo {
                name: cmd_name.clone(),
                description: def.localized_description(lang).to_string(),
                category: if def.is_widget() { "widget" } else { "terminal" }.to_string(),
                requires_args: def.requires_args(),
                example: cmd_name,
                ..Default::default()
            });
        }
    }

    for app in extras.apps {
        let cmd_name = format!("/{}", app.slug);
        let mut keywords = app.aliases.clone();
        if app.name != app.slug {
            keywords.push(app.name.clone());
        }
        let acr = app_acronym(&app.name);
        if !acr.is_empty() {
            keywords.push(acr);
        }
        let score = i64::from(app.usage_count) * 10 + source_priority(&app.source);
        let key = cmd_name.to_lowercase();
        if seen.contains(&key) {
            if let Some(item) = items.iter_mut().find(|i| i.name.eq_ignore_ascii_case(&cmd_name)) {
                item.keywords.extend(keywords);
                item.score = item.score.max(score);
            }
        } else {
            seen.insert(key);
            items.push(SlashCommandInfo {
                name: cmd_name.clone(),
                description: format!("{}{}", pick(lang, "Launch ", "Запустити "), app.name),
                category: "app".into(),
                keywords,
                example: cmd_name,
                score,
                source: app.source.clone(),
                ..Default::default()
            });
        }
    }

    for proj in extras.projects {
        for prefix in ["code", "project", "cursor", "antigravity"] {
            let name = format!("/{prefix} {}", proj.name);
            if !seen.insert(name.to_lowercase()) {
                continue;
            }
            let description = match lang {
                Language::Uk => format!("Відкрити {} ({})", proj.name, proj.kind),
                Language::En => format!("Open {} ({})", proj.name, proj.kind),
            };
            items.push(SlashCommandInfo {
                example: name.clone(),
                name,
                description,
                category: "project".into(),
                ..Default::default()
            });
        }
    }

    for wf in extras.workflows {
        let name = format!("/{}", wf.alias);
        if !seen.insert(name.to_lowercase()) {
            continue;
        }
        items.push(SlashCommandInfo {
            description: match lang {
                Language::Uk => format!("Воркфлоу: {}", wf.name),
                Language::En => format!("Workflow: {}", wf.name),
            },
            example: name.clone(),
            name,
            category: "workflow".into(),
            keywords: vec![wf.name.clone()],
            ..Default::default()
        });
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_input_go_table() {
        for (input, cmd, run) in [
            ("/echo ping 8.8.8.8", "ping 8.8.8.8", false),
            ("/echo weather", "weather", false),
            ("/weather", "weather", false),
            ("/echo chrome.exe", "chrome.exe", true),
            ("/echo wt", "wt", false),
            ("/echo settings", "settings", false),
            ("  /  ", "", false),
            ("/echo", "", false),
            ("start notepad", "start notepad", true),
        ] {
            assert_eq!(parse_input(input), (cmd.to_string(), run), "{input}");
        }
    }

    #[test]
    fn canonicalize_go_table() {
        for (input, want) in [
            ("погода Львів", "weather Львів"),
            ("Погода", "weather"),
            ("таймер 5m чай", "timer 5m чай"),
            ("weather", "weather"),
            ("eth", "crypto eth"),
            ("btc 0.5 usd", "crypto btc 0.5 usd"),
            ("крипта 2 eth", "crypto 2 eth"),
            ("steam", "steam"),
            ("ping google.com", "ping google.com"),
            ("", ""),
        ] {
            assert_eq!(canonicalize_command(input), want, "{input}");
        }
    }

    #[test]
    fn strip_verbs() {
        assert_eq!(strip_launch_verb("відкрий браузер"), "браузер");
        assert_eq!(strip_launch_verb("Open browser"), "browser");
        assert_eq!(strip_launch_verb("go to site.com"), "site.com");
        assert_eq!(strip_launch_verb("opener"), "opener");
        assert_eq!(strip_launch_verb("open"), "open");
    }

    #[test]
    fn routes() {
        let cfg = CommandsConfig::builtin();
        let ctx = RouteContext::with_config(&cfg);
        assert_eq!(route("/", &ctx), SlashRoute::Empty);
        assert_eq!(route("/wt", &ctx), SlashRoute::OpenTerminal);
        assert_eq!(route("/echo terminal", &ctx), SlashRoute::OpenTerminal);
        assert_eq!(route("відкрий wt", &ctx), SlashRoute::OpenTerminal);
        assert_eq!(route("/browser", &ctx), SlashRoute::Browser { url: String::new() });
        assert_eq!(route("/браузер https://a.com", &ctx), SlashRoute::Browser { url: "https://a.com".into() });
        assert_eq!(route("/відкрий браузер", &ctx), SlashRoute::Browser { url: String::new() });
        assert_eq!(route("/погода Львів", &ctx), SlashRoute::Builtin { name: "weather".into(), args: "Львів".into() });
        assert_eq!(route("/echo weather", &ctx), route("/weather", &ctx));
        assert_eq!(route("/calc 2+2", &ctx), route("/echo calc 2+2", &ctx));
        assert_eq!(route("/таймер 5m чай", &ctx), SlashRoute::Builtin { name: "timer".into(), args: "5m чай".into() });
        assert_eq!(route("/eth 2 usd", &ctx), SlashRoute::Builtin { name: "crypto".into(), args: "eth 2 usd".into() });
        assert_eq!(route("/valuta", &ctx), SlashRoute::Builtin { name: "currency".into(), args: String::new() });
        assert_eq!(route("/top", &ctx), SlashRoute::Builtin { name: "stats".into(), args: String::new() });
        assert_eq!(route("/model gpt", &ctx), SlashRoute::Builtin { name: "model".into(), args: "gpt".into() });
        assert_eq!(
            route("/code echo_assistant", &ctx),
            SlashRoute::Builtin { name: "project".into(), args: "code echo_assistant".into() }
        );
        assert_eq!(route("/screen", &ctx), SlashRoute::Builtin { name: "screen".into(), args: String::new() });
    }

    #[test]
    fn whitelist_routes_parse_args() {
        let cfg = CommandsConfig::builtin();
        let ctx = RouteContext::with_config(&cfg);
        match route("/ping 8.8.8.8", &ctx) {
            SlashRoute::Whitelist { name, args } => {
                assert_eq!(name, "ping");
                assert_eq!(args["target"], "8.8.8.8");
            }
            other => panic!("{other:?}"),
        }
        match route("/echo ping target=example.com", &ctx) {
            SlashRoute::Whitelist { args, .. } => assert_eq!(args["target"], "example.com"),
            other => panic!("{other:?}"),
        }
        // extra words stay in the last parameter, where validation rejects them
        match route("/ping 8.8.8.8 -t", &ctx) {
            SlashRoute::Whitelist { args, .. } => assert_eq!(args["target"], "8.8.8.8 -t"),
            other => panic!("{other:?}"),
        }
        let def = cfg.get("rdp").unwrap();
        let a = parse_whitelist_args(def, &["srv", "bob"]);
        assert_eq!((a["host"].as_str(), a["username"].as_str()), ("srv", "bob"));
    }

    #[test]
    fn injection_through_slash_never_reaches_a_shell() {
        let cfg = CommandsConfig::builtin();
        let ctx = RouteContext::with_config(&cfg);
        for line in [
            "/ping 127.0.0.1; whoami",
            "/ping 127.0.0.1 & calc",
            "/ping $(whoami)",
            "/tracert `calc`",
            "/nslookup a.com | more",
            "/netstat_port 80;calc",
            "/curl_head file:///c:/windows/win.ini",
        ] {
            match route(line, &ctx) {
                SlashRoute::Whitelist { name, args } => {
                    assert!(cfg.validate(&name, &args).is_err(), "{line}");
                }
                other => panic!("{line}: {other:?}"),
            }
        }
        // Text that matches nothing is Unknown, not a shell command.
        for line in ["/format c:", "/del /s /q C:\\", "/powershell -c calc", "/rm -rf /"] {
            assert!(matches!(route(line, &ctx), SlashRoute::Unknown { .. }), "{line}");
        }
        // `cmd` is only a synonym of the terminal widget (Go parity): it opens Windows Terminal.
        assert_eq!(route("/cmd", &ctx), SlashRoute::OpenTerminal);
        assert_eq!(route("/cmd /c calc", &ctx), SlashRoute::Builtin { name: "wt".into(), args: "/c calc".into() });
    }

    #[test]
    fn apps_workflows_and_launch() {
        let cfg = CommandsConfig::builtin();
        let is_app = |s: &str| s == "steam" || s == "visual studio";
        let is_wf = |s: &str| s == "deploy" || s == "morning routine";
        let ctx = RouteContext { config: Some(&cfg), is_workflow: &is_wf, is_app: &is_app };
        assert_eq!(route("/steam", &ctx), SlashRoute::App { name: "steam".into(), args: String::new() });
        assert_eq!(route("/steam -silent", &ctx), SlashRoute::App { name: "steam".into(), args: "-silent".into() });
        assert_eq!(route("/deploy", &ctx), SlashRoute::Workflow { name: "deploy".into() });
        assert_eq!(route("/run morning routine", &ctx), SlashRoute::Workflow { name: "morning routine".into() });
        assert_eq!(
            route("/echo chrome.exe", &ctx),
            SlashRoute::Launch { target: "chrome.exe".into(), args: String::new() }
        );
        assert_eq!(
            route("/start notepad foo.txt", &ctx),
            SlashRoute::Launch { target: "notepad".into(), args: "foo.txt".into() }
        );
    }

    #[test]
    fn catalog_go_get_commands() {
        let cfg = CommandsConfig::parse(
            r#"{"commands":{
            "custom_task":{"params":{"target":"string"},"cmd":"echo {target}"},
            "optional":{"params":{"target?":"string"},"cmd":"echo {target}"},
            "custom_widget":{"params":{},"cmd":"internal_widget"}}}"#,
        )
        .unwrap();
        let apps = [
            AppEntry { slug: "steam".into(), name: "Steam".into(), ..Default::default() },
            AppEntry { slug: "calc".into(), name: "Calculator".into(), ..Default::default() },
        ];
        let items = get_commands(Language::En, Some(&cfg), CatalogExtras { apps: &apps, ..Default::default() });
        let mut by_name = std::collections::HashMap::new();
        for it in &items {
            assert!(!it.name.starts_with("/echo"), "{}", it.name);
            assert!(!it.category.is_empty(), "{}", it.name);
            assert!(by_name.insert(it.name.clone(), it.clone()).is_none(), "duplicate {}", it.name);
        }
        for n in ["/custom_task", "/weather", "/wt", "/steam", "/calc"] {
            assert!(by_name.contains_key(n), "{n}");
        }
        assert_eq!(by_name["/weather"].category, "widget");
        assert!(by_name["/weather"].keywords.contains(&"погода".to_string()));
        assert!(
            by_name["/timer"].requires_args
                && by_name["/custom_task"].requires_args
                && !by_name["/optional"].requires_args
        );
        assert_eq!(by_name["/custom_task"].category, "terminal");
        assert_eq!(by_name["/custom_widget"].category, "widget");
        assert_eq!(by_name["/calc"].category, "widget");
        assert!(by_name["/calc"].keywords.contains(&"калькулятор".to_string()));
        assert!(by_name["/calc"].keywords.contains(&"Calculator".to_string()));
        assert_eq!(by_name["/steam"].category, "app");
        assert_eq!(by_name["/steam"].description, "Launch Steam");
    }

    #[test]
    fn catalog_languages_and_extras() {
        let uk = default_slash_commands(Language::Uk);
        let en = default_slash_commands(Language::En);
        assert_eq!(uk.len(), en.len());
        assert_eq!(uk.len(), ROWS.len());
        let timer = |v: &[SlashCommandInfo]| v.iter().find(|i| i.name == "/timer").cloned().unwrap();
        assert_eq!(timer(&en).example, "/timer 15m Tea");
        assert_eq!(timer(&uk).example, "/timer 15m Чайник");
        assert_eq!(timer(&en).description, "Set a countdown timer");
        assert_eq!(timer(&uk).description, "Встановити таймер зворотного відліку");
        let cat = |n: &str| en.iter().find(|i| i.name == n).unwrap().category.clone();
        assert_eq!(
            (cat("/record").as_str(), cat("/bin").as_str(), cat("/wintheme dark").as_str(), cat("/model gpt").as_str()),
            ("system", "system", "system", "model")
        );

        let projects = [ProjectEntry { name: "echo".into(), kind: "go".into() }];
        let wfs = [WorkflowEntry { alias: "deploy".into(), name: "Deploy all".into() }];
        let items = get_commands(
            Language::Uk,
            None,
            CatalogExtras { projects: &projects, workflows: &wfs, ..Default::default() },
        );
        assert!(items.iter().any(|i| i.name == "/cursor echo" && i.description == "Відкрити echo (go)"));
        assert!(items
            .iter()
            .any(|i| i.name == "/deploy" && i.category == "workflow" && i.description == "Воркфлоу: Deploy all"));
        // app score: usage * 10 + source priority; merged into a built-in keeps the max
        let apps = [AppEntry {
            slug: "calc".into(),
            name: "Calc".into(),
            source: "start_menu".into(),
            usage_count: 2,
            ..Default::default()
        }];
        let items = get_commands(Language::En, None, CatalogExtras { apps: &apps, ..Default::default() });
        assert_eq!(items.iter().find(|i| i.name == "/calc").unwrap().score, 23);
    }

    #[test]
    fn acronym_and_editor() {
        assert_eq!(app_acronym("Visual Studio Code"), "vsc");
        assert_eq!(app_acronym("Steam"), "");
        assert_eq!(app_acronym("A B"), "ab");
        assert!(is_editor_slug("code") && is_editor_slug("PyCharm-2024") && is_editor_slug("nvim"));
        assert!(!is_editor_slug("explorer") && !is_editor_slug("") && !is_editor_slug("steam"));
    }
}
