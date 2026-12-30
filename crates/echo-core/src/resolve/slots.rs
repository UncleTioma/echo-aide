use super::lang::{is_date_word, lookup};
pub(crate) fn known_slot(s: &str) -> bool {
    matches!(s, "city" | "city1" | "date" | "duration" | "number" | "host" | "port" | "text")
}
fn city_word(s: &str) -> bool {
    !s.is_empty()
        && !is_date_word(s)
        && ![
            "на",
            "у",
            "в",
            "до",
            "для",
            "з",
            "із",
            "і",
            "й",
            "та",
            "чи",
            "або",
            "про",
            "без",
            "під",
            "над",
            "при",
            "через",
            "як",
            "що",
            "де",
            "тіла",
        ]
        .contains(&s)
        && s.chars().any(char::is_alphabetic)
        && s.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '-')
}
fn city(s: &str) -> String {
    let s = s.trim();
    for (suffix, repl) in [
        ("цях", "ці"),
        ("зьку", "зьк"),
        ("ові", "ів"),
        ("єві", "їв"),
        ("іві", "ів"),
        ("ській", "ськ"),
        ("аві", "ава"),
        ("еві", "ів"),
        ("сах", "си"),
        ("зах", "зи"),
        ("тах", "ти"),
        ("нах", "ни"),
        ("лах", "ли"),
        ("рах", "ри"),
        ("дах", "ди"),
        ("кам", "ки"),
        ("ках", "ки"),
        ("ях", "я"),
        ("ах", "и"),
        ("ні", "на"),
        ("сі", "са"),
        ("ві", "ва"),
        ("рі", "ро"),
        ("ці", "ця"),
        ("зі", "за"),
    ] {
        if s.len() > suffix.len() {
            if let Some(head) = s.strip_suffix(suffix) {
                return format!("{head}{repl}");
            }
        }
    }
    s.into()
}
pub(crate) fn match_slot_at(name: &str, raw: &[String], lower: &[String], start: usize) -> Vec<(usize, String)> {
    if start >= lower.len() {
        return vec![];
    }
    let tok = lower[start].trim_matches(',');
    let mut out = Vec::new();
    match name {
        "city" => {
            for k in 1..=3.min(lower.len() - start) {
                if !city_word(lower[start + k - 1].trim_matches(',')) {
                    break;
                }
                out.push((
                    k,
                    city(&raw[start..start + k].iter().map(|s| s.trim_matches(',')).collect::<Vec<_>>().join(" ")),
                ));
            }
        }
        "city1" => {
            if city_word(tok) {
                if [
                    "нью",
                    "івано",
                    "кам'янець",
                    "біла",
                    "кривий",
                    "нова",
                    "старий",
                    "великий",
                    "малий",
                    "санкт",
                    "лос",
                    "сан",
                    "ріо",
                    "буенос",
                    "тель",
                ]
                .contains(&tok)
                    && start + 1 < lower.len()
                    && city_word(lower[start + 1].trim_matches(','))
                {
                    out.push((
                        2,
                        city(&format!("{} {}", raw[start].trim_matches(','), raw[start + 1].trim_matches(','))),
                    ));
                }
                out.push((1, city(raw[start].trim_matches(','))));
            }
        }
        "date" => {
            if is_date_word(tok) {
                out.push((1, tok.into()));
            }
        }
        "duration" => {
            for k in (1..=4.min(lower.len() - start)).rev() {
                if let Some(v) = parse_duration_tokens(&lower[start..start + k]) {
                    out.push((k, v));
                }
            }
        }
        "number" => {
            if let Some(v) = number(tok) {
                out.push((1, v));
            }
        }
        "host" => {
            if valid_host(tok) {
                out.push((1, tok.into()));
            }
        }
        "port" => {
            if tok.bytes().all(|c| c.is_ascii_digit()) {
                if let Ok(n) = tok.parse::<u16>() {
                    if n > 0 {
                        out.push((1, n.to_string()));
                    }
                }
            }
        }
        "text" => {
            let v = raw[start..].join(" ");
            if !v.trim().is_empty() {
                out.push((raw.len() - start, v.trim().into()));
            }
        }
        _ => {}
    }
    out
}
pub(crate) fn number(tok: &str) -> Option<String> {
    let parts: Vec<_> = tok.split(['.', ',']).collect();
    if !parts.is_empty()
        && parts.len() <= 2
        && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
    {
        return Some(tok.replace(',', "."));
    }
    lookup("numbers", tok).map(str::to_owned)
}
pub fn parse_duration_tokens<S: AsRef<str>>(tokens: &[S]) -> Option<String> {
    if tokens.is_empty() {
        return None;
    }
    let clean: Vec<_> = tokens.iter().map(|s| s.as_ref().trim_matches(',')).collect();
    if clean.len() == 1 && clean[0].contains(':') {
        let (h, m) = clean[0].split_once(':')?;
        if !(1..=2).contains(&h.len()) || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit()) {
            return None;
        }
        let h = h.parse::<u32>().ok()?;
        let m = m.parse::<u32>().ok()?;
        if h > 99 || m >= 60 || h + m == 0 {
            return None;
        }
        return Some(format!(
            "{}{}",
            if h > 0 { format!("{h}h") } else { String::new() },
            if m > 0 { format!("{m}m") } else { String::new() }
        ));
    }
    let mut out = String::new();
    let mut i = 0;
    while i < clean.len() {
        let tok = clean[i];
        if tok == "півгодини" || tok == "півхвилини" {
            out.push_str(if tok == "півгодини" { "30m" } else { "30s" });
            i += 1;
            continue;
        }
        if ["пів", "півтори", "півтора"].contains(&tok) {
            let unit = lookup("DurationUnits", clean.get(i + 1)?)?;
            let val = if tok == "пів" { 30 } else { 90 };
            out.push_str(&format!(
                "{val}{}",
                match unit {
                    "h" => "m",
                    "m" => "s",
                    _ => return None,
                }
            ));
            i += 2;
            continue;
        }
        let split = tok.find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').unwrap_or(tok.len());
        let (num, unit, used) = if split > 0 && split < tok.len() {
            (number(&tok[..split])?, lookup("DurationUnits", &tok[split..])?, 1)
        } else {
            (number(tok)?, lookup("DurationUnits", clean.get(i + 1)?)?, 2)
        };
        if num.parse::<f64>().ok()? <= 0.0 {
            return None;
        }
        out.push_str(&num);
        out.push_str(unit);
        i += used;
    }
    Some(out)
}
pub fn is_valid_host(tok: &str) -> bool {
    valid_host(&tok.trim().to_lowercase())
}
fn valid_host(tok: &str) -> bool {
    if tok.parse::<std::net::Ipv4Addr>().is_ok() && tok.matches('.').count() == 3 {
        return true;
    }
    if tok.is_empty() {
        return false;
    }
    if tok.contains('.') && tok.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return false;
    }
    let labels: Vec<_> = tok.split('.').collect();
    labels.iter().all(|s| {
        !s.is_empty()
            && !s.starts_with('-')
            && !s.ends_with('-')
            && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && !s.contains("--")
    }) && labels.last().is_some_and(|s| s.bytes().any(|c| c.is_ascii_lowercase()))
}
