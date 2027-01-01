//! English keys with an embedded Ukrainian catalogue and runtime language switching.

use std::collections::{hash_map::Entry, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Language {
    #[default]
    En,
    Uk,
}

static UKRAINIAN: AtomicBool = AtomicBool::new(false);
static TRANSLATIONS: OnceLock<HashMap<String, String>> = OnceLock::new();
const UK: &str = include_str!("../i18n/uk.txt");

pub fn set_language(language: Language) {
    UKRAINIAN.store(language == Language::Uk, Ordering::Relaxed);
}

pub fn language() -> Language {
    if UKRAINIAN.load(Ordering::Relaxed) {
        Language::Uk
    } else {
        Language::En
    }
}

pub fn language_from_locale(locale: &str) -> Language {
    if locale.get(..2).is_some_and(|s| s.eq_ignore_ascii_case("uk")) {
        Language::Uk
    } else {
        Language::En
    }
}

fn translations() -> &'static HashMap<String, String> {
    TRANSLATIONS.get_or_init(|| parse(UK).0)
}

/// Missing translations borrow the English key unchanged.
pub fn tr(key: &str) -> &str {
    tr_for(language(), key)
}

pub fn tr_for(lang: Language, key: &str) -> &str {
    if lang == Language::Uk {
        translations().get(key).map_or(key, String::as_str)
    } else {
        key
    }
}

/// For an English word that needs different translations by place: the catalogue key is
/// `context|key`, English shows `key`.
pub fn tr_in<'a>(context: &str, key: &'a str) -> &'a str {
    tr_in_for(language(), context, key)
}

pub fn tr_in_for<'a>(lang: Language, context: &str, key: &'a str) -> &'a str {
    if lang == Language::Uk {
        translations().get(&format!("{context}|{key}")).map_or_else(|| tr_for(lang, key), String::as_str)
    } else {
        key
    }
}

pub fn tr_args(key: &str, args: &[(&str, &str)]) -> String {
    substitute(tr(key), args)
}

fn substitute(mut text: &str, args: &[(&str, &str)]) -> String {
    let mut result = String::with_capacity(text.len());
    while let Some(start) = text.find('{') {
        result.push_str(&text[..start]);
        text = &text[start..];
        let Some(end) = text.find('}') else {
            break;
        };
        let name = &text[1..end];
        result.push_str(args.iter().find(|(key, _)| *key == name).map_or(&text[..=end], |(_, value)| *value));
        text = &text[end + 1..];
    }
    result.push_str(text);
    result
}

/// Counts are nonnegative integers (`u64`), including the full `u64` range.
/// Missing or incomplete plural translations fall back to the English forms.
pub fn trn(n: u64, one: &str, other: &str) -> String {
    let english = if n == 1 { one } else { other };
    let form = if language() == Language::Uk {
        translations()
            .get(one)
            .and_then(|value| {
                let mut forms = value.split('|');
                let one = forms.next()?;
                let few = forms.next()?;
                let many = forms.next()?;
                if forms.next().is_some() || [one, few, many].contains(&"") {
                    return None;
                }
                Some(if n % 10 == 1 && n % 100 != 11 {
                    one
                } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
                    few
                } else {
                    many
                })
            })
            .unwrap_or(english)
    } else {
        english
    };
    substitute(form, &[("n", &n.to_string())])
}

/// Reports catalogue errors with one-based line numbers; invalid entries are skipped.
pub fn validate(src: &str) -> Vec<String> {
    parse(src).1
}

fn parse(src: &str) -> (HashMap<String, String>, Vec<String>) {
    let mut entries = HashMap::new();
    let mut errors = Vec::new();
    for (index, line) in src.lines().enumerate() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('\t') else {
            errors.push(format!("line {}: missing TAB separator", index + 1));
            continue;
        };
        let key = decode(key);
        if key.is_empty() {
            errors.push(format!("line {}: empty key", index + 1));
        } else {
            match entries.entry(key) {
                Entry::Occupied(entry) => errors.push(format!("line {}: duplicate key {:?}", index + 1, entry.key())),
                Entry::Vacant(entry) => {
                    entry.insert(decode(value));
                }
            }
        }
    }
    (entries, errors)
}

// Preserve unknown escapes so translators cannot silently lose text.
fn decode(text: &str) -> String {
    let mut chars = text.chars();
    let mut result = String::with_capacity(text.len());
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => result.push('\n'),
                Some('t') => result.push('\t'),
                Some('\\') => result.push('\\'),
                Some(other) => {
                    result.push('\\');
                    result.push(other);
                }
                None => result.push('\\'),
            }
        } else {
            result.push(ch);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn tolerant_parser_decodes_both_columns_and_keeps_first_duplicate() {
        let (entries, errors) =
            parse("# header\r\n\r\nkey\\n\\t\tvalue\\t\\n\r\nbad\n\tvalue\nkey\\n\\t\tduplicate\nlast\tok\\\\\\q\\");
        assert_eq!(errors.len(), 3);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries["key\n\t"], "value\t\n");
        assert_eq!(entries["last"], "ok\\\\q\\");
    }
}
