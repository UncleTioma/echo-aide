use crate::providers::ToolSpec;
use crate::router::prompts::pick;
use echo_core::commands::{args_from_json, CommandsConfig, Validated};
use echo_core::i18n::Language;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};

pub fn is_informational_question(prompt: &str) -> bool {
    let lower = prompt.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    const LEADING: &[&str] = &[
        "що таке",
        "хто такий",
        "хто така",
        "хто такі",
        "чому",
        "навіщо",
        "нащо",
        "де знаходиться",
        "розкажи",
        "поясни",
        "опиши",
        "порівняй",
        "порахуй калорії",
        "скільки буде коштувати",
        "скільки коштує ремонт",
        "як зробити",
        "як написати",
        "як налаштувати",
        "як працює",
        "what is",
        "why",
        "how to",
        "explain",
    ];
    for pfx in LEADING {
        if lower == *pfx || lower.starts_with(&format!("{pfx} ")) || lower.starts_with(&format!("{pfx},")) {
            return true;
        }
    }
    let trimmed = lower.trim_end_matches(['?', '!', '.', ',']);
    let padded = format!(" {trimmed} ");
    const SUBS: &[&str] = &[
        " впливає ",
        " в чому різниця ",
        " що робити ",
        " чи краще ",
        " краще ",
        " чи доступний ",
        " приклад ",
        " що це ",
        " це вода ",
        " корисна ",
        " корисний ",
        " лояльності ",
    ];
    SUBS.iter().any(|sub| padded.contains(sub))
}

pub fn infer_tool_hints(prompt: &str) -> Vec<String> {
    let lower = prompt.to_lowercase();
    let token_set: HashSet<&str> =
        lower.split(|c: char| !c.is_alphabetic() && !c.is_numeric() && c != '+').filter(|t| !t.is_empty()).collect();
    if token_set.is_empty() {
        return Vec::new();
    }
    const RULES: &[(&str, &[&str])] = &[
        (
            "weather",
            &[
                "погода",
                "погоду",
                "погоді",
                "похода",
                "походу",
                "температура",
                "градус",
                "градусів",
                "градуси",
                "дощ",
                "сніг",
                "weather",
                "forecast",
                "temperature",
                "rain",
                "snow",
                "degrees",
            ],
        ),
        (
            "currency",
            &[
                "валюта",
                "валют",
                "валюти",
                "долар",
                "долара",
                "доларів",
                "євро",
                "злотий",
                "злотих",
                "конвертуй",
                "конвертую",
                "конвертувати",
                "переведи",
                "перевести",
                "обміняй",
                "гривні",
                "гривень",
                "currency",
                "exchange",
                "convert",
                "dollar",
                "dollars",
                "euro",
                "euros",
                "usd",
                "eur",
                "uah",
                "pln",
            ],
        ),
        (
            "timer",
            &[
                "таймер",
                "нагадай",
                "нагадування",
                "засічи",
                "хвилин",
                "хвилину",
                "хвилини",
                "годин",
                "годину",
                "години",
                "секунд",
                "timer",
                "remind",
                "reminder",
                "minute",
                "minutes",
                "hour",
                "hours",
            ],
        ),
        ("stopwatch", &["секундомір", "хронометр", "stopwatch"]),
        (
            "calc",
            &["порахуй", "обчисли", "калькулятор", "відсоток", "відсотки", "відсотків", "calculate", "calc", "percent"],
        ),
        ("find", &["знайди", "файл", "файли", "папку", "find", "file", "files", "folder"]),
        ("pass", &["пароль", "password"]),
        ("news", &["новини", "news"]),
        (
            "hardware",
            &[
                "процесор",
                "процесора",
                "оперативка",
                "оперативку",
                "оперативної",
                "оперативною",
                "пам'ять",
                "пам'яттю",
                "завантаження",
                "навантаження",
                "залізо",
                "cpu",
                "ram",
                "gpu",
                "memory",
                "disk",
                "usage",
            ],
        ),
        ("stats", &["процесор", "оперативка", "завантаження", "навантаження", "cpu", "ram", "usage"]),
        ("screen", &["скріншот", "скрін", "екран", "екрані", "екрана", "screenshot", "screen", "capture"]),
        ("ocr", &["розпізнай", "ocr", "recognize"]),
        ("ping", &["пінг", "пінгани", "ping", "доступність", "latency"]),
        ("nslookup", &["nslookup", "dns"]),
        ("netstat_port", &["порт", "порту", "netstat", "port"]),
        ("rdp", &["rdp", "mstsc"]),
        ("map", &["карта", "карті", "мапа", "мапі", "маршрут", "доїхати", "map", "route", "directions"]),
        (
            "browser",
            &[
                "сайт",
                "сайті",
                "сайту",
                "браузер",
                "браузері",
                "посилання",
                "вебсайт",
                "website",
                "site",
                "browser",
                "link",
                "url",
            ],
        ),
        (
            "open_app",
            &[
                "відкрий",
                "відкрити",
                "запусти",
                "запустити",
                "увімкни",
                "вруби",
                "програму",
                "додаток",
                "застосунок",
                "open",
                "launch",
                "start",
                "app",
                "program",
            ],
        ),
    ];

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &(id, words) in RULES {
        if id == "open_app" && seen.contains("browser") {
            continue;
        }
        if words.iter().any(|w| token_set.contains(w)) && seen.insert(id) {
            out.push(id.to_string());
        }
    }
    out
}

pub fn merge_tool_hints(base: &[String], prompt: &str) -> Vec<String> {
    if is_informational_question(prompt) {
        return base.to_vec();
    }
    let inferred = infer_tool_hints(prompt);
    if inferred.is_empty() {
        return base.to_vec();
    }
    let mut out = Vec::with_capacity(base.len() + inferred.len());
    let mut seen = HashSet::with_capacity(base.len() + inferred.len());
    for h in base.iter().chain(inferred.iter()) {
        if !h.is_empty() && seen.insert(h.clone()) {
            out.push(h.clone());
        }
    }
    out
}

pub fn build_wanted_tool_set(hints: &[String]) -> HashSet<String> {
    let mut want = HashSet::new();
    for h in hints {
        let k = h.trim().to_lowercase();
        if !k.is_empty() {
            want.insert(k);
        }
    }
    if want.is_empty() {
        return want;
    }
    if want.contains("map") {
        want.insert("open_map".into());
    }
    if want.contains("browser") {
        want.insert("open_browser".into());
    }
    if want.contains("timer") {
        want.insert("remind".into());
    }
    if want.contains("screen") {
        want.insert("capture".into());
        want.insert("ocr".into());
    }
    want
}

pub fn build_tool_specs(cfg: &CommandsConfig, lang: Language) -> Vec<ToolSpec> {
    cfg.commands
        .iter()
        .map(|(name, def)| {
            let params: Vec<(&str, &str)> = def.params.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let desc = def.localized_description(lang);
            ToolSpec::from_params(name, desc, &params)
        })
        .collect()
}

pub fn select_tools(all: &[ToolSpec], hints: &[String]) -> Vec<ToolSpec> {
    let want = build_wanted_tool_set(hints);
    if all.is_empty() || want.is_empty() {
        return Vec::new();
    }
    all.iter().filter(|t| want.contains(&t.name.to_lowercase())).cloned().collect()
}

pub fn select_commands_config(cfg: &CommandsConfig, hints: &[String]) -> Option<CommandsConfig> {
    let want = build_wanted_tool_set(hints);
    if cfg.commands.is_empty() || want.is_empty() {
        return None;
    }
    let filtered: BTreeMap<_, _> = cfg
        .commands
        .iter()
        .filter(|(name, _)| want.contains(&name.to_lowercase()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if filtered.is_empty() {
        None
    } else {
        Some(CommandsConfig { commands: filtered })
    }
}

pub fn extract_text_action(prompt: &str, text: &str) -> Option<(String, Value)> {
    let trimmed_text = text.trim();
    if trimmed_text.is_empty() {
        return None;
    }
    let lower_text = trimmed_text.to_lowercase();
    let lower_prompt = prompt.trim().to_lowercase();

    const EXPLICIT_OPEN_REPLIES: &[&str] = &[
        "відкрито сайт",
        "відкрито браузер",
        "відкриваю сайт",
        "відкриваю браузер",
        "opening website",
        "opened website",
        "opening browser",
        "opened browser",
        "opening the website",
    ];
    let explicit_open_reply = EXPLICIT_OPEN_REPLIES.iter().any(|p| lower_text.contains(p));

    const EXPLICIT_SITE_PROMPTS: &[&str] = &[
        "відкрий сайт",
        "відкрити сайт",
        "зайди на сайт",
        "перейди на сайт",
        "відкрий посилання",
        "open website",
        "open site",
        "open the website",
        "go to website",
        "open link",
    ];
    let explicit_site_prompt = EXPLICIT_SITE_PROMPTS.iter().any(|p| lower_prompt.starts_with(p));

    if explicit_open_reply || explicit_site_prompt {
        if let Some(url) = find_first_http_url(trimmed_text) {
            return Some(("browser".into(), json!({ "url": url })));
        }
    }

    const REPLY_PREFIXES: &[&str] =
        &["запускаю ", "відкриваю програму ", "відкриваю додаток ", "launching ", "opening app "];
    for pfx in REPLY_PREFIXES {
        if lower_text.starts_with(pfx) {
            let tail: String = trimmed_text.chars().skip(pfx.chars().count()).collect();
            let app_name = tail.trim().trim_end_matches(['.', '!', '?', ',', ';', ':']);
            if !app_name.is_empty() && !app_name.contains("://") && app_name.split_whitespace().count() <= 3 {
                return Some(("open_app".into(), json!({ "app": app_name })));
            }
        }
    }

    None
}

fn find_first_http_url(text: &str) -> Option<String> {
    let idx = match (text.find("https://"), text.find("http://")) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return None,
    };
    let tail = &text[idx..];
    let end = tail
        .find(|c: char| {
            c.is_whitespace() || matches!(c, '<' | '>' | '"' | '{' | '}' | '|' | '\\' | '^' | '`' | '[' | ']')
        })
        .unwrap_or(tail.len());
    let cleaned = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '"', '\'', '»', '>']);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.to_string())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum CommandReply {
    Command { name: String, arguments: Value },
    Answer { text: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandReplyError {
    Empty,
    InvalidJson,
    InvalidShape,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ValidatedCommandReply {
    Command(Validated),
    Text { text: String, fallback_from_junk: bool },
}

pub fn command_reply_schema(cfg: Option<&CommandsConfig>, hints: &[String]) -> Value {
    let allowed: Vec<Value> = match cfg {
        Some(c) => {
            let filtered = select_commands_config(c, hints);
            let source = filtered.as_ref().unwrap_or(c);
            source.commands.keys().map(|k| Value::String(k.clone())).collect()
        }
        None => Vec::new(),
    };
    let mut command_prop = Map::new();
    command_prop.insert("type".into(), json!("string"));
    if !allowed.is_empty() {
        command_prop.insert("enum".into(), Value::Array(allowed));
    }

    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "kind": {
                "type": "string",
                "enum": ["command", "answer"]
            },
            "command": Value::Object(command_prop),
            "arguments": {
                "type": "object",
                "additionalProperties": true
            },
            "text": {
                "type": "string"
            }
        },
        "required": ["kind"]
    })
}

pub fn parse_command_reply(raw: &str) -> Result<CommandReply, CommandReplyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CommandReplyError::Empty);
    }
    let json_text = strip_code_fences(trimmed);
    let parsed: Value = match serde_json::from_str(json_text) {
        Ok(v) => v,
        Err(_) => {
            let slice = extract_single_json_object(json_text).ok_or(CommandReplyError::InvalidJson)?;
            serde_json::from_str(slice).map_err(|_| CommandReplyError::InvalidJson)?
        }
    };
    let obj = parsed.as_object().ok_or(CommandReplyError::InvalidShape)?;
    let kind = obj.get("kind").and_then(Value::as_str).map(str::trim);

    let cmd_name = obj
        .get("command")
        .or_else(|| obj.get("function_name"))
        .or_else(|| obj.get("name"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let text_val = obj
        .get("text")
        .or_else(|| obj.get("text_response"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match kind {
        Some("command") => {
            let name = cmd_name.ok_or(CommandReplyError::InvalidShape)?;
            let arguments = normalize_arguments(obj.get("arguments").or_else(|| obj.get("args")))?;
            Ok(CommandReply::Command { name: name.to_string(), arguments })
        }
        Some("answer") => {
            let text = text_val.ok_or(CommandReplyError::InvalidShape)?;
            Ok(CommandReply::Answer { text: text.to_string() })
        }
        Some(_) => Err(CommandReplyError::InvalidShape),
        None => {
            if let Some(name) = cmd_name {
                let arguments = normalize_arguments(obj.get("arguments").or_else(|| obj.get("args")))?;
                Ok(CommandReply::Command { name: name.to_string(), arguments })
            } else if let Some(text) = text_val {
                Ok(CommandReply::Answer { text: text.to_string() })
            } else {
                Err(CommandReplyError::InvalidShape)
            }
        }
    }
}

fn normalize_arguments(val: Option<&Value>) -> Result<Value, CommandReplyError> {
    match val {
        None | Some(Value::Null) => Ok(Value::Object(Map::new())),
        Some(v @ Value::Object(_)) => Ok(v.clone()),
        Some(Value::String(s)) => {
            let inner = s.trim();
            if inner.is_empty() {
                return Ok(Value::Object(Map::new()));
            }
            match serde_json::from_str::<Value>(inner) {
                Ok(v @ Value::Object(_)) => Ok(v),
                _ => Err(CommandReplyError::InvalidShape),
            }
        }
        Some(_) => Err(CommandReplyError::InvalidShape),
    }
}

fn strip_code_fences(s: &str) -> &str {
    let mut inner = s.trim();
    if let Some(rest) = inner.strip_prefix("```") {
        let rest = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        let rest = rest.trim_start_matches(['\r', '\n']);
        if let Some(body) = rest.strip_suffix("```") {
            inner = body.trim();
        }
    }
    inner
}

fn extract_single_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    if end <= start {
        return None;
    }
    Some(&s[start..=end])
}

pub fn validate_command_reply(raw: &str, cfg: &CommandsConfig, lang: Language) -> ValidatedCommandReply {
    match parse_command_reply(raw) {
        Ok(CommandReply::Command { name, arguments }) => {
            let args = args_from_json(&arguments);
            match cfg.validate(&name, &args) {
                Ok(validated) => ValidatedCommandReply::Command(validated),
                Err(_) => ValidatedCommandReply::Text { text: safe_junk_fallback(raw, lang), fallback_from_junk: true },
            }
        }
        Ok(CommandReply::Answer { text }) => ValidatedCommandReply::Text { text, fallback_from_junk: false },
        Err(_) => ValidatedCommandReply::Text { text: safe_junk_fallback(raw, lang), fallback_from_junk: true },
    }
}

pub fn safe_junk_fallback(raw: &str, lang: Language) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains('{') || trimmed.contains('}') || trimmed.starts_with("```") {
        return pick(lang, "Could not process the model response.", "Не вдалося обробити відповідь моделі.")
            .to_string();
    }
    trimmed.to_string()
}
