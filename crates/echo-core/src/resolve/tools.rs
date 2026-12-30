//! Windows tools among the candidates, and how they stand next to installed apps.
use super::{normalize::tokenize_words, *};
use crate::system_tools::{self, Tool, TABLE};

/// Whether an installed app is this very tool (a Start menu shortcut to the same console).
fn same(app: &Candidate, tool: &Tool) -> bool {
    let title = tokenize_words(&app.title);
    title == tokenize_words(tool.en)
        || title == tokenize_words(tool.uk)
        || app.id.eq_ignore_ascii_case(tool.stem())
        || app.id == crate::catalog::slugify(tool.en)
}

/// Commands and stems that are also ordinary words.
const ORDINARY: &[&str] =
    &["services", "control", "magnify", "firewall", "main", "intl", "timedate", "tpm", "wf", "powershell"];

/// Whether a message with no "open" in it can only mean this tool: its command (`devmgmt`,
/// `appwiz.cpl`) or its full name of two words or more. Anything else ("sound", "update") is a
/// question for the model.
fn unmistakable(p: &Parsed, tool: &Tool) -> bool {
    let raw = p.rest.trim();
    let command = raw.eq_ignore_ascii_case(tool.cmd) || raw.eq_ignore_ascii_case(tool.stem());
    (command && !ORDINARY.contains(&raw))
        || [tool.en, tool.uk].iter().any(|name| name.split_whitespace().count() > 1 && tokenize_words(name) == p.words)
}

pub(crate) fn add_tools(p: &Parsed, available: &[usize], opt: &Options, candidates: &mut Vec<Candidate>) {
    if p.rest.is_empty() || available.is_empty() {
        return;
    }
    let mut found = system_tools::matches(p, available);
    // One thing is listed once: a shell keeps the app, a console keeps the tool.
    found.retain(|&(i, _)| {
        !(TABLE[i].app_first && candidates.iter().any(|c| c.kind == Kind::App && same(c, &TABLE[i])))
    });
    candidates.retain(|c| c.kind != Kind::App || !found.iter().any(|&(i, _)| same(c, &TABLE[i])));

    // An app asked for by name stays first: by name or its start, or by one whole word of it.
    let apps = || candidates.iter().filter(|c| c.kind == Kind::App);
    let cap = if apps().any(|c| c.score >= 90) {
        89
    } else if p.words.len() == 1 && apps().any(|c| c.score == 85 && tokenize_words(&c.title).contains(&p.words[0])) {
        84
    } else {
        100
    };

    for (i, mut score) in found {
        let tool = &TABLE[i];
        let exact = score == 100;
        // The command itself (`appwiz.cpl`) can mean nothing else.
        if !p.rest.eq_ignore_ascii_case(tool.cmd) {
            score = score.min(cap);
        }
        // Run unseen, only a full name may open a tool ("count" is not "performance counters"),
        // and without "open" not even every full one.
        if (opt.voice || opt.run) && !(exact && (p.verb == "open" || unmistakable(p, tool))) {
            score = score.min(45);
        }
        if p.verb == "search" || (!exact && p.verb != "open" && p.words.len() > 3) {
            score = score.min(40);
        }
        let uk = normalize_lang(&opt.lang) == "uk";
        let mut c = Candidate::new(
            tool.id,
            Kind::Tool,
            tool.name(uk),
            tool.detail(),
            score,
            Action::slash(format!("/open_app {}", system_tools::slug(tool))),
        );
        c.value = format!("{i:04}");
        candidates.push(c);
    }
}
