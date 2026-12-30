//! Logic behind the chat's side panels (drawers and the tile companion view).

use crate::{settings::Settings, widgets::NewsArticle};

/// Tab ids the chat can show, in the old Echo's settings vocabulary.
pub const TAB_IDS: [&str; 13] = [
    "filesearch",
    "timer",
    "weather",
    "news",
    "currency",
    "map",
    "hardware",
    "calculator",
    "projects",
    "ipcalc",
    "password",
    "sudoku",
    "workflows",
];

/// The known ids of a settings list, without repeats; `fallback` when nothing is left.
pub fn tab_list(configured: &[String], fallback: &[&'static str]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for id in configured {
        if let Some(&known) = TAB_IDS.iter().find(|k| **k == id.as_str()) {
            if !out.contains(&known) {
                out.push(known);
            }
        }
    }
    if out.is_empty() {
        out = fallback.to_vec();
    }
    out
}

/// Value of one `from` unit, read back from "1000.00 USD = 44820.40 UAH".
pub fn unit_rate(headline: &str, amount: f64) -> Option<f64> {
    let result: f64 = headline.split(" = ").nth(1)?.split_whitespace().next()?.parse().ok()?;
    (amount > 0.0 && result.is_finite()).then_some(result / amount)
}

/// An amount typed by a person: spaces and a decimal comma are fine.
pub fn typed_amount(text: &str) -> f64 {
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == ',' { '.' } else { c }).collect();
    clean.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(0.0)
}

/// "4,482.04" (English) or "4 482,04" (Ukrainian).
pub fn grouped(value: f64, decimals: usize, uk: bool) -> String {
    let text = format!("{:.decimals$}", value.abs());
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::from(if value < 0.0 { "-" } else { "" });
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(if uk { '\u{a0}' } else { ',' });
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push(if uk { ',' } else { '.' });
        out.push_str(fraction);
    }
    out
}

/// How many decimals the old converter showed for a value.
pub fn decimals_for(value: f64) -> usize {
    match value.abs() {
        v if v == 0.0 || v >= 1.0 => 2,
        v if v >= 0.0001 => 6,
        _ => 8,
    }
}

/// Recently searched cities: newest first, without the default one, at most four.
pub fn remember_city(recent: &mut Vec<String>, city: &str, default: &str) {
    let lower = city.to_lowercase();
    if city.is_empty() || lower == default.to_lowercase() {
        return;
    }
    recent.retain(|c| c.to_lowercase() != lower);
    recent.insert(0, city.to_owned());
    recent.truncate(4);
}

/// Articles whose title, summary or source holds `query`.
pub fn filter_news<'a>(articles: &'a [NewsArticle], query: &str) -> Vec<&'a NewsArticle> {
    let q = query.trim().to_lowercase();
    articles
        .iter()
        .filter(|a| q.is_empty() || [&a.title, &a.description, &a.source].iter().any(|s| s.to_lowercase().contains(&q)))
        .collect()
}

/// A provider or model picked in the chat becomes the saved default, as in the old Echo.
/// Each provider keeps its own model.
pub fn choose_model(s: &mut Settings, provider: &str, model: Option<&str>) {
    let slot = match provider {
        "gemini" => &mut s.gemini_model,
        "openai" => &mut s.openai_model,
        "claude" => &mut s.claude_model,
        "claude_code" => &mut s.claude_code_model,
        "ollama" => &mut s.ollama_model,
        "lmstudio" => &mut s.lmstudio_model,
        "chatgpt" => &mut s.chatgpt_model,
        _ => return,
    };
    if let Some(model) = model {
        *slot = model.to_owned();
    }
    s.ai_provider = provider.to_owned();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_lists_keep_order_and_drop_unknown_ids() {
        let cfg: Vec<String> = ["sudoku", "screen", "map", "map"].iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(tab_list(&cfg, &["calculator"]), ["sudoku", "map"]);
        assert_eq!(tab_list(&[], &["calculator"]), ["calculator"]);
    }

    #[test]
    fn rates_and_amounts() {
        assert_eq!(unit_rate("1000.00 USD = 44820.40 UAH", 1000.0), Some(44.8204));
        assert_eq!(unit_rate("no rate", 1.0), None);
        assert_eq!(unit_rate("1.00 USD = 2.00 UAH", 0.0), None);
        assert_eq!(typed_amount(" 1 234,5 "), 1234.5);
        assert_eq!(typed_amount("abc"), 0.0);
        assert_eq!(typed_amount("-3"), 0.0);
    }

    #[test]
    fn grouping_follows_the_language() {
        assert_eq!(grouped(4482.04, 2, false), "4,482.04");
        assert_eq!(grouped(1234567.5, 2, true), "1\u{a0}234\u{a0}567,50");
        assert_eq!(grouped(-12.0, 0, false), "-12");
        assert_eq!(decimals_for(0.0005), 6);
    }

    #[test]
    fn recent_cities_skip_the_default_and_repeats() {
        let mut list = vec!["Lviv".to_owned(), "Odesa".to_owned()];
        remember_city(&mut list, "Kyiv", "kyiv");
        remember_city(&mut list, "odesa", "Kyiv");
        assert_eq!(list, ["odesa", "Lviv"]);
        for city in ["A", "B", "C", "D"] {
            remember_city(&mut list, city, "Kyiv");
        }
        assert_eq!(list, ["D", "C", "B", "A"]);
    }

    #[test]
    fn a_picked_model_and_provider_are_remembered() {
        let mut s = Settings { ai_provider: "gemini".into(), gemini_model: "g".into(), ..Default::default() };
        choose_model(&mut s, "claude", Some("opus"));
        assert_eq!((s.ai_provider.as_str(), s.claude_model.as_str(), s.gemini_model.as_str()), ("claude", "opus", "g"));
        choose_model(&mut s, "gemini", None);
        assert_eq!((s.ai_provider.as_str(), s.gemini_model.as_str()), ("gemini", "g"));
        choose_model(&mut s, "chatgpt", Some("gpt-5-mini"));
        assert_eq!((s.ai_provider.as_str(), s.chatgpt_model.as_str()), ("chatgpt", "gpt-5-mini"));
        choose_model(&mut s, "claude_code", Some("opus"));
        assert_eq!((s.ai_provider.as_str(), s.claude_code_model.as_str()), ("claude_code", "opus"));
        choose_model(&mut s, "local", Some("x"));
        assert_eq!(s.ai_provider, "claude_code");
    }

    #[test]
    fn news_filter_looks_at_title_summary_and_source() {
        let a = NewsArticle { title: "Rust".into(), source: "Ars".into(), ..Default::default() };
        let b = NewsArticle { description: "about space".into(), ..Default::default() };
        let all = [a, b];
        assert_eq!(filter_news(&all, "").len(), 2);
        assert_eq!(filter_news(&all, "ARS")[0].title, "Rust");
        assert_eq!(filter_news(&all, "space").len(), 1);
    }
}
