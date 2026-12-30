use super::{
    slots::{known_slot, match_slot_at},
    Args,
};
#[derive(Debug, Clone)]
enum Token {
    Literal(Vec<Vec<String>>),
    Slot(String, bool),
}
#[derive(Debug, Clone)]
pub struct CompiledPattern {
    pub raw: String,
    tokens: Vec<Token>,
}
pub fn compile_pattern(src: &str) -> std::result::Result<CompiledPattern, String> {
    if src.trim().is_empty() {
        return Err("empty pattern".into());
    }
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut delim = None;
    for ch in src.trim().chars() {
        match ch {
            '(' | '{' => {
                if delim.is_some() {
                    return Err("nested delimiter".into());
                }
                delim = Some(ch);
                cur.push(ch);
            }
            ')' | '}' => {
                if delim != Some(if ch == ')' { '(' } else { '{' }) {
                    return Err("unmatched delimiter".into());
                }
                delim = None;
                cur.push(ch);
            }
            ' ' | '\t' => {
                if delim.is_none() {
                    if !cur.is_empty() {
                        parts.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(' ');
                }
            }
            _ => cur.push(ch),
        }
    }
    if delim.is_some() {
        return Err("unclosed delimiter".into());
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    let mut tokens = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if part.starts_with('{') && part.ends_with('}') {
            let inner = part[1..part.len() - 1].trim();
            let optional = inner.ends_with('?');
            let name = inner.strip_suffix('?').unwrap_or(inner);
            if !known_slot(name) {
                return Err(format!("unknown slot {name}"));
            }
            if name == "text" && i + 1 != parts.len() {
                return Err("slot {text} must be last".into());
            }
            tokens.push(Token::Slot(name.into(), optional));
        } else if part.starts_with('(') && part.ends_with(')') {
            let alts: Vec<Vec<String>> = part[1..part.len() - 1]
                .split('|')
                .map(|s| s.to_lowercase().split_whitespace().map(str::to_owned).collect())
                .collect();
            if alts.iter().any(Vec::is_empty) {
                return Err("empty alternative".into());
            }
            tokens.push(Token::Literal(alts));
        } else {
            if part.contains(['(', ')', '{', '}', '|']) {
                return Err("malformed token".into());
            }
            tokens.push(Token::Literal(vec![vec![part.to_lowercase()]]));
        }
    }
    Ok(CompiledPattern { raw: src.into(), tokens })
}
impl CompiledPattern {
    pub fn has_slot(&self, name: &str) -> bool {
        self.tokens.iter().any(|t| matches!(t,Token::Slot(n,_) if n==name))
    }
    pub fn match_text(&self, raw: &str) -> Option<Args> {
        let tokens: Vec<_> = raw.split_whitespace().map(str::to_owned).collect();
        self.match_tokens(&tokens)
    }
    pub(crate) fn match_tokens(&self, raw: &[String]) -> Option<Args> {
        let lower: Vec<_> = raw.iter().map(|s| s.to_lowercase()).collect();
        self.match_from(0, 0, raw, &lower, Args::new())
    }
    fn match_from(&self, pi: usize, ti: usize, raw: &[String], lower: &[String], args: Args) -> Option<Args> {
        if pi == self.tokens.len() {
            return (ti == lower.len()).then_some(args);
        }
        match &self.tokens[pi] {
            Token::Literal(alts) => {
                for alt in alts {
                    if ti + alt.len() <= lower.len()
                        && alt.iter().enumerate().all(|(i, w)| lower[ti + i].trim_matches(',') == w)
                    {
                        if let Some(a) = self.match_from(pi + 1, ti + alt.len(), raw, lower, args.clone()) {
                            return Some(a);
                        }
                    }
                }
            }
            Token::Slot(name, optional) => {
                for (consumed, value) in match_slot_at(name, raw, lower, ti) {
                    let mut next = args.clone();
                    next.insert(name.clone(), value);
                    if let Some(a) = self.match_from(pi + 1, ti + consumed, raw, lower, next) {
                        return Some(a);
                    }
                }
                if *optional {
                    return self.match_from(pi + 1, ti, raw, lower, args);
                }
            }
        }
        None
    }
}
pub fn extract_placeholder_slots(tmpl: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = tmpl;
    while let Some(start) = rest.find('{') {
        rest = &rest[start + 1..];
        if let Some(end) = rest.find('}') {
            let name = &rest[..end];
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                out.push(name.into());
            }
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
    out
}
pub(crate) fn render_template(tmpl: &str, args: &Args) -> String {
    let mut out = tmpl.to_owned();
    for key in extract_placeholder_slots(tmpl) {
        out = out.replace(&format!("{{{key}}}"), args.get(&key).map(String::as_str).unwrap_or(""));
    }
    out
}
