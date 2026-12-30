use super::list;
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    pub original: String,
    pub rest: String,
    pub raw_rest: String,
    pub full_rest: String,
    pub raw_full_rest: String,
    pub norm_rest: String,
    pub words: Vec<String>,
    pub verb: String,
    pub engine: String,
    pub workflow_only: bool,
    pub question: bool,
}
pub(crate) fn spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub(crate) fn tokenize_words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphabetic() && !c.is_numeric() && c != '+')
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}
pub(crate) fn version(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| "ivx0123456789".contains(c))
}
pub(crate) fn leading(raw: &str, phrase: &str, exact: bool) -> Option<String> {
    let lower = raw.to_lowercase();
    if lower == phrase {
        return exact.then(String::new);
    }
    if !lower.starts_with(phrase) {
        return None;
    }
    let tail: String = raw.chars().skip(phrase.chars().count()).collect();
    if !tail.starts_with(|c: char| c == ',' || c.is_whitespace()) {
        return None;
    }
    Some(tail.trim_start_matches(',').trim().into())
}
fn polite(s: &str) -> String {
    let mut s = s.to_owned();
    loop {
        let mut changed = false;
        s = s.trim_start_matches(',').trim().into();
        for phrase in list("PolitenessPhrases") {
            if let Some(tail) = leading(&s, phrase, true) {
                s = tail;
                changed = true;
                break;
            }
        }
        s = s.trim_end_matches(',').trim().into();
        for phrase in list("PolitenessPhrases") {
            let lower = s.to_lowercase();
            if lower == phrase {
                s.clear();
                changed = true;
                break;
            }
            if lower.ends_with(phrase) {
                let head: String = s.chars().take(s.chars().count() - phrase.chars().count()).collect();
                if head.ends_with(|c: char| c == ',' || c.is_whitespace()) {
                    s = head.trim_end_matches(',').trim().into();
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    s.trim_matches(',').trim().into()
}
pub fn parse(query: &str) -> Parsed {
    let mut p = Parsed { original: query.into(), ..Parsed::default() };
    let mut raw = spaces(&query.replace(['’', 'ʼ'], "'"));
    while raw.ends_with(['?', '!', '.', ',']) {
        if raw.ends_with('?') {
            p.question = true;
        }
        raw.pop();
    }
    raw = spaces(&raw);
    for addr in list("AddressWords") {
        if let Some(tail) = leading(&raw, addr, true) {
            raw = tail;
            break;
        }
    }
    if let Some(first) = raw.split_whitespace().next() {
        if first.trim_end_matches(',').to_lowercase() == "відкрій" {
            raw = format!("відкрий{}{}", if first.ends_with(',') { "," } else { "" }, &raw[first.len()..]);
        }
    }
    raw = polite(&raw);
    let full = raw.clone();
    'prefix: for (key, verb, engine, wf, exact) in [
        ("WorkflowPrefixes", "open", "", true, true),
        ("SearchYoutube", "search", "youtube", false, true),
        ("SearchGoogle", "search", "google", false, true),
        ("SearchGoogleArgs", "search", "google", false, false),
        ("LaunchOpenVerbs", "open", "", false, true),
    ] {
        for prefix in list(key) {
            if let Some(tail) = leading(&raw, prefix, exact) {
                p.verb = verb.into();
                p.engine = engine.into();
                p.workflow_only = wf;
                raw = tail;
                break 'prefix;
            }
        }
    }
    raw = polite(&raw);
    if p.verb == "open" && !p.workflow_only {
        for noun in list("AppNouns") {
            if let Some(tail) = leading(&raw, noun, true) {
                raw = tail;
                break;
            }
        }
    }
    raw = raw.trim().into();
    if raw.to_lowercase().starts_with("f:") && raw[2..].chars().next().is_some_and(|c| !c.is_whitespace()) {
        raw = format!("find {}", &raw[2..]);
    }
    p.raw_rest = raw;
    p.rest = p.raw_rest.to_lowercase();
    p.raw_full_rest = if p.verb == "open" && !p.workflow_only { full } else { p.raw_rest.clone() };
    p.full_rest = p.raw_full_rest.to_lowercase();
    p.words = tokenize_words(&p.rest);
    p.norm_rest = p.words.join(" ");
    p
}
