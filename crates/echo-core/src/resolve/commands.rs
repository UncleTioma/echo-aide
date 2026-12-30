use super::{
    normalize::{spaces, tokenize_words},
    pattern::render_template,
    registry::names_match,
    *,
};
mod currency;
pub(crate) fn resolve_commands(p: &Parsed, opt: &Options) -> (Vec<Candidate>, Vec<String>) {
    if p.rest.is_empty() {
        return (vec![], vec![]);
    }
    let mut out = Vec::new();
    let mut hints = Vec::new();
    for cmd in &registry().commands {
        let keyword = contains_any(&p.words, &cmd.keywords);
        if keyword || contains_any(&p.words, &cmd.names) {
            hints.push(cmd.id.clone());
        }
        let exact = names_match(&cmd.names, &p.rest, &p.norm_rest)
            || (p.verb == "open" && cmd.names.iter().any(|n| n.trim().to_lowercase() == p.full_rest));
        let mut score = 0;
        let mut args = Args::new();
        let mut complete = false;
        if exact {
            score = 100;
            args = currency::run_parser(&cmd.parser, &p.raw_rest).unwrap_or_default();
            complete = !cmd.complete.is_empty() && args.is_empty();
        }
        if score == 0 {
            let matched = cmd.compiled.iter().find_map(|cp| cp.match_text(&p.raw_rest)).or_else(|| {
                if p.verb == "open" && !p.full_rest.is_empty() && p.full_rest != p.rest {
                    cmd.compiled.iter().find_map(|cp| cp.match_text(&p.raw_full_rest))
                } else {
                    None
                }
            });
            if let Some(a) = matched {
                score = 95;
                args = a;
            }
        }
        if score == 0 && !cmd.parser.is_empty() {
            if let Some(a) = currency::run_parser(&cmd.parser, &p.raw_rest) {
                score = 95;
                args = a;
            }
        }
        if score == 0
            && p.words.len() == 1
            && p.norm_rest == p.words[0]
            && p.words[0].chars().count() >= 3
            && cmd.names.iter().any(|n| {
                n.trim().to_lowercase().starts_with(&p.rest) || tokenize_words(n).join(" ").starts_with(&p.words[0])
            })
        {
            score = 84;
            complete = !cmd.complete.is_empty();
            if opt.voice && !complete {
                score = 45;
            }
        }
        if score == 0 && keyword {
            score = 40;
            complete = !cmd.complete.is_empty();
        }
        if score == 0 {
            continue;
        }
        let (action, subtitle) = if complete {
            (Action { complete: cmd.complete.clone(), ..Action::default() }, ui_label(&opt.lang, "command").into())
        } else {
            build_command_action_for_lang(cmd, &args, &opt.lang)
        };
        if opt.voice && complete {
            score = 30;
        }
        if p.verb == "search" {
            score = score.min(40);
        }
        out.push(Candidate::new(&cmd.id, Kind::Command, cmd.localized_title(&opt.lang), subtitle, score, action));
    }
    (out, hints)
}
fn contains_any(hay: &[String], needles: &[String]) -> bool {
    needles.iter().any(|s| {
        let words = tokenize_words(s);
        !words.is_empty() && hay.windows(words.len()).any(|w| w == words)
    })
}
pub(crate) fn resolve_sites(p: &Parsed, opt: &Options) -> Vec<Candidate> {
    let target = site_target(&p.rest, p.verb == "open");
    if target.is_empty() {
        return vec![];
    }
    let norm = tokenize_words(target).join(" ");
    registry()
        .sites
        .iter()
        .filter(|s| names_match(&s.names, target, &norm))
        .map(|s| {
            let score = if p.verb == "search" || (p.verb != "open" && p.words.len() > 3) { 40 } else { 92 };
            Candidate::new(
                &s.id,
                Kind::Site,
                s.localized_title(&opt.lang),
                &s.url,
                score,
                Action::slash(format!("/browser {}", s.url)),
            )
        })
        .collect()
}
pub(crate) fn site_target(s: &str, open: bool) -> &str {
    if open {
        let lower = s.to_lowercase();
        for prefix in ["сайт ", "website ", "site "] {
            if lower.starts_with(prefix) {
                return s[prefix.len()..].trim();
            }
        }
    }
    s.trim()
}
pub fn build_command_action(cmd: &CommandDef, args: &Args) -> (Action, String) {
    build_command_action_for_lang(cmd, args, "")
}
pub fn build_command_action_for_lang(cmd: &CommandDef, slots: &Args, lang: &str) -> (Action, String) {
    if !cmd.run.ui.is_empty() {
        return (Action { ui: cmd.run.ui.clone(), ..Action::default() }, ui_label(lang, "command").into());
    }
    if !cmd.run.dispatch.is_empty() {
        let mut args = Args::new();
        if !cmd.run.args.is_empty() {
            for (key, tmpl) in &cmd.run.args {
                let value = render_template(tmpl, slots).trim().to_owned();
                if !value.is_empty() {
                    args.insert(key.clone(), value);
                }
            }
        } else {
            args = slots.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.clone(), v.clone())).collect();
            if !args.contains_key("city") {
                if let Some(v) = args.get("city1").cloned() {
                    args.insert("city".into(), v);
                }
            }
            args.remove("city1");
        }
        let subtitle = subtitle(&cmd.id, slots, &args, lang);
        return (Action { dispatch: cmd.run.dispatch.clone(), args, ..Action::default() }, subtitle);
    }
    if !cmd.run.slash.is_empty() {
        return (
            Action::slash(spaces(&render_template(&cmd.run.slash, slots))),
            subtitle(&cmd.id, slots, &Args::new(), lang),
        );
    }
    (Action::default(), ui_label(lang, "command").into())
}
fn subtitle(id: &str, slots: &Args, args: &Args, lang: &str) -> String {
    let get = |key: &str| {
        slots
            .get(key)
            .filter(|s| !s.is_empty())
            .or_else(|| args.get(key).filter(|s| !s.is_empty()))
            .cloned()
            .unwrap_or_default()
    };
    if (id == "currency" || id == "crypto") && !get("from").is_empty() && !get("to").is_empty() {
        return format!(
            "{} {} → {}",
            if get("amount").is_empty() { "1".into() } else { get("amount") },
            get("from"),
            get("to")
        );
    }
    let mut parts = Vec::new();
    let city = if get("city").is_empty() { get("city1") } else { get("city") };
    if !city.is_empty() {
        parts.push(city);
    }
    for key in ["date", "duration", "host", "target", "domain", "port", "text"] {
        let v = get(key);
        if !v.is_empty() {
            parts.push(v);
        }
    }
    if parts.is_empty() {
        ui_label(lang, "command").into()
    } else {
        parts.join(", ")
    }
}
