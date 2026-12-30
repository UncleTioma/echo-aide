use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
pub type Args = BTreeMap<String, String>;

/// Declaration order is the tie-breaking priority.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Command,
    Workflow,
    App,
    /// A Windows tool; after `App` so that an installed app wins a tie.
    Tool,
    Site,
    #[serde(rename = "url")]
    Url,
    Calc,
    Web,
    Ask,
    #[default]
    #[serde(rename = "")]
    Empty,
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Action {
    pub slash: String,
    pub dispatch: String,
    pub args: Args,
    pub ask: bool,
    pub ui: String,
    pub complete: String,
}
impl Action {
    pub(crate) fn slash(s: impl Into<String>) -> Self {
        Self { slash: s.into(), ..Self::default() }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Candidate {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    pub value: String,
    pub score: i32,
    pub strong: bool,
    pub action: Action,
}
impl Candidate {
    pub(crate) fn new(
        id: impl Into<String>,
        kind: Kind,
        title: impl Into<String>,
        subtitle: impl Into<String>,
        score: i32,
        action: Action,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            title: title.into(),
            subtitle: subtitle.into(),
            score,
            strong: score >= 80,
            action,
            ..Self::default()
        }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Result {
    pub query: String,
    pub best: Candidate,
    pub items: Vec<Candidate>,
    pub hints: Vec<String>,
}
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub voice: bool,
    /// The best candidate is carried out without being shown first (chat, pill, voice).
    pub run: bool,
    pub limit: i32,
    pub lang: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogApp {
    pub slug: String,
    pub name: String,
    pub aliases: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogFlow {
    pub alias: String,
    pub name: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Catalog {
    pub version: u64,
    pub apps: Vec<CatalogApp>,
    pub workflows: Vec<CatalogFlow>,
    /// Windows tools to search, as indices into `system_tools::TABLE`.
    #[serde(skip)]
    pub tools: Vec<usize>,
    #[serde(skip)]
    pub(crate) prepared: Vec<super::apps::PreparedApp>,
}
impl Catalog {
    pub fn new(version: u64, apps: Vec<CatalogApp>, workflows: Vec<CatalogFlow>) -> Self {
        let mut catalog = Self { version, apps, workflows, tools: Vec::new(), prepared: Vec::new() };
        catalog.prepare();
        catalog
    }

    pub fn with_tools(mut self, tools: &[usize]) -> Self {
        self.tools = tools.to_vec();
        self
    }

    /// Rebuild cached matching keys after changing the public catalog entries.
    pub fn prepare(&mut self) {
        self.prepared = super::apps::prepare_apps(&self.apps);
    }
}
