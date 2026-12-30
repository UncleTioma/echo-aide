use super::types::WorkflowAlias;
use crate::catalog::slugify;
use crate::i18n::{language, Language};
use crate::slash::{Category, SlashCommand};

pub const MAX_ICON_DATA_URL_LEN: usize = 32 * 1024;

fn pick(lang: Language, en: &str, uk: &str) -> String {
    if lang == Language::Uk { uk } else { en }.to_string()
}

pub fn is_valid_alias(alias: &str) -> bool {
    !alias.is_empty() && alias.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

pub fn valid_workflow_icon(icon: &str) -> bool {
    if icon.is_empty() {
        return true;
    }
    if (1..=64).contains(&icon.len())
        && icon.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'-'))
    {
        return true;
    }
    if icon.len() > MAX_ICON_DATA_URL_LEN {
        return false;
    }
    let Some(body) = icon
        .strip_prefix("data:image/png;base64,")
        .or_else(|| icon.strip_prefix("data:image/jpeg;base64,"))
        .or_else(|| icon.strip_prefix("data:image/webp;base64,"))
    else {
        return false;
    };
    let core = body.strip_suffix("==").or_else(|| body.strip_suffix('=')).unwrap_or(body);
    !core.is_empty() && core.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

pub fn workflow_alias_taken(wf: &WorkflowAlias, existing: &[WorkflowAlias], reserved: &[SlashCommand]) -> bool {
    if existing.iter().any(|item| item.id != wf.id && item.alias.eq_ignore_ascii_case(&wf.alias)) {
        return true;
    }
    reserved.iter().any(|cmd| {
        matches!(cmd.category, Category::Widget | Category::Model | Category::Terminal)
            && cmd
                .name
                .trim()
                .trim_start_matches('/')
                .split_whitespace()
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case(&wf.alias))
    })
}

pub fn sanitize_alias_base(name: &str) -> String {
    let slug = slugify(name);
    let mut out = String::with_capacity(slug.len());
    let mut prev_dash = false;
    for ch in slug.chars() {
        if matches!(ch, 'a'..='z' | '0'..='9' | '_' | '-') {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

pub fn derive_workflow_alias(name: &str, mut taken: impl FnMut(&str) -> bool) -> String {
    let mut base = sanitize_alias_base(name);
    if base.is_empty() {
        base = "wf".to_string();
    }
    if !taken(&base) {
        return base;
    }
    let mut i = 2usize;
    loop {
        let candidate = format!("{base}-{i}");
        if !taken(&candidate) {
            return candidate;
        }
        i += 1;
    }
}

pub fn validate_workflow_alias(
    wf: &WorkflowAlias,
    existing: &[WorkflowAlias],
    reserved: &[SlashCommand],
) -> Result<(), String> {
    validate_workflow_alias_for_lang(wf, existing, reserved, language())
}

pub fn validate_workflow_alias_for_lang(
    wf: &WorkflowAlias,
    existing: &[WorkflowAlias],
    reserved: &[SlashCommand],
    lang: Language,
) -> Result<(), String> {
    if wf.name.trim().is_empty() {
        return Err(pick(lang, "Enter workflow name", "Вкажіть назву воркфлоу"));
    }
    if !is_valid_alias(&wf.alias) {
        return Err(pick(lang, "Invalid slash alias", "Некоректний слеш-аліас"));
    }
    if wf.steps.is_empty() {
        return Err(pick(lang, "Add at least one step", "Додайте хоча б один крок"));
    }
    if !valid_workflow_icon(&wf.icon) {
        return Err(pick(lang, "Invalid alias icon", "Некоректна картинка аліаса"));
    }
    if workflow_alias_taken(wf, existing, reserved) {
        return Err(pick(lang, "Slash alias is already taken", "Слеш-аліас уже зайнятий"));
    }
    Ok(())
}
