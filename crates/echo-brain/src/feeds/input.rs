//! Input recognition is pure; callers provide additional codes from cached lists.
use super::currency::{default_crypto_options, FIAT_CODES};
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub amount: f64,
    pub from: String,
    pub to: String,
}
impl Query {
    fn new(amount: f64, from: &str, to: &str) -> Self {
        Self { amount, from: from.into(), to: to.into() }
    }
}
pub fn normalize_code(value: &str) -> String {
    let code = value.trim().to_uppercase();
    match code.as_str() {
        "BTC" | "BITCOIN" | "БІТКОЇН" | "БІТКОЇНА" | "БІТКОЇНУ" | "БИТКОИН" | "БИТКОИНА" | "БТС" => {
            "BTC".into()
        }
        "ETH" | "ETHEREUM" | "ЕФІР" | "ЕФІРУ" | "ЕФІРІУМ" | "ЕФІРІУМА" | "ЭФИР" | "ЭФИРА" => {
            "ETH".into()
        }
        "SOL" | "SOLANA" | "СОЛАНА" | "СОЛАНИ" => "SOL".into(),
        "BNB" => "BNB".into(),
        "XRP" | "RIPPLE" | "РІПЛ" | "РІПЛА" => "XRP".into(),
        "DOGE" | "DOGECOIN" | "ДОДЖ" | "ДОДЖА" | "ДОГІ" => "DOGE".into(),
        "TON" | "TONCOIN" | "ТОН" | "ТОНА" => "TON".into(),
        "USDT" | "TETHER" | "ТЕЗЕР" | "ТЕЗЕРА" | "ЮСДТ" => "USDT".into(),
        "КРИПТА" | "КРИПТИ" | "КРИПТОВАЛЮТА" | "КРИПТОВАЛЮТИ" => "BTC".into(),
        "$" | "DOLLAR" | "DOLLARS" | "USD" | "ДОЛАР" | "ДОЛАРИ" | "ДОЛАРІВ" | "ДОЛАРА" | "ДОЛАРАХ" | "ДОЛАРАМИ"
        | "БАКС" | "БАКСИ" | "БАКСІВ" | "БАКСА" => "USD".into(),
        "€" | "EUR" | "EURO" | "EUROS" | "ЄВРО" | "ЕВРО" => "EUR".into(),
        "₴" | "UAH" | "HRN" | "ГРН" | "ГРИВНЯ" | "ГРИВЕНЬ" | "ГРИВНІ" | "ГРИВНЯХ" | "ГРИВНЯМИ" | "ГРИВНЯМ" => {
            "UAH".into()
        }
        "PLN" | "ЗЛОТИЙ" | "ЗЛОТИХ" | "ЗЛОТІ" | "ЗЛОТИМИ" => "PLN".into(),
        "£" | "GBP" | "POUND" | "POUNDS" | "ФУНТ" | "ФУНТІВ" | "ФУНТИ" | "ФУНТАХ" | "ФУНТАМИ" => {
            "GBP".into()
        }
        "CHF" | "FRANK" | "FRANCS" | "ФРАНК" | "ФРАНКІВ" | "ФРАНКИ" | "ФРАНКАХ" => {
            "CHF".into()
        }
        "¥" | "JPY" | "YEN" | "ЄНА" | "ЄНИ" | "ІЄНА" => "JPY".into(),
        "CZK" | "КРОНА" | "КРОН" | "КРОНИ" => "CZK".into(),
        "TRY" | "ЛІРА" | "ЛІРИ" | "ЛІР" => "TRY".into(),
        "CNY" | "ЮАНЬ" | "ЮАНІ" | "ЮАНІВ" => "CNY".into(),
        _ => code,
    }
}
fn fiat(code: &str, extra: &[String]) -> bool {
    FIAT_CODES.contains(&code) || extra.iter().any(|s| s == code)
}
fn crypto(code: &str, extra: &[String]) -> bool {
    default_crypto_options().iter().any(|c| c.symbol == code) || extra.iter().any(|s| s == code)
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || "?!.,;:\"'`„“”«»".contains(c))
}
fn strip_command<'a>(s: &'a str, commands: &[&str]) -> &'a str {
    for command in commands {
        if s == *command {
            return "";
        }
        if let Some(rest) = s.strip_prefix(command).and_then(|r| r.strip_prefix(' ')) {
            return rest.trim();
        }
    }
    s
}
fn strip_prefixes(s: &str) -> &str {
    strip_command(
        s,
        &[
            "скільки буде",
            "скільки коштує",
            "скільки це",
            "скільки",
            "переведи",
            "перевести",
            "конвертуй",
            "конвертую",
            "конвертувати",
            "обміняй",
            "обміняти",
            "порахуй",
            "який курс",
            "підкажи курс",
            "покажи курс",
            "how much is",
            "what is the rate of",
            "convert",
        ],
    )
}
fn tokens(s: &str) -> Vec<String> {
    let mut text = String::new();
    let mut was_digit = false;
    for c in s.chars() {
        if "$€₴£¥".contains(c) {
            text.push(' ');
            text.push(c);
            text.push(' ');
            was_digit = false;
        } else if c == '/' || c == '>' {
            text.push(' ');
            was_digit = false;
        } else {
            if was_digit && c.is_alphabetic() {
                text.push(' ');
            }
            text.push(c);
            was_digit = c.is_ascii_digit() || c == '.' || c == ',';
        }
    }
    text.split_whitespace()
        .filter(|s| !["in", "to", "в", "у", "до", "на", "-"].contains(s))
        .map(str::to_string)
        .collect()
}
fn parts(s: &str) -> Option<(f64, Vec<String>)> {
    let tokens = tokens(s);
    let mut amount = None;
    let mut codes = Vec::new();
    for token in tokens {
        if let Ok(n) = token.replace(',', ".").parse::<f64>() {
            if amount.is_some() || !n.is_finite() || n <= 0.0 {
                return None;
            }
            amount = Some(n);
        } else {
            codes.push(normalize_code(&token));
        }
    }
    Some((amount.unwrap_or(1.0), codes))
}
fn fiat_generic(s: &str) -> bool {
    ["курс", "курс валют", "курси валют", "валюта", "валюти", "exchange", "currency", "valuta", "rates"].contains(&s)
}
pub fn parse_currency_query(text: &str, strict: bool) -> Option<Query> {
    let lower = trim(text).to_lowercase();
    if strict && lower.is_empty() {
        return None;
    }
    if fiat_generic(&lower) {
        return Some(Query::new(1.0, "USD", "UAH"));
    }
    let s = strip_command(
        &lower,
        &["/echo currency", "/echo valuta", "/currency", "/valuta", "currency", "valuta", "валюта"],
    );
    if s.is_empty() || fiat_generic(s) {
        return if strict && s.is_empty() { None } else { Some(Query::new(1.0, "USD", "UAH")) };
    }
    let s = trim(strip_prefixes(s));
    if fiat_generic(s) {
        return Some(Query::new(1.0, "USD", "UAH"));
    }
    let rate_request = s.starts_with("курс ") || s.starts_with("ціна ");
    let s = strip_command(s, &["курс", "ціна"]);
    let (amount, codes) = parts(s)?;
    if codes.is_empty() || codes.len() > 2 || !codes.iter().all(|c| fiat(c, &[])) {
        if rate_request && !strict {
            return Some(Query::new(1.0, "USD", "UAH"));
        }
        return None;
    }
    let from = &codes[0];
    if codes.len() == 2 {
        if from == &codes[1] {
            return None;
        }
        return Some(Query::new(amount, from, &codes[1]));
    }
    if from == "UAH" && rate_request {
        return Some(Query::new(amount, "USD", "UAH"));
    }
    Some(Query::new(amount, from, if from == "UAH" { "USD" } else { "UAH" }))
}
pub fn parse_currency_slash(text: &str, extra_fiat: &[String]) -> Option<Query> {
    let lower = trim(text).to_lowercase();
    let s = strip_command(
        &lower,
        &["/echo currency", "/echo valuta", "/currency", "/valuta", "currency", "valuta", "валюта", "курс"],
    );
    let s = trim(strip_prefixes(s));
    if s.is_empty() || fiat_generic(s) {
        return None;
    }
    let (amount, codes) = parts(strip_command(s, &["курс", "ціна"]))?;
    if codes.is_empty() || codes.len() > 2 || !codes.iter().all(|c| fiat(c, extra_fiat)) {
        return None;
    }
    Some(Query::new(amount, &codes[0], codes.get(1).map(String::as_str).unwrap_or("")))
}
pub fn parse_crypto_input(text: &str, strict: bool) -> Option<Query> {
    let lower = trim(text).to_lowercase();
    let s = strip_command(&lower, &["/echo crypto", "/crypto", "crypto"]);
    if s.is_empty() {
        return if strict { None } else { Some(Query::new(1.0, "BTC", "USD")) };
    }
    if !strict && ["курс", "курси", "крипта", "курс крипти", "курси крипти"].contains(&s)
    {
        return Some(Query::new(1.0, "BTC", "USD"));
    }
    let s = strip_command(s, &["який курс", "курс"]);
    let (amount, codes) = parts(s)?;
    if codes.is_empty() || codes.len() > 2 {
        return None;
    }
    let from = &codes[0];
    let to = codes.get(1).map(String::as_str).unwrap_or("USD");
    if !crypto(from, &[]) && !crypto(to, &[]) {
        return None;
    }
    if strict && !crypto(to, &[]) && !fiat(to, &[]) {
        return None;
    }
    Some(Query::new(amount, from, to))
}
pub fn parse_crypto_slash(text: &str, extra_fiat: &[String], extra_crypto: &[String]) -> Option<Query> {
    let lower = trim(text).to_lowercase();
    let s = strip_command(&lower, &["/echo crypto", "/crypto", "crypto", "криптовалюта", "крипта"]);
    if s.is_empty()
        || [
            "курс",
            "курси",
            "крипта",
            "крипти",
            "криптовалюта",
            "криптовалюти",
            "курс крипти",
            "курси крипти",
            "rates",
            "prices",
            "crypto",
        ]
        .contains(&s)
    {
        return None;
    }
    let (amount, codes) = parts(strip_command(s, &["який курс", "курс"]))?;
    if codes.is_empty() || codes.len() > 2 {
        return None;
    }
    let from = &codes[0];
    let to = codes.get(1).map(String::as_str).unwrap_or("");
    if to.is_empty() {
        if !crypto(from, extra_crypto) {
            return None;
        }
    } else if !(crypto(from, extra_crypto)
        || crypto(to, extra_crypto)
        || (!fiat(from, extra_fiat) && fiat(to, extra_fiat)))
    {
        return None;
    }
    Some(Query::new(amount, from, to))
}
