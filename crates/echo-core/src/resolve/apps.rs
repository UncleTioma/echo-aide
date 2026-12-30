use super::{lang::generic, normalize::version, registry::names_match, *};
use std::collections::HashSet;
#[derive(Debug, Clone)]
pub(crate) struct PreparedApp {
    slug: String,
    title: String,
    norm_name: String,
    norm_slug: String,
    aliases: Vec<String>,
    words: HashSet<String>,
    phon_name: String,
    phon_slug: String,
    phon_words: HashSet<String>,
}
pub(crate) fn prepare_apps(apps: &[CatalogApp]) -> Vec<PreparedApp> {
    apps.iter()
        .map(|app| {
            let mut aliases = app.aliases.clone();
            for (alias, target) in &registry().app_aliases {
                if target.trim().eq_ignore_ascii_case(&app.slug)
                    || (!app.name.is_empty() && target.trim().eq_ignore_ascii_case(&app.name))
                {
                    aliases.push(alias.clone());
                }
            }
            PreparedApp {
                slug: app.slug.clone(),
                title: if app.name.is_empty() { app.slug.clone() } else { app.name.clone() },
                norm_name: tokenize_words(&app.name).join(" "),
                norm_slug: tokenize_words(&app.slug).join(" "),
                aliases,
                words: tokenize_words(&format!("{} {}", app.name, app.slug)).into_iter().collect(),
                phon_name: phonetic_words(&app.name).join(""),
                phon_slug: phonetic_words(&app.slug).join(""),
                phon_words: phonetic_words(&format!("{} {}", app.name, app.slug))
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect(),
            }
        })
        .collect()
}
fn lexical(p: &Parsed, a: &PreparedApp) -> (i32, bool) {
    if p.rest == a.slug.to_lowercase()
        || (!p.norm_rest.is_empty() && (p.norm_rest == a.norm_name || p.norm_rest == a.norm_slug))
        || names_match(&a.aliases, &p.rest, &p.norm_rest)
    {
        return (100, false);
    }
    if p.words.len() == 1 {
        let tok = &p.words[0];
        if p.norm_rest == *tok
            && tok.chars().count() >= 2
            && !generic(tok)
            && (a.norm_name.starts_with(tok)
                || a.norm_slug.starts_with(tok)
                || a.aliases.iter().any(|s| tokenize_words(s).join(" ").starts_with(tok)))
        {
            return (90, !a.words.contains(tok));
        }
    }
    let mut all = true;
    let mut informative = false;
    let mut prefix = false;
    let mut any = false;
    for w in &p.words {
        let short = w.chars().count() < 3 || version(w);
        let exact = a.words.contains(w);
        let pref = !exact && !short && a.words.iter().any(|s| s.starts_with(w));
        if !exact && !pref {
            all = false;
        } else {
            prefix |= pref;
            if !short && !generic(w) {
                any = true;
            }
        }
        if !short && !generic(w) {
            informative = true;
        }
    }
    if all && informative {
        return (85, prefix);
    }
    if any {
        return (40, false);
    }
    if p.words.len() == 1 {
        let tok = &p.words[0];
        if tok.chars().count() >= 2 && !generic(tok) && a.words.iter().any(|s| s.starts_with(tok)) {
            return (40, false);
        }
    }
    (0, false)
}
fn phonetic_matches(rest: &str, apps: &[PreparedApp]) -> Vec<usize> {
    let words = phonetic_words(rest);
    let generic: HashSet<_> = phonetic_words(&list("GenericAppWords").join(" ")).into_iter().collect();
    if words.is_empty() || words.iter().any(|s| s.chars().count() < 3) || words.iter().all(|s| generic.contains(s)) {
        return vec![];
    }
    let full = words.join("");
    let mut tier1 = Vec::new();
    let mut tier2 = Vec::new();
    let mut tier3 = Vec::new();
    for (i, a) in apps.iter().enumerate() {
        if full == a.phon_name || full == a.phon_slug {
            tier1.push(i);
        }
        let mut exact = true;
        let mut prefix = true;
        for w in &words {
            if a.phon_words.contains(w) {
                continue;
            }
            exact = false;
            if w.chars().count() < 4 || version(w) || !a.phon_words.iter().any(|s| s.starts_with(w)) {
                prefix = false;
                break;
            }
        }
        if exact {
            tier2.push(i);
        } else if prefix {
            tier3.push(i);
        }
    }
    if tier2.len() > 1 {
        tier2
    } else if !tier1.is_empty() {
        tier1
    } else if !tier2.is_empty() {
        tier2
    } else {
        tier3
    }
}
pub(crate) fn resolve_apps(p: &Parsed, cat: &Catalog, opt: &Options) -> Vec<Candidate> {
    if p.rest.is_empty() {
        return vec![];
    }
    let prepared;
    let apps = if cat.prepared.len() == cat.apps.len() {
        &cat.prepared
    } else {
        prepared = prepare_apps(&cat.apps);
        &prepared
    };
    let phon = phonetic_matches(&p.rest, apps);
    let mut out = Vec::new();
    for (i, a) in apps.iter().enumerate() {
        let (mut score, mut prefix) = lexical(p, a);
        if phon.contains(&i) && score < 82 {
            score = 82;
            prefix = false;
        }
        if score == 0 {
            continue;
        }
        if opt.voice && prefix && (score == 90 || score == 85) {
            score = 45;
        }
        if p.verb == "search" || (p.verb != "open" && !p.workflow_only && p.words.len() > 3) {
            score = score.min(40);
        }
        out.push(Candidate::new(
            &a.slug,
            Kind::App,
            &a.title,
            ui_label(&opt.lang, "app"),
            score,
            Action::slash(format!("/open_app {}", a.slug)),
        ));
    }
    out
}
/// Pronunciation keys shared by Latin and Ukrainian application names.
pub fn phonetic_words(s: &str) -> Vec<String> {
    tokenize_words(s).iter().map(|s| phonetic_key(s)).collect()
}
pub fn phonetic_key(s: &str) -> String {
    let mut s = s.to_lowercase().replace(['\'', '’', 'ʼ', 'ь', 'ъ'], "");
    if version(&s) {
        return s;
    }
    for (a, b) in [
        ("sch", "sh"),
        ("ph", "f"),
        ("ck", "k"),
        ("qu", "kv"),
        ("q", "k"),
        ("x", "ks"),
        ("w", "v"),
        ("kh", "h"),
        ("ch", "h"),
    ] {
        s = s.replace(a, b);
    }
    if s.ends_with("es") && s.len() > 3 && "bdgkmnprtv".contains(s.as_bytes()[s.len() - 3] as char) {
        s.truncate(s.len() - 2);
        s.push('s');
    }
    let chars: Vec<_> = s.chars().collect();
    let mut latin = String::new();
    for (i, c) in chars.iter().copied().enumerate() {
        if c == 'i' && i + 1 < chars.len() - 1 && s.ends_with('e') && chars[i + 1] == 'v' {
            latin.push_str("aj");
            continue;
        }
        if c == 'c' {
            latin.push(if chars.get(i + 1).is_some_and(|c| "eiy".contains(*c)) { 's' } else { 'k' });
            continue;
        }
        let repl = match c {
            'а' | 'я' => "a",
            'б' => "b",
            'в' => "v",
            'г' | 'ґ' => "g",
            'д' => "d",
            'е' | 'є' | 'э' | 'ё' => "e",
            'ж' => "zh",
            'з' => "z",
            'и' | 'і' | 'ї' | 'й' | 'ы' => "i",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' | 'ю' => "u",
            'ф' => "f",
            'х' | 'ч' => "h",
            'ц' => "ts",
            'ш' | 'щ' => "sh",
            'j' => "dj",
            _ => {
                latin.push(c);
                continue;
            }
        };
        latin.push_str(repl);
    }
    let mut out = String::new();
    let mut prev = None;
    for c in latin.chars() {
        let c = if "aeiouy".contains(c) { 'a' } else { c };
        if prev != Some(c) {
            out.push(c);
            prev = Some(c);
        }
    }
    if out.ends_with('a') {
        out.pop();
    }
    out
}
