use super::{
    normalize::tokenize_words,
    normalize_lang,
    pattern::{compile_pattern, CompiledPattern},
    types::Args,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::LazyLock};
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunSpec {
    pub slash: String,
    pub dispatch: String,
    pub args: Args,
    pub ui: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SiteDef {
    pub id: String,
    pub title: String,
    pub titles: Args,
    pub url: String,
    pub names: Vec<String>,
    pub search: String,
}
impl SiteDef {
    pub fn localized_title(&self, lang: &str) -> &str {
        localized(&self.title, &self.titles, lang, false)
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CommandDef {
    pub id: String,
    pub title: String,
    pub titles: Args,
    pub names: Vec<String>,
    pub keywords: Vec<String>,
    pub patterns: Vec<String>,
    pub parser: String,
    pub run: RunSpec,
    pub complete: String,
    #[serde(skip)]
    pub(crate) compiled: Vec<CompiledPattern>,
}
impl CommandDef {
    pub fn localized_title(&self, lang: &str) -> &str {
        localized(&self.title, &self.titles, lang, true)
    }
    pub fn compiled_patterns(&self) -> &[CompiledPattern] {
        &self.compiled
    }
}
fn localized<'a>(title: &'a str, titles: &'a Args, lang: &str, uk: bool) -> &'a str {
    for key in [normalize_lang(lang), "en", if uk { "uk" } else { "en" }] {
        if let Some(v) = titles.get(key).map(|s| s.trim()).filter(|s| !s.is_empty()) {
            return v;
        }
    }
    title
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RegistryData {
    pub version: i32,
    pub app_aliases: Args,
    pub sites: Vec<SiteDef>,
    pub commands: Vec<CommandDef>,
}
impl RegistryData {
    pub fn from_json(data: &str) -> std::result::Result<Self, String> {
        let mut r: Self = serde_json::from_str(data).map_err(|e| e.to_string())?;
        let mut seen = HashSet::new();
        for s in &r.sites {
            if s.id.is_empty() || !seen.insert(s.id.to_lowercase()) {
                return Err(format!("empty or duplicate site id {:?}", s.id));
            }
        }
        seen.clear();
        for c in &mut r.commands {
            if c.id.is_empty() || !seen.insert(c.id.clone()) {
                return Err(format!("empty or duplicate command id {:?}", c.id));
            }
            c.compiled = c
                .patterns
                .iter()
                .map(|p| compile_pattern(p))
                .collect::<std::result::Result<_, _>>()
                .map_err(|e| format!("command {:?}: {e}", c.id))?;
        }
        Ok(r)
    }
    pub fn site_by_id(&self, id: &str) -> Option<&SiteDef> {
        self.sites.iter().find(|s| s.id.to_lowercase() == id.to_lowercase())
    }
}
static REGISTRY: LazyLock<RegistryData> = LazyLock::new(|| {
    RegistryData::from_json(include_str!("../../data/launcher.json")).expect("checked embedded launcher registry")
});
pub fn registry() -> &'static RegistryData {
    &REGISTRY
}
pub(crate) fn names_match(names: &[String], raw: &str, norm: &str) -> bool {
    names.iter().any(|n| n.trim().to_lowercase() == raw || (!norm.is_empty() && tokenize_words(n).join(" ") == norm))
}
