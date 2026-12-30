//! Local masking, request construction and response validation; no network or IO.
mod hash;
mod model;
mod names;
mod regex;
pub mod store;
pub use model::*;
pub use names::proper_noun_entities;
pub use regex::{luhn, regex_entities};

use crate::i18n::tr;
use ::regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const MODEL_UNAVAILABLE_WARNING: &str =
    "The local model failed; names were masked using rules only. Review the text: ";
pub type ReplacementMap = BTreeMap<String, String>;
pub type Detector<'a> = dyn FnMut(&str) -> std::result::Result<Vec<Entity>, ModelError> + 'a;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entity {
    pub text: String,
    #[serde(rename = "type")]
    pub kind: String,
}
impl Entity {
    pub fn new(text: &str, kind: &str) -> Self {
        Self { text: text.into(), kind: kind.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MaskedResult {
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub warning: String,
    pub hash: String,
    // Only explicit local-state export may serialize originals.
    #[serde(skip)]
    pub map: ReplacementMap,
}
impl MaskedResult {
    pub fn apply(&self, text: &str) -> String {
        replace(text, &self.map)
    }
    pub fn restore(&self, text: &str) -> String {
        restore(text, &self.map)
    }
    pub fn preview(&self, original: &str) -> Preview {
        preview(original, &self.map, &self.warning)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnonymousCache {
    pub hash: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub warning: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<String>,
}

/// Persist this only in local private storage, never in a model request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalState {
    pub map: ReplacementMap,
    /// Removed words no longer mask input, but old answers must still restore.
    pub retired_map: ReplacementMap,
    pub cache: Option<AnonymousCache>,
    pub manual_words: Vec<String>,
    pub excluded_words: Vec<String>,
}

#[derive(Default)]
pub struct Engine {
    state: LocalState,
}

impl Engine {
    pub fn from_state(state: LocalState) -> Self {
        Self { state }
    }
    pub fn local_state(&self) -> &LocalState {
        &self.state
    }
    pub fn into_local_state(self) -> LocalState {
        self.state
    }

    pub fn add_word(&mut self, word: &str) {
        let word = word.trim();
        if word.is_empty() {
            return;
        }
        self.state.excluded_words.retain(|w| w.to_lowercase() != word.to_lowercase());
        if !self.state.manual_words.iter().any(|w| w.to_lowercase() == word.to_lowercase()) {
            self.state.manual_words.push(word.into());
        }
        add_entity_reserved(&mut self.state.map, &Entity::new(word, "OTHER"), &self.state.retired_map);
        self.state.cache = None;
    }

    /// Removing a preview word explicitly excludes it from subsequent discovery.
    pub fn remove_word(&mut self, word: &str) {
        let word = word.trim();
        if word.is_empty() {
            return;
        }
        self.state.manual_words.retain(|w| w.to_lowercase() != word.to_lowercase());
        let removed: Vec<_> = self
            .state
            .map
            .iter()
            .filter(|(_, value)| value.to_lowercase() == word.to_lowercase())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        for (key, value) in removed {
            self.state.map.remove(&key);
            self.state.retired_map.insert(key, value);
        }
        if !self.state.excluded_words.iter().any(|w| w.to_lowercase() == word.to_lowercase()) {
            self.state.excluded_words.push(word.into());
        }
        self.state.cache = None;
    }

    pub fn prepare(
        &mut self,
        text: &str,
        extras: &[String],
        detector: Option<&mut Detector<'_>>,
    ) -> Result<MaskedResult, ModelError> {
        self.prepare_with_cancel(text, extras, detector, &|| false)
    }

    pub fn prepare_with_cancel(
        &mut self,
        text: &str,
        extras: &[String],
        mut detector: Option<&mut Detector<'_>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<MaskedResult, ModelError> {
        if cancelled() {
            return Err(ModelError::Cancelled);
        }
        let fingerprint = hash::sha256(text);
        let mut all_extras = self.state.manual_words.clone();
        all_extras.extend_from_slice(extras);
        if let Some(cache) = &self.state.cache {
            if cache.hash == fingerprint
                && cache.extras == all_extras
                && cache.warning.is_empty()
                && cache.text == replace(text, &self.state.map)
            {
                return Ok(MaskedResult {
                    text: replace(text, &self.state.map),
                    warning: String::new(),
                    hash: fingerprint,
                    map: self.state.map.clone(),
                });
            }
        }
        let mut map = self.state.map.clone();
        let add = |map: &mut ReplacementMap, entity: Entity| {
            if !self.state.excluded_words.iter().any(|w| w.to_lowercase() == entity.text.to_lowercase()) {
                add_entity_reserved(map, &entity, &self.state.retired_map);
            }
        };
        for entity in regex_entities(text) {
            add(&mut map, entity);
        }
        for word in &all_extras {
            if !word.trim().is_empty() {
                add(&mut map, Entity::new(word.trim(), "OTHER"));
            }
        }
        let mut warning = String::new();
        if let Some(ref mut detect) = detector {
            for chunk in chunks(text, 1200) {
                let mut checked = |part: &str| {
                    if cancelled() {
                        Err(ModelError::Cancelled)
                    } else {
                        detect(part)
                    }
                };
                match detect_adaptive(&chunk, &mut checked) {
                    Ok(entities) => {
                        for mut entity in entities {
                            entity.text = entity.text.trim().into();
                            // A long recording names the same people in every part; a
                            // known one needs no matching, which compiles a pattern.
                            if !is_known(&map, &entity.text) && accept_model_entity(&chunk, &entity) {
                                add(&mut map, entity);
                            }
                        }
                    }
                    Err(ModelError::Cancelled) => return Err(ModelError::Cancelled),
                    Err(error) => {
                        warning = format!(
                            "{}{}",
                            tr(MODEL_UNAVAILABLE_WARNING),
                            error.to_string().replace(['\r', '\n'], "; ")
                        );
                        break;
                    }
                }
            }
        } else {
            warning = format!("{}{}", tr(MODEL_UNAVAILABLE_WARNING), tr("The built-in model is not running"));
        }
        for entity in proper_noun_entities(text) {
            if !fully_masked(&replace(&entity.text, &map))
                && !self.state.excluded_words.iter().any(|w| w.to_lowercase() == entity.text.to_lowercase())
            {
                add_entity_reserved(&mut map, &entity, &self.state.retired_map);
            }
        }
        if cancelled() {
            return Err(ModelError::Cancelled);
        }
        let masked = replace(text, &map);
        self.state.map = map.clone();
        self.state.cache = Some(AnonymousCache {
            hash: fingerprint.clone(),
            text: masked.clone(),
            warning: warning.clone(),
            extras: all_extras,
        });
        Ok(MaskedResult { text: masked, warning, hash: fingerprint, map })
    }

    /// Questions/history use the same mapping and return warnings to the caller.
    pub fn apply(
        &mut self,
        text: &str,
        extras: &[String],
        detector: Option<&mut Detector<'_>>,
    ) -> Result<MaskedResult, ModelError> {
        let transcript_cache = self.state.cache.take();
        let result = self.prepare(text, extras, detector);
        self.state.cache = transcript_cache;
        result
    }
    pub fn restore(&self, text: &str) -> String {
        let mut map = self.state.retired_map.clone();
        map.extend(self.state.map.clone());
        restore(text, &map)
    }
    pub fn preview(&self, text: &str, warning: &str) -> Preview {
        preview(text, &self.state.map, warning)
    }
}

pub fn cloud_provider(provider: &str) -> bool {
    !matches!(provider.to_lowercase().as_str(), "ollama" | "lmstudio" | "local")
}

pub fn word_boundary(text: &str, start: usize, end: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.get(..start).is_some_and(|before| !before.chars().next_back().is_some_and(word))
        && text.get(end..).is_some_and(|after| !after.chars().next().is_some_and(word))
}

pub fn same_stem(a: &str, b: &str) -> bool {
    let a: Vec<_> = a.to_lowercase().chars().collect();
    let b: Vec<_> = b.to_lowercase().chars().collect();
    if a.len() < 5 || b.len() < 5 || !a.iter().chain(b.iter()).all(|c| c.is_alphabetic()) {
        return false;
    }
    let n = a.len().min(b.len()) - 2;
    a[..n] == b[..n]
}

pub fn entity_pattern(text: &str, inflect: bool) -> Result<Regex, ::regex::Error> {
    let mut pattern = String::from("(?i)");
    if inflect {
        let mut word = String::new();
        let flush = |word: &mut String, pattern: &mut String| {
            let chars: Vec<_> = word.chars().collect();
            if chars.len() >= 5 {
                let cut = if chars.len() <= 6 { 1 } else { 2 };
                pattern.push_str(&::regex::escape(&chars[..chars.len() - cut].iter().collect::<String>()));
                pattern.push_str(r"[\p{L}]{0,4}");
            } else {
                pattern.push_str(&::regex::escape(word));
            }
            word.clear();
        };
        for c in text.chars() {
            if c.is_alphabetic() {
                word.push(c);
            } else {
                flush(&mut word, &mut pattern);
                pattern.push_str(&::regex::escape(&c.to_string()));
            }
        }
        flush(&mut word, &mut pattern);
    } else {
        pattern.push_str(&::regex::escape(text));
    }
    Regex::new(&pattern)
}

fn entity_matches(text: &str, entity: &str, inflect: bool) -> Vec<(usize, usize)> {
    match entity_pattern(entity, inflect) {
        Ok(pattern) => pattern.find_iter(text).map(|m| (m.start(), m.end())).collect(),
        // Oversized manual phrases can exceed the regex compiler's size budget.
        // Keep literal masking available instead of panicking on user input.
        Err(_) => text.match_indices(entity).map(|(start, value)| (start, start + value.len())).collect(),
    }
}

pub fn contains_entity(text: &str, entity: &str) -> bool {
    !entity.is_empty()
        && entity_matches(text, entity, false).into_iter().any(|(start, end)| word_boundary(text, start, end))
}

pub fn accept_model_entity(chunk: &str, entity: &Entity) -> bool {
    if entity.text.chars().count() < 3 {
        return false;
    }
    let digits = entity.text.chars().filter(|c| c.is_numeric()).count();
    if digits > 0 {
        return digits >= 5 && contains_entity(chunk, &entity.text);
    }
    entity_matches(chunk, &entity.text, entity.kind == "PERSON").into_iter().any(|(start, end)| {
        word_boundary(chunk, start, end) && chunk[start..end].chars().next().is_some_and(char::is_uppercase)
    })
}

pub fn add_entity(map: &mut ReplacementMap, entity: &Entity) {
    add_entity_reserved(map, entity, &ReplacementMap::new());
}

fn is_known(map: &ReplacementMap, text: &str) -> bool {
    let text = text.to_lowercase();
    map.values().any(|original| original.to_lowercase() == text)
}

fn add_entity_reserved(map: &mut ReplacementMap, entity: &Entity, reserved: &ReplacementMap) {
    if entity.text.trim().is_empty() {
        return;
    }
    let prefix = match entity.kind.as_str() {
        "PERSON" => "ОСОБА",
        "ADDRESS" => "АДРЕСА",
        "PHONE" => "ТЕЛЕФОН",
        "EMAIL" => "EMAIL",
        "IBAN" => "IBAN",
        "CARD" => "КАРТКА",
        "ID" => "ДОКУМЕНТ",
        _ => "ІНШЕ",
    };
    if map.iter().any(|(key, original)| {
        original.to_lowercase() == entity.text.to_lowercase()
            || (key.starts_with("[ОСОБА_") && prefix == "ОСОБА" && same_stem(original, &entity.text))
    }) {
        return;
    }
    for n in 1u64.. {
        let key = format!("[{prefix}_{n}]");
        if reserved.contains_key(&key) {
            continue;
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = map.entry(key) {
            entry.insert(entity.text.clone());
            return;
        }
    }
}

fn fully_masked(text: &str) -> bool {
    placeholder_pattern().replace_all(text, "").trim().is_empty()
}

fn placeholder_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"\[[^\[\]]+_[0-9]+\]").expect("constant placeholder regex"))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PreviewSpan {
    /// UTF-8 byte offsets in the original text, never character indices.
    pub start: usize,
    pub end: usize,
    pub original: String,
    pub replacement: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Preview {
    pub text: String,
    pub warning: String,
    pub spans: Vec<PreviewSpan>,
}

pub fn preview(text: &str, map: &ReplacementMap, warning: &str) -> Preview {
    let mut hits = Vec::new();
    for (key, original) in map {
        if original.is_empty() {
            continue;
        }
        for (start, end) in entity_matches(text, original, key.starts_with("[ОСОБА_")) {
            if word_boundary(text, start, end) {
                hits.push(PreviewSpan { start, end, original: text[start..end].into(), replacement: key.clone() });
            }
        }
    }
    hits.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| b.end.cmp(&a.end)));
    let mut output = String::new();
    let mut spans = Vec::new();
    let mut pos = 0;
    for hit in hits {
        if hit.start < pos {
            continue;
        }
        output.push_str(&text[pos..hit.start]);
        output.push_str(&hit.replacement);
        pos = hit.end;
        spans.push(hit);
    }
    output.push_str(&text[pos..]);
    Preview { text: output, warning: warning.into(), spans }
}

pub fn replace(text: &str, map: &ReplacementMap) -> String {
    preview(text, map, "").text
}

/// Replace placeholders once, so an original containing another placeholder is
/// never recursively interpreted as a second mapping.
pub fn restore(text: &str, map: &ReplacementMap) -> String {
    placeholder_pattern()
        .replace_all(text, |caps: &::regex::Captures<'_>| {
            map.get(&caps[0]).cloned().unwrap_or_else(|| caps[0].to_owned())
        })
        .into_owned()
}

/// Prefer newline boundaries while keeping every chunk within the rune budget.
pub fn chunks(text: &str, limit: usize) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let chars: Vec<_> = text.chars().collect();
    let mut result = Vec::new();
    let mut pos = 0;
    while pos < chars.len() {
        let mut n = limit.min(chars.len() - pos);
        if pos + n < chars.len() {
            if let Some(newline) = (1..n).rev().find(|i| chars[pos + i] == '\n') {
                n = newline + 1;
            }
        }
        result.push(chars[pos..pos + n].iter().collect());
        pos += n;
    }
    result
}
