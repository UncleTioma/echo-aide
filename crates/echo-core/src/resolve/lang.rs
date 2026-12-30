use serde_json::Value;
use std::sync::LazyLock;
static LANG: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../data/lang.json")).expect("checked embedded language data")
});
pub fn normalize_lang(lang: &str) -> &'static str {
    if lang.trim().eq_ignore_ascii_case("uk") {
        "uk"
    } else {
        "en"
    }
}
pub(crate) fn list(key: &str) -> Vec<&'static str> {
    ["uk", "en"]
        .into_iter()
        .flat_map(|code| LANG[code][key].as_array().into_iter().flatten().filter_map(Value::as_str))
        .collect()
}
pub(crate) fn lookup(key: &str, word: &str) -> Option<&'static str> {
    if key == "numbers" {
        return LANG[key][word].as_str();
    }
    ["en", "uk"].into_iter().find_map(|code| LANG[code][key][word].as_str())
}
pub(crate) fn word_ops() -> Vec<(&'static str, &'static str)> {
    ["uk", "en"]
        .into_iter()
        .flat_map(|code| {
            LANG[code]["CalcWordOps"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| Some((a[0].as_str()?, a[1].as_str()?)))
        })
        .collect()
}
pub fn ui_label(lang: &str, key: &str) -> &'static str {
    LANG[normalize_lang(lang)]["UILabels"][key].as_str().or_else(|| LANG["en"]["UILabels"][key].as_str()).unwrap_or("")
}
pub fn is_date_word(word: &str) -> bool {
    list("DateWords").contains(&word.to_lowercase().as_str())
}
pub(crate) fn generic(word: &str) -> bool {
    list("GenericAppWords").contains(&word.to_lowercase().as_str())
}
pub fn strip_launch_verb(s: &str) -> String {
    let s = s.trim();
    let lower = s.to_lowercase();
    for verb in list("LaunchOpenVerbs") {
        if lower.starts_with(&format!("{verb} ")) {
            return s[verb.len()..].trim().into();
        }
    }
    s.into()
}
