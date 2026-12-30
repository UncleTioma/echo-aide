use super::catalog::canonicalize_command;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, OnceLock};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedCommand {
    pub raw: String,
    pub command: String,
    pub canonical: String,
    pub name: String,
    pub args: String,
    pub words: Vec<String>,
    pub is_run_app: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuotaProvider {
    All,
    Claude,
    ChatGpt,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowsThemeMode {
    Toggle,
    Dark,
    Light,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecordAction {
    Toggle,
    Start,
    Stop,
    Pause,
    MicOnly,
    Other(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopwatchOp {
    Start,
    Pause,
    Stop,
    Reset,
    Lap,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WeatherQuery {
    Forecast { city: Option<String> },
    SetDefault { city: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum CurrencyQuery {
    Rates,
    Convert { amount: f64, from: String, to: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum CryptoQuery {
    Rates,
    Convert { amount: f64, from: String, to: Option<String> },
}

pub fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let mut chars = s.chars();
    for pc in prefix.chars() {
        let sc = chars.next()?;
        if !sc.to_lowercase().eq(pc.to_lowercase()) {
            return None;
        }
    }
    Some(chars.as_str())
}

pub fn parse_input(input: &str) -> (String, bool) {
    let mut cmd = input.trim().trim_start_matches('/').trim().to_string();
    if let Some(rest) = strip_prefix_ci(&cmd, "echo ") {
        cmd = rest.trim().to_string();
    } else if cmd.eq_ignore_ascii_case("echo") {
        cmd.clear();
    }
    let lower = cmd.to_lowercase();
    let is_run_app = lower.ends_with(".exe") || lower.starts_with("start ");
    (cmd, is_run_app)
}

pub fn args_after(cmd: &str, keyword: &str) -> String {
    let trimmed = cmd.trim();
    let Some(rest) = strip_prefix_ci(trimmed, keyword) else {
        return String::new();
    };
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        rest.trim().to_string()
    } else {
        String::new()
    }
}

pub fn parse_line(input: &str) -> ParsedCommand {
    let (command, is_run_app) = parse_input(input);
    if command.is_empty() {
        return ParsedCommand {
            raw: input.to_string(),
            command,
            canonical: String::new(),
            name: String::new(),
            args: String::new(),
            words: Vec::new(),
            is_run_app,
        };
    }
    let canonical = canonicalize_command(&command);
    let words: Vec<String> = canonical.split_whitespace().map(str::to_string).collect();
    let first_raw = words.first().map(String::as_str).unwrap_or("");
    let name = first_raw.to_lowercase();
    let args = args_after(&canonical, first_raw);
    ParsedCommand { raw: input.to_string(), command, canonical, name, args, words, is_run_app }
}

pub fn parse_quota_provider(args: &str) -> Option<QuotaProvider> {
    match args.trim().to_lowercase().as_str() {
        "" => Some(QuotaProvider::All),
        "claude" => Some(QuotaProvider::Claude),
        "chatgpt" => Some(QuotaProvider::ChatGpt),
        _ => None,
    }
}

pub fn parse_windows_theme_mode(args: &str) -> Option<WindowsThemeMode> {
    match args.trim().to_lowercase().as_str() {
        "" | "toggle" | "switch" | "перемкнути" | "перемкни" => Some(WindowsThemeMode::Toggle),
        "dark" | "темна" | "темну" | "темний" => Some(WindowsThemeMode::Dark),
        "light" | "світла" | "світлу" | "світлий" => Some(WindowsThemeMode::Light),
        _ => None,
    }
}

pub fn parse_record_action(args: &str) -> RecordAction {
    let trimmed = args.trim();
    match trimmed.to_lowercase().as_str() {
        "" => RecordAction::Toggle,
        "start" | "старт" | "почати" | "почни" => RecordAction::Start,
        "stop" | "стоп" | "зупинити" | "зупини" | "finish" => RecordAction::Stop,
        "pause" | "пауза" => RecordAction::Pause,
        "mic" | "microphone" | "мікрофон" => RecordAction::MicOnly,
        _ => RecordAction::Other(trimmed.to_string()),
    }
}

pub fn parse_stopwatch_op(args: &str) -> Option<StopwatchOp> {
    match args.trim().to_lowercase().as_str() {
        "" | "start" => Some(StopwatchOp::Start),
        "pause" => Some(StopwatchOp::Pause),
        "stop" => Some(StopwatchOp::Stop),
        "reset" => Some(StopwatchOp::Reset),
        "lap" => Some(StopwatchOp::Lap),
        _ => None,
    }
}

pub fn parse_weather_args(args: &str) -> WeatherQuery {
    let trimmed = args.trim();
    for prefix in ["set ", "default "] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            let city = rest.trim();
            if !city.is_empty() {
                return WeatherQuery::SetDefault { city: city.to_string() };
            }
        }
    }
    if trimmed.is_empty() {
        WeatherQuery::Forecast { city: None }
    } else {
        WeatherQuery::Forecast { city: Some(trimmed.to_string()) }
    }
}

pub fn parse_pass_length(args: &str) -> usize {
    args.trim().parse::<usize>().ok().filter(|&n| (4..=64).contains(&n)).unwrap_or(16)
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CurrencyTable {
    fiat_aliases: HashMap<String, String>,
    crypto_aliases: HashMap<String, String>,
    fiat_codes: HashSet<String>,
    crypto_codes: HashSet<String>,
}

static CURRENCY_DATA: LazyLock<CurrencyTable> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../data/currency.json")).unwrap_or_default());

fn normalize_fiat(raw: &str) -> String {
    let upper = raw.trim().to_uppercase();
    CURRENCY_DATA.fiat_aliases.get(&upper).cloned().unwrap_or(upper)
}

fn normalize_crypto_or_fiat(raw: &str) -> String {
    let upper = raw.trim().to_uppercase();
    if upper == "БІТКОІН" {
        return "BTC".to_string();
    }
    if let Some(v) = CURRENCY_DATA.crypto_aliases.get(&upper) {
        return v.clone();
    }
    CURRENCY_DATA.fiat_aliases.get(&upper).cloned().unwrap_or(upper)
}

fn is_known_fiat(code: &str) -> bool {
    CURRENCY_DATA.fiat_codes.contains(&code.trim().to_uppercase())
}

fn is_known_crypto(code: &str) -> bool {
    let u = code.trim().to_uppercase();
    !is_known_fiat(&u) && CURRENCY_DATA.crypto_codes.contains(&u)
}

fn trim_currency_punct(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || "?!.,;:\"'`„“”«»".contains(c))
}

fn parse_pos_f64(raw: &str) -> Option<f64> {
    raw.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

fn compile_re(pat: &str) -> Option<regex::Regex> {
    regex::Regex::new(pat).ok()
}

pub fn parse_currency_slash(input: &str) -> CurrencyQuery {
    static RE_SLASH: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_EMPTY: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_CONV_PFX: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_RATE_SINGLE: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_PAIR_ONLY: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_AMT_CONN: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_PFX_CONN: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_PFX_ONLY: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_AMT_SINGLE: OnceLock<Option<regex::Regex>> = OnceLock::new();

    let mut t = trim_currency_punct(input).to_string();
    if let Some(re) = RE_SLASH.get_or_init(|| {
        compile_re(r"(?i)^(?:/echo\s+(?:currency|valuta)|/currency|/valuta|currency|valuta|валюта|курс)(?:\s+|$)")
    }) {
        t = re.replace(&t, "").trim().to_string();
    }

    let is_empty_kw = |s: &str| -> bool {
        if s.is_empty() {
            return true;
        }
        RE_EMPTY
            .get_or_init(|| {
                compile_re(r"(?i)^(?:курс|курс\s+валют|курси\s+валют|валюта|валюти|exchange|currency|valuta|rates)$")
            })
            .as_ref()
            .is_some_and(|re| re.is_match(s))
    };

    if is_empty_kw(&t) {
        return CurrencyQuery::Rates;
    }

    if let Some(re) = RE_CONV_PFX.get_or_init(|| {
        compile_re(r"(?i)^(?:скільки\s+(?:буде|коштує|це)|скільки|переведи|перевести|конвертуй|конвертую|конвертувати|обміняй|обміняти|порахуй|який\s+курс|підкажи\s+курс|покажи\s+курс|how\s+much\s+is|what\s+is\s+the\s+rate\s+of|convert)\s+")
    }) {
        t = re.replace(&t, "").to_string();
    }
    t = trim_currency_punct(&t).to_string();
    if is_empty_kw(&t) {
        return CurrencyQuery::Rates;
    }

    if let Some(caps) = RE_RATE_SINGLE
        .get_or_init(|| compile_re(r"(?i)^(?:курс|ціна)\s+([a-zа-яєії$€₴£¥]{1,10})$"))
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        let code = normalize_fiat(&caps[1]);
        if is_known_fiat(&code) {
            return CurrencyQuery::Convert { amount: 1.0, from: code, to: None };
        }
        return CurrencyQuery::Rates;
    }

    let direct = normalize_fiat(&t);
    if is_known_fiat(&direct) {
        return CurrencyQuery::Convert { amount: 1.0, from: direct, to: None };
    }

    if let Some(caps) = RE_PAIR_ONLY
        .get_or_init(|| {
            compile_re(r"(?i)^([a-zа-яєії$€₴£¥]{1,10})(?:\s*(?:/|->|to|in|в|у|до|на)\s*|\s+)([a-zа-яєії$€₴£¥]{1,10})$")
        })
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        let from = normalize_fiat(&caps[1]);
        let to = normalize_fiat(&caps[2]);
        if is_known_fiat(&from) && is_known_fiat(&to) {
            return CurrencyQuery::Convert { amount: 1.0, from, to: Some(to) };
        }
    }

    if let Some(caps) = RE_AMT_CONN
        .get_or_init(|| {
            compile_re(
                r"(?i)^(\d+(?:[.,]\d+)?)\s*([a-zа-яєії$€₴£¥]{1,10})\s+(?:in|to|в|у|до|на)\s+([a-zа-яєії$€₴£¥]{1,10})$",
            )
        })
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        if let Some(amount) = parse_pos_f64(&caps[1]) {
            let from = normalize_fiat(&caps[2]);
            let to = normalize_fiat(&caps[3]);
            if is_known_fiat(&from) && is_known_fiat(&to) {
                return CurrencyQuery::Convert { amount, from, to: Some(to) };
            }
        }
    }

    if let Some(caps) = RE_PFX_CONN
        .get_or_init(|| {
            compile_re(r"(?i)^([$€₴£¥])\s*(\d+(?:[.,]\d+)?)\s+(?:in|to|в|у|до|на)\s+([a-zа-яєії$€₴£¥]{1,10})$")
        })
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        if let Some(amount) = parse_pos_f64(&caps[2]) {
            let from = normalize_fiat(&caps[1]);
            let to = normalize_fiat(&caps[3]);
            if is_known_fiat(&from) && is_known_fiat(&to) {
                return CurrencyQuery::Convert { amount, from, to: Some(to) };
            }
        }
    }

    if let Some(caps) = RE_PFX_ONLY
        .get_or_init(|| compile_re(r"(?i)^([$€₴£¥])\s*(\d+(?:[.,]\d+)?)$"))
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        if let Some(amount) = parse_pos_f64(&caps[2]) {
            let from = normalize_fiat(&caps[1]);
            return CurrencyQuery::Convert { amount, from, to: None };
        }
    }

    if let Some(caps) = RE_AMT_SINGLE
        .get_or_init(|| compile_re(r"(?i)^(\d+(?:[.,]\d+)?)\s*([a-zа-яєіїґ$€₴£¥]{1,12})$"))
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        if let Some(amount) = parse_pos_f64(&caps[1]) {
            let from = normalize_fiat(&caps[2]);
            if is_known_fiat(&from) {
                return CurrencyQuery::Convert { amount, from, to: None };
            }
        }
    }

    let parts: Vec<&str> = t.split_whitespace().collect();
    if parts.len() >= 3 {
        if let Some(amount) = parse_pos_f64(parts[0]) {
            let from = normalize_fiat(parts[1]);
            let to = normalize_fiat(parts[2]);
            if is_known_fiat(&from) && is_known_fiat(&to) {
                return CurrencyQuery::Convert { amount, from, to: Some(to) };
            }
        }
    }

    CurrencyQuery::Rates
}

pub fn parse_crypto_slash(input: &str) -> CryptoQuery {
    static RE_SLASH: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_EMPTY: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_COIN_AMT: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_AMT_FIRST: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_PAIR_ONLY: OnceLock<Option<regex::Regex>> = OnceLock::new();
    static RE_SINGLE: OnceLock<Option<regex::Regex>> = OnceLock::new();

    let mut t = trim_currency_punct(input).to_string();
    if let Some(re) =
        RE_SLASH.get_or_init(|| compile_re(r"(?i)^(?:/echo\s+crypto|/crypto|crypto|криптовалюта|крипта)(?:\s+|$)"))
    {
        t = re.replace(&t, "").trim().to_string();
    }

    let is_empty_kw = RE_EMPTY
        .get_or_init(|| compile_re(r"(?i)^(?:курс|курси|крипта|крипти|криптовалюта|криптовалюти|курс\s+крипти|курси\s+крипти|rates|prices|crypto)$"))
        .as_ref()
        .is_some_and(|re| re.is_match(&t));
    if t.is_empty() || is_empty_kw {
        return CryptoQuery::Rates;
    }

    if let Some(caps) = RE_COIN_AMT
        .get_or_init(|| compile_re(r"(?i)^([a-zA-Zа-яА-ЯєіїґЄІЇҐ]+)\s+(\d+(?:[.,]\d+)?)(?:\s+(?:(?:в|до|to|in)\s+)?([a-zA-Zа-яА-ЯєіїґЄІЇҐ$₴€£¥]+))?$"))
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        if let Some(amount) = parse_pos_f64(&caps[2]) {
            let from = normalize_crypto_or_fiat(&caps[1]);
            let to = caps
                .get(3)
                .map(|m| m.as_str().trim())
                .filter(|s| !s.is_empty())
                .map(normalize_crypto_or_fiat);
            let to_valid = to.as_deref().is_none_or(|dst| is_known_crypto(dst) || is_known_fiat(dst));
            if is_known_crypto(&from) && to_valid {
                return CryptoQuery::Convert { amount, from, to };
            }
        }
    }

    if let Some(caps) = RE_AMT_FIRST
        .get_or_init(|| compile_re(r"(?i)^(\d+(?:[.,]\d+)?)\s*([a-zA-Zа-яА-ЯєіїґЄІЇҐ$₴€£¥]+)(?:\s+(?:(?:в|до|to|in)\s+)?([a-zA-Zа-яА-ЯєіїґЄІЇҐ$₴€£¥]+))?$"))
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        if let Some(amount) = parse_pos_f64(&caps[1]) {
            let from = normalize_crypto_or_fiat(&caps[2]);
            let to = caps
                .get(3)
                .map(|m| m.as_str().trim())
                .filter(|s| !s.is_empty())
                .map(normalize_crypto_or_fiat);
            match &to {
                None => {
                    if is_known_crypto(&from) {
                        return CryptoQuery::Convert { amount, from, to: None };
                    }
                }
                Some(dst) => {
                    let from_ok = is_known_crypto(&from) || is_known_fiat(&from);
                    let to_ok = is_known_crypto(dst) || is_known_fiat(dst);
                    if from_ok && to_ok && (is_known_crypto(&from) || is_known_crypto(dst)) {
                        return CryptoQuery::Convert { amount, from, to };
                    }
                }
            }
        }
    }

    if let Some(caps) = RE_PAIR_ONLY
        .get_or_init(|| {
            compile_re(
                r"(?i)^([a-zA-Zа-яА-ЯєіїґЄІЇҐ$₴€£¥]+)(?:\s*(?:/|->|to|in|в|до)\s*|\s+)([a-zA-Zа-яА-ЯєіїґЄІЇҐ$₴€£¥]+)$",
            )
        })
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        let from = normalize_crypto_or_fiat(&caps[1]);
        let to = normalize_crypto_or_fiat(&caps[2]);
        if (is_known_crypto(&from) && (is_known_crypto(&to) || is_known_fiat(&to)))
            || (is_known_fiat(&from) && is_known_crypto(&to))
        {
            return CryptoQuery::Convert { amount: 1.0, from, to: Some(to) };
        }
    }

    if let Some(caps) = RE_SINGLE
        .get_or_init(|| compile_re(r"(?i)^(?:курс\s+|який\s+курс\s+)?([a-zA-Zа-яА-ЯєіїґЄІЇҐ]+)(?:\s+(?:в|до|to|in)\s+([a-zA-Zа-яА-ЯєіїґЄІЇҐ$₴€£¥]+))?\??$"))
        .as_ref()
        .and_then(|re| re.captures(&t))
    {
        let from = normalize_crypto_or_fiat(&caps[1]);
        if is_known_crypto(&from) {
            let to = caps
                .get(2)
                .map(|m| m.as_str().trim())
                .filter(|s| !s.is_empty())
                .map(normalize_crypto_or_fiat);
            if to.as_deref().is_none_or(|dst| is_known_crypto(dst) || is_known_fiat(dst)) {
                return CryptoQuery::Convert { amount: 1.0, from, to };
            }
        }
    }

    CryptoQuery::Rates
}
