//! Changes one member of a JSON object as text, so everything else in somebody else's file stays
//! as it was: order, spaces, numbers. The text must be a valid JSON object already.

use std::ops::Range;

struct Member {
    key: String,
    /// The whitespace before the key.
    lead: Range<usize>,
    value: Range<usize>,
}

fn skip_space(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(|c| c.is_ascii_whitespace()) {
        i += 1;
    }
    i
}

/// Past the string that starts at `i`.
fn skip_string(b: &[u8], mut i: usize) -> usize {
    i += 1;
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    (i + 1).min(b.len())
}

/// Past the value that starts at `i`.
fn skip_value(b: &[u8], mut i: usize) -> usize {
    let mut depth = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i = skip_string(b, i);
                if depth == 0 {
                    return i;
                }
                continue;
            }
            b'{' | b'[' => depth += 1,
            b'}' | b']' if depth == 0 => return i,
            b'}' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            b',' if depth == 0 => return i,
            c if depth == 0 && c.is_ascii_whitespace() => return i,
            _ => {}
        }
        i += 1;
    }
    i
}

/// The members and the place right after `{`.
fn members(text: &str) -> (Vec<Member>, usize) {
    let b = text.as_bytes();
    let open = text.find('{').map_or(0, |i| i + 1);
    let mut out = Vec::new();
    let mut i = open;
    loop {
        let start = skip_space(b, i);
        if b.get(start) != Some(&b'"') {
            return (out, open);
        }
        let end = skip_string(b, start);
        let from = skip_space(b, skip_space(b, end) + 1);
        let to = skip_value(b, from);
        let key = serde_json::from_str(&text[start..end]).unwrap_or_default();
        out.push(Member { key, lead: i..start, value: from..to });
        i = skip_space(b, to);
        if b.get(i) != Some(&b',') {
            return (out, open);
        }
        i += 1;
    }
}

/// The text of `key`'s value. Of two such keys the last one counts, as for every JSON reader.
pub fn get<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    members(text).0.into_iter().rfind(|m| m.key == key).map(|m| &text[m.value])
}

/// Replaces the value of `key`, or adds it at the end.
pub fn set(text: &str, key: &str, value: &str) -> String {
    let (all, open) = members(text);
    if let Some(m) = all.iter().rfind(|m| m.key == key) {
        return format!("{}{value}{}", &text[..m.value.start], &text[m.value.end..]);
    }
    let name = serde_json::Value::from(key);
    match all.last() {
        Some(last) => {
            let at = last.value.end;
            let lead = &text[last.lead.clone()];
            format!("{},{lead}{name}: {value}{}", &text[..at], &text[at..])
        }
        None => {
            let rest = text[open..].trim_start();
            format!("{}\n  {name}: {value}\n{rest}", &text[..open])
        }
    }
}

pub fn remove(text: &str, key: &str) -> String {
    let (all, open) = members(text);
    let Some(i) = all.iter().rposition(|m| m.key == key) else { return text.into() };
    let cut = match (i.checked_sub(1), all.get(i + 1)) {
        (Some(before), _) => all[before].value.end..all[i].value.end,
        (None, Some(next)) => all[i].lead.end..next.lead.end,
        (None, None) => open..skip_space(text.as_bytes(), all[i].value.end),
    };
    format!("{}{}", &text[..cut.start], &text[cut.end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_is_added_and_removed_without_a_trace() {
        for text in [
            "{}",
            "{\"a\":1}",
            "{\r\n\t\"b\": [1, {\"x\": \"}\\\"\"}],\r\n\t\"a\": 1.50\r\n}\r\n",
            "{\n  \"env\": {\"s\": 1},\n  \"z\": null\n}\n",
        ] {
            let with = set(text, "s", "{\"k\": 2}");
            assert_eq!(get(&with, "s"), Some("{\"k\": 2}"));
            assert!(serde_json::from_str::<serde_json::Value>(&with).is_ok(), "{with}");
            assert_eq!(remove(&with, "s"), text);
        }
    }

    #[test]
    fn a_value_is_replaced_in_place() {
        let text = "{ \"a\": 1, \"s\" : \"old, }\", \"b\": 2 }";
        assert_eq!(get(text, "s"), Some("\"old, }\""));
        assert_eq!(set(text, "s", "true"), "{ \"a\": 1, \"s\" : true, \"b\": 2 }");
        assert_eq!(remove(text, "s"), "{ \"a\": 1, \"b\": 2 }");
        assert_eq!(remove("{ \"s\": 1, \"b\": 2 }", "s"), "{ \"b\": 2 }");
        assert_eq!(remove(text, "none"), text);
        assert_eq!(get("{\"s\":1,\"s\":2}", "s"), Some("2"));
    }
}
