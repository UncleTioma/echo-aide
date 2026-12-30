use super::{commands::site_target, *};
pub(crate) fn query_escape(q: &str) -> String {
    let mut out = String::new();
    for b in q.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
pub(crate) fn resolve_url(p: &Parsed) -> Option<Candidate> {
    let target = site_target(&p.raw_rest, p.verb == "open");
    if target.is_empty() {
        return None;
    }
    let lower = target.to_lowercase();
    let (scheme, body) = if lower.starts_with("https://") {
        ("https://", &target[8..])
    } else if lower.starts_with("http://") {
        ("http://", &target[7..])
    } else {
        ("https://", target)
    };
    let (authority, path) = body.split_once('/').map(|(a, p)| (a, Some(p))).unwrap_or((body, None));
    if path.is_some_and(|p| p.chars().any(|c| c.is_whitespace() || "<>\"'".contains(c))) {
        return None;
    }
    let (host, port) = authority.split_once(':').map(|(h, p)| (h, Some(p))).unwrap_or((authority, None));
    if port.is_some_and(|s| s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let labels: Vec<_> = host.split('.').collect();
    if labels.len() < 2
        || !labels.iter().all(|s| {
            !s.is_empty()
                && !s.starts_with('-')
                && !s.ends_with('-')
                && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    let suffix = labels.last()?.to_lowercase();
    if suffix.len() < 2 || !suffix.bytes().all(|c| c.is_ascii_lowercase()) {
        return None;
    }
    if "pdf py go js ts jsx tsx md txt json yaml yml xml csv exe dll bat cmd ps1 sh doc docx xls xlsx ppt pptx png jpg jpeg gif svg webp zip rar gz tar 7z log ini".split_whitespace().any(|s|s==suffix) {return None;}
    let body = body.trim_end_matches(['.', ',', ';', '!', '?', ')', ']', '}']);
    let body = escape_url_body(body)?;
    let resolved = format!("{scheme}{body}");
    Some(Candidate::new(&resolved, Kind::Url, host, &resolved, 95, Action::slash(format!("/browser {resolved}"))))
}

// Go URL.String escapes non-ASCII path/fragment bytes while preserving RawQuery.
fn escape_url_body(body: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut query = false;
    let mut fragment = false;
    let mut bytes = body.bytes().peekable();
    while let Some(byte) = bytes.next() {
        if byte.is_ascii_control() {
            return None;
        }
        if byte == b'#' && !fragment {
            fragment = true;
            out.push(b'#');
            continue;
        }
        if byte == b'?' && !fragment {
            query = true;
            out.push(b'?');
            continue;
        }
        if query && !fragment {
            out.push(byte);
            continue;
        }
        if byte == b'%' {
            let a = bytes.next()?;
            let b = bytes.next()?;
            if !a.is_ascii_hexdigit() || !b.is_ascii_hexdigit() {
                return None;
            }
            out.push(b'%');
            out.push(a);
            out.push(b);
            continue;
        }
        if byte.is_ascii_alphanumeric()
            || b"-_.~$&+,/:;=@!()*[]".contains(&byte)
            || (fragment && (byte == b'?' || byte == b'#'))
        {
            out.push(byte);
        } else {
            out.extend_from_slice(format!("%{byte:02X}").as_bytes());
        }
    }
    // Raw query bytes were copied without escaping, including UTF-8.
    String::from_utf8(out).ok()
}
