//! Deterministic launcher resolution, independent of Windows.
mod apps;
mod calc;
mod commands;
mod lang;
mod normalize;
mod pattern;
mod registry;
mod slots;
mod tools;
mod types;
mod url;

pub use apps::{phonetic_key, phonetic_words};
pub use calc::{evaluate_calc, format_math_result};
pub use commands::{build_command_action, build_command_action_for_lang};
pub(crate) use lang::generic;
pub use lang::{is_date_word, normalize_lang, strip_launch_verb, ui_label};
pub use normalize::{parse, Parsed};
pub use pattern::{compile_pattern, extract_placeholder_slots, CompiledPattern};
pub use registry::{registry, CommandDef, RegistryData, RunSpec, SiteDef};
pub use slots::{is_valid_host, parse_duration_tokens};
pub use types::*;

use lang::list;
use normalize::tokenize_words;
use std::collections::HashSet;

/// Resolve text or speech against a prepared catalog and the embedded registry.
pub fn resolve(query: &str, catalog: Option<&Catalog>, opt: &Options) -> Result {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.starts_with(['/', '>']) {
        return Result { query: query.into(), ..Result::default() };
    }
    let p = parse(trimmed);
    let mut candidates = Vec::new();
    let mut hints = Vec::new();
    if let Some(cat) = catalog {
        for wf in &cat.workflows {
            let alias = wf.alias.trim().to_lowercase();
            let exact = p.rest == alias
                || (!p.norm_rest.is_empty()
                    && (p.norm_rest == tokenize_words(&wf.alias).join(" ")
                        || p.norm_rest == tokenize_words(&wf.name).join(" ")));
            let prefix = !p.rest.contains(' ') && p.rest.chars().count() >= 2 && alias.starts_with(&p.rest);
            let mut score = if exact {
                100
            } else if prefix {
                84
            } else {
                0
            };
            if score == 0 || p.rest.is_empty() {
                continue;
            }
            if opt.voice && !exact {
                score = 45;
            }
            if p.verb == "search" || (p.verb != "open" && !p.workflow_only && p.words.len() > 3) {
                score = score.min(40);
            }
            candidates.push(Candidate::new(
                &wf.alias,
                Kind::Workflow,
                if wf.name.is_empty() { &wf.alias } else { &wf.name },
                ui_label(&opt.lang, "workflow"),
                score,
                Action::slash(format!("/{}", wf.alias)),
            ));
        }
    }
    if !p.workflow_only {
        let (cmds, hs) = commands::resolve_commands(&p, opt);
        candidates.extend(cmds);
        hints = hs;
        if let Some(cat) = catalog {
            candidates.extend(apps::resolve_apps(&p, cat, opt));
        }
        if let Some(cat) = catalog {
            tools::add_tools(&p, &cat.tools, opt, &mut candidates);
        }
        candidates.extend(commands::resolve_sites(&p, opt));
        if p.verb != "search" {
            if let Some(c) = url::resolve_url(&p) {
                candidates.push(c);
            }
        }
        if p.verb.is_empty() {
            if let Some((expr, formatted, _)) = evaluate_calc(&p.raw_rest) {
                let mut c = Candidate::new(
                    "calc",
                    Kind::Calc,
                    format!("= {formatted}"),
                    &expr,
                    98,
                    Action::slash(format!("/calc {expr}")),
                );
                c.value = formatted;
                candidates.push(c);
            }
        }
        if p.verb == "search" && !p.raw_rest.is_empty() {
            candidates.push(web(&p.raw_rest, &p.engine, 96, opt));
        }
        if p.verb.is_empty() {
            if let Some(first) = p.raw_rest.split_whitespace().next() {
                if ["знайди", "знайти", "find"].contains(&first.to_lowercase().as_str()) {
                    let q = p.raw_rest[first.len()..].trim();
                    if !q.is_empty() {
                        candidates.push(web(q, "google", 90, opt));
                    }
                }
            }
        }
    }
    let mut ask = Candidate::new(
        "ask",
        Kind::Ask,
        ui_label(&opt.lang, "ask"),
        format!("«{trimmed}»"),
        50,
        Action { ask: true, ..Action::default() },
    );
    ask.strong = false;
    candidates.push(ask);
    if !p.workflow_only && p.verb != "search" {
        candidates.push(web(trimmed, "google", 20, opt));
    }
    candidates.retain(|c| c.score >= 30 || matches!(c.kind, Kind::Ask | Kind::Web));
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then(a.kind.cmp(&b.kind))
            // Tools keep the order of their table, not of their names.
            .then_with(|| if a.kind == Kind::Tool { a.value.cmp(&b.value) } else { std::cmp::Ordering::Equal })
            .then(a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            .then(a.id.cmp(&b.id))
    });
    let mut seen = HashSet::new();
    candidates.retain(|c| seen.insert((c.kind, c.id.clone())));
    let limit = if opt.limit <= 0 { 8 } else { opt.limit as usize };
    let items: Vec<_> = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| if i < limit || matches!(c.kind, Kind::Ask | Kind::Web) { Some(c) } else { None })
        .collect();
    if items.iter().any(|c| c.kind == Kind::Command && c.strong) {
        hints.clear();
    }
    Result { query: query.into(), best: items.first().cloned().unwrap_or_default(), items, hints }
}

fn web(q: &str, engine: &str, score: i32, opt: &Options) -> Candidate {
    let id = if engine == "youtube" { "youtube" } else { "google" };
    let template = registry()
        .site_by_id(id)
        .map(|s| s.search.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("https://www.google.com/search?q={q}");
    Candidate::new(
        id,
        Kind::Web,
        ui_label(&opt.lang, if id == "youtube" { "youtube" } else { "web" }),
        format!("«{q}»"),
        score,
        Action::slash(format!("/browser {}", template.replace("{q}", &url::query_escape(q)))),
    )
}
