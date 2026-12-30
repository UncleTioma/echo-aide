//! Ranking of the pill's suggestion list: a port of 0.48 `utils/commandMatch.ts` for `/` and `>`,
//! the resolver for plain text, and the aliases drop-down.

use crate::catalog::CatalogEntry;
use crate::projects::UserAlias;
use crate::resolve::{phonetic_key, phonetic_words};
use crate::slash::{self, AppItem, Category, SlashCommand};
use crate::spotlight::{self, Intent};

pub const MAX_COMMANDS: usize = 50;
pub const MAX_PLAIN: usize = 6;
/// Plain text longer than this with nothing specific to offer is a question, not a lookup.
const MAX_WORDS_FOR_GENERIC: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Command,
    App,
    Alias,
    Calc,
    Web,
    Ask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub title: String,
    pub detail: String,
    pub kind: ItemKind,
    pub requires_args: bool,
    pub intent: Intent,
}

impl Item {
    /// What Tab writes into the field.
    pub fn completion(&self) -> Option<String> {
        match (&self.intent, self.kind) {
            (Intent::Copy(value), ItemKind::Calc) => Some(value.clone()),
            _ if self.title.starts_with('/') => Some(format!("{} ", self.title)),
            _ => None,
        }
    }
}

/// Everything suggestions are made from.
pub struct Sources<'a> {
    pub commands: &'a [SlashCommand],
    pub entries: &'a [CatalogEntry],
    pub aliases: &'a [UserAlias],
    pub lang: &'a str,
}

pub fn is_slash(draft: &str) -> bool {
    draft.starts_with('/') || draft.starts_with('>')
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '+')).filter(|w| !w.is_empty())
}

/// Version-like words ("2", "iv") must match exactly.
fn is_selector(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| matches!(c, 'i' | 'v' | 'x' | '0'..='9'))
}

/// `/echo wea`, `/echo-wea` and `/wea` ask for the same thing.
fn command_query(draft: &str) -> String {
    let q = draft.get(1..).unwrap_or("").to_lowercase();
    let q = q.trim();
    match q.strip_prefix("echo") {
        Some(rest) if rest.is_empty() || rest.starts_with([' ', '-']) => {
            rest.trim_start_matches([' ', '-']).trim().to_string()
        }
        _ => q.to_string(),
    }
}

/// Tier of `command` for `q` (lower is better), `None` when it does not match.
fn tier(command: &SlashCommand, q: &str) -> Option<u8> {
    let names: Vec<String> = std::iter::once(command.name.trim_start_matches('/'))
        .chain(command.aliases.iter().map(String::as_str))
        .map(str::to_lowercase)
        .collect();
    let name_words: Vec<&str> = names.iter().flat_map(|n| words(n)).collect();
    let query_words: Vec<&str> = words(q).collect();
    if query_words.iter().any(|w| is_selector(w) && !name_words.contains(w)) {
        return None;
    }
    if q.is_empty() || names.iter().any(|n| n == q) {
        return Some(1);
    }
    if names.iter().any(|n| n.starts_with(q)) {
        return Some(2);
    }
    if name_words.iter().any(|w| w.starts_with(q)) {
        return Some(3);
    }
    if name_words.len() >= 2 && q.chars().count() >= 2 {
        let initials: String = name_words.iter().filter_map(|w| w.chars().next()).collect();
        if initials.starts_with(q) {
            return Some(4);
        }
    }
    if !query_words.is_empty() && query_words.iter().all(|w| w.chars().count() >= 3) {
        let keys: Vec<String> = names.iter().flat_map(|n| phonetic_words(n)).collect();
        let sounds_like = query_words
            .iter()
            .map(|w| phonetic_key(w))
            .all(|k| !k.is_empty() && keys.iter().any(|t| if is_selector(&k) { *t == k } else { t.starts_with(&k) }));
        if sounds_like {
            return Some(5);
        }
    }
    // Unlike 0.48, descriptions do not match: `/w` must not offer `/model ollama` for "qwen".
    None
}

/// The command word of the draft once a space follows it: `code` for `/code ech`.
fn command_head(draft: &str) -> Option<String> {
    let lower = draft.get(1..).unwrap_or("").to_lowercase();
    let mut rest = lower.trim_start();
    if let Some(after) = rest.strip_prefix("echo").filter(|r| r.starts_with([' ', '-'])) {
        rest = after.trim_start_matches([' ', '-']);
    }
    rest.split_once(char::is_whitespace).map(|(head, _)| head.to_string())
}

/// `/steam` typed in full names an installed app and no command: Enter has to run it, so a
/// command that merely resembles it must not be offered.
pub fn typed_app(draft: &str, commands: &[SlashCommand], apps: &[AppItem]) -> bool {
    if !is_slash(draft) {
        return false;
    }
    let q = command_query(draft);
    !q.contains(char::is_whitespace)
        && !commands.iter().any(|c| {
            c.name.trim_start_matches('/').to_lowercase() == q || c.aliases.iter().any(|a| a.to_lowercase() == q)
        })
        && slash::names_app(apps, &q)
}

/// Indices into `commands`, best first.
pub fn match_commands(draft: &str, commands: &[SlashCommand]) -> Vec<usize> {
    if !is_slash(draft) {
        return Vec::new();
    }
    let q = command_query(draft);
    // Own workflows first, then built-in widgets once something was typed; on a bare `/` the
    // variants such as `/model gpt` go last.
    let priority = |c: &SlashCommand| match c.category {
        Category::Workflow => 0,
        Category::Widget if !q.is_empty() => 1,
        _ if q.is_empty() && c.name.contains(' ') => 3,
        _ => 2,
    };
    // Projects are offered only after their own command and a space.
    let head = command_head(draft);
    let offered = |c: &SlashCommand| {
        c.category != Category::Project
            || c.name.trim_start_matches('/').split(' ').next() == head.as_deref()
    };
    let mut ranked: Vec<(u8, usize)> = commands
        .iter()
        .enumerate()
        .filter(|(_, c)| offered(c))
        .filter_map(|(i, c)| tier(c, &q).map(|t| (t, i)))
        .collect();
    ranked.sort_by(|&(ta, a), &(tb, b)| {
        let (a, b) = (&commands[a], &commands[b]);
        ta.cmp(&tb)
            .then_with(|| priority(a).cmp(&priority(b)))
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| a.name.cmp(&b.name))
    });
    ranked.into_iter().take(MAX_COMMANDS).map(|(_, i)| i).collect()
}

fn command_item(command: &SlashCommand, aliases: &[UserAlias]) -> Item {
    let slug = command.name.trim_start_matches('/');
    let alias = aliases.iter().any(|a| a.alias == slug);
    Item {
        title: command.name.clone(),
        detail: command.description.clone(),
        kind: if alias { ItemKind::Alias } else { ItemKind::Command },
        requires_args: command.requires_args,
        intent: if alias { Intent::Alias(slug.into()) } else { Intent::Slash(command.name.clone()) },
    }
}

/// The aliases drop-down: every user alias, by name.
pub fn alias_items(aliases: &[UserAlias]) -> Vec<Item> {
    let mut items: Vec<Item> = aliases
        .iter()
        .map(|a| Item {
            title: format!("/{}", a.alias),
            detail: if a.name.is_empty() { a.target.clone() } else { a.name.clone() },
            kind: ItemKind::Alias,
            requires_args: false,
            intent: Intent::Alias(a.alias.clone()),
        })
        .collect();
    items.sort_by_key(|a| a.detail.to_lowercase());
    items
}

fn plain_items(draft: &str, sources: &Sources<'_>) -> Vec<Item> {
    let rows = spotlight::search(draft, sources.entries, sources.aliases, sources.lang);
    let items: Vec<Item> = rows
        .into_iter()
        .take(MAX_PLAIN)
        .map(|row| {
            let kind = match row.group {
                "Apps" => ItemKind::App,
                "Aliases and projects" => ItemKind::Alias,
                "Ask Echo" => ItemKind::Ask,
                "Web" => ItemKind::Web,
                _ if matches!(row.intent, Intent::Copy(_)) => ItemKind::Calc,
                _ => ItemKind::Command,
            };
            Item { title: row.title, detail: row.detail, kind, requires_args: false, intent: row.intent }
        })
        .collect();
    let specific = items.iter().any(|i| !matches!(i.kind, ItemKind::Ask | ItemKind::Web));
    if specific || draft.split_whitespace().count() <= MAX_WORDS_FOR_GENERIC {
        items
    } else {
        Vec::new()
    }
}

pub fn suggest(draft: &str, sources: &Sources<'_>) -> Vec<Item> {
    if is_slash(draft) {
        if typed_app(draft, sources.commands, &spotlight::apps(sources.entries)) {
            return Vec::new();
        }
        match_commands(draft, sources.commands)
            .into_iter()
            .map(|i| command_item(&sources.commands[i], sources.aliases))
            .collect()
    } else if draft.trim().is_empty() {
        Vec::new()
    } else {
        plain_items(draft.trim(), sources)
    }
}
