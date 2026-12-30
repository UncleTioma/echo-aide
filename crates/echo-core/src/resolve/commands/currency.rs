use super::super::{lang::lookup, slots::number, Args};
use serde_json::Value;
use std::sync::LazyLock;
static DATA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../../data/currency.json")).expect("checked currency data"));
fn normalize(s: &str, crypto: bool) -> String {
    let s = s.trim().to_uppercase();
    if crypto {
        if let Some(v) = DATA["crypto_aliases"][&s].as_str() {
            return v.into();
        }
    }
    DATA["fiat_aliases"][&s].as_str().unwrap_or(&s).into()
}
fn known(s: &str, crypto: bool) -> bool {
    DATA[if crypto { "crypto_codes" } else { "fiat_codes" }]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(s)))
}
fn result(n: f64, from: String, to: String) -> Option<Args> {
    if n > 0.0 {
        Some(Args::from([("amount".into(), n.to_string()), ("from".into(), from), ("to".into(), to)]))
    } else {
        None
    }
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || "?!.,;:\"'`„“”«»".contains(c))
}
fn word_numbers(s: &str) -> String {
    let mut changed = false;
    let words: Vec<_> = s
        .split_whitespace()
        .map(|s| {
            if let Some(n) = lookup("numbers", &s.trim_matches(',').to_lowercase()) {
                changed = true;
                n.to_owned()
            } else {
                s.into()
            }
        })
        .collect();
    if changed {
        words.join(" ")
    } else {
        s.into()
    }
}
/// Small anchored grammars mirror the strict Go parsers; no network data is consulted.
pub(super) fn run_parser(parser: &str, raw: &str) -> Option<Args> {
    if parser != "currency" && parser != "crypto" {
        return None;
    }
    let crypto = parser == "crypto";
    let normalized = word_numbers(raw);
    let mut t = if crypto { normalized.trim() } else { trim(&normalized) }.to_owned();
    for prefix in if crypto {
        vec!["/echo crypto", "/crypto"]
    } else {
        vec!["/echo currency", "/echo valuta", "/currency", "/valuta"]
    } {
        t = t.strip_prefix(prefix).unwrap_or(&t).to_owned();
    }
    for prefix in if crypto { vec!["crypto "] } else { vec!["currency ", "valuta ", "валюта "] } {
        if (if crypto { t.to_lowercase() } else { t.clone() }).starts_with(prefix) {
            t = t[prefix.len()..].into();
            break;
        }
    }
    t = t.trim().into();
    if t.is_empty() {
        return None;
    }
    if !crypto {
        if rate_word(&t) {
            return result(1.0, "USD".into(), "UAH".into());
        }
        if let Some(c) = rate_single(&t) {
            return result(1.0, if c == "UAH" { "USD".into() } else { c }, "UAH".into());
        }
        let lower = t.to_lowercase();
        for prefix in [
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
        ] {
            if lower.starts_with(&format!("{prefix} ")) {
                t = t[prefix.len()..].trim().into();
                break;
            }
        }
        t = trim(&t).into();
        if rate_word(&t) {
            return result(1.0, "USD".into(), "UAH".into());
        }
        if let Some(c) = rate_single(&t) {
            return result(1.0, if c == "UAH" { "USD".into() } else { c }, "UAH".into());
        }
        let c = normalize(&t, false);
        if known(&c, false) {
            return result(1.0, c.clone(), if c == "UAH" { "USD" } else { "UAH" }.into());
        }
    }
    let lower = t.to_lowercase();
    // A leading amount may be attached to its symbol, or follow a prefix symbol.
    let mut rest = lower.as_str();
    let mut symbol = None;
    if !crypto {
        if let Some(c) = rest.chars().next().filter(|c| "$€₴£¥".contains(*c)) {
            symbol = Some(c.to_string());
            rest = rest[c.len_utf8()..].trim_start();
        }
    }
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').unwrap_or(rest.len());
    if end > 0 {
        let amount = number(&rest[..end])?.parse::<f64>().ok()?;
        let tail = rest[end..].trim();
        let tokens: Vec<_> = tail.split_whitespace().collect();
        let (from, to) = if let Some(sym) = symbol.clone() {
            if tokens.is_empty() {
                (sym, None)
            } else if tokens.len() == 2 && connector(tokens[0], false) {
                (sym, Some(tokens[1]))
            } else {
                return None;
            }
        } else {
            match tokens.as_slice() {
                [f] => (f.to_string(), None),
                [f, conn, to] if connector(conn, crypto) => (f.to_string(), Some(*to)),
                [f, to] => (f.to_string(), Some(*to)),
                _ => return None,
            }
        };
        if !code_word(&from, crypto) || to.is_some_and(|s| !code_word(s, crypto)) {
            return None;
        }
        let f = normalize(&from, crypto);
        let dst = to.map(|s| normalize(s, crypto)).unwrap_or_else(|| {
            if crypto || f == "UAH" {
                "USD".into()
            } else {
                "UAH".into()
            }
        });
        if crypto {
            if (to.is_none() || known(&dst, true) || known(&dst, false)) && (known(&f, true) || known(&dst, true)) {
                return result(amount, f, dst);
            }
        } else if known(&f, false) && known(&dst, false) && f != dst {
            // The single-amount grammar has a deliberately narrower alias list.
            let single_allowed = symbol.is_some() || to.is_some() || single_fiat_amount(&from);
            if single_allowed {
                return result(amount, f, dst);
            }
        }
        return None;
    }
    if crypto {
        for prefix in ["який курс ", "курс "] {
            if let Some(tail) = lower.strip_prefix(prefix) {
                rest = tail;
                break;
            }
        }
        let tok: Vec<_> = rest.trim_end_matches('?').split_whitespace().collect();
        let (from, to) = match tok.as_slice() {
            [f] => (*f, "USD"),
            [f, c, to] if connector(c, true) => (*f, *to),
            _ => return None,
        };
        if !from.chars().all(char::is_alphabetic) || !code_word(to, true) {
            return None;
        }
        let from = normalize(from, true);
        let to = normalize(to, true);
        if known(&from, true) && (known(&to, true) || known(&to, false)) {
            return result(1.0, from, to);
        }
    }
    None
}
fn connector(s: &str, crypto: bool) -> bool {
    if crypto {
        ["в", "до", "to", "in"].contains(&s)
    } else {
        ["in", "to", "в", "у", "до", "на"].contains(&s)
    }
}
fn code_word(s: &str, crypto: bool) -> bool {
    !s.is_empty()
        && (crypto || s.chars().count() <= 10)
        && s.chars().all(|c| {
            c.is_ascii_alphabetic()
                || ('а'..='я').contains(&c.to_lowercase().next().unwrap_or(c))
                || "єіїЄІЇ$€₴£¥".contains(c)
                || (crypto && "ґҐ".contains(c))
        })
}
fn rate_word(s: &str) -> bool {
    ["курс", "курс валют", "курси валют", "валюта", "валюти", "exchange", "currency", "valuta", "rates"]
        .contains(&s.to_lowercase().as_str())
}
fn rate_single(s: &str) -> Option<String> {
    let lower = s.to_lowercase();
    let rest = lower.strip_prefix("курс ").or_else(|| lower.strip_prefix("ціна "))?;
    if !code_word(rest, false) {
        return None;
    }
    let c = normalize(rest, false);
    known(&c, false).then_some(c)
}
fn single_fiat_amount(s: &str) -> bool {
    "$ € ₴ £ ¥ usd eur uah pln gbp chf cad aud jpy czk sek nok dkk huf ron try cny inr brl mxn krw sgd hkd nzd ils aed sar zar thb mdl gel долар долари доларів долара бакс баксів євро злотих злотий фунт фунтів грн гривень гривні".split_whitespace().any(|w|w==s)
}
