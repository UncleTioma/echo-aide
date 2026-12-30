//! Finds `$…$`, `$$…$$`, `\(…\)` and `\[…\]` in markdown source, skipping code.
//! Done before the markdown parser, which would eat `\(` as an escape and read `= b` or `- c`
//! lines of a display formula as headings and lists.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// Byte range including the delimiters.
    pub start: usize,
    pub end: usize,
    /// The formula without delimiters and quote markers.
    pub tex: String,
    pub display: bool,
}

pub fn scan(src: &str) -> Vec<Span> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut fence: Option<(u8, usize)> = None;
    let mut line_start = true;
    while i < b.len() {
        if line_start {
            line_start = false;
            let line_end = find_byte(b, i, b'\n').unwrap_or(b.len());
            let body = strip_markers(&src[i..line_end]);
            let marker = body.bytes().next().filter(|c| matches!(c, b'`' | b'~'));
            let run = marker.map_or(0, |m| body.bytes().take_while(|&c| c == m).count());
            match fence {
                Some((m, n)) => {
                    if marker == Some(m) && run >= n && body[run..].trim().is_empty() {
                        fence = None;
                    }
                    i = line_end;
                    continue;
                }
                None if run >= 3 && !(marker == Some(b'`') && body[run..].contains('`')) => {
                    fence = marker.map(|m| (m, run));
                    i = line_end;
                    continue;
                }
                None => {}
            }
        }
        match b[i] {
            b'\n' => {
                line_start = true;
                i += 1;
            }
            b'`' => {
                let run = b[i..].iter().take_while(|&&c| c == b'`').count();
                i = closing_backticks(src, i + run, run).unwrap_or(i + run);
            }
            // A link destination is not prose.
            b']' if b.get(i + 1) == Some(&b'(') => {
                let end = b[i..].iter().position(|&c| c == b')' || c == b'\n');
                i += end.unwrap_or(1).max(1);
            }
            b'\\' => {
                let delim = match b.get(i + 1) {
                    Some(b'(') => Some((")", false)),
                    Some(b'[') => Some(("]", true)),
                    _ => None,
                };
                let found = delim.and_then(|(c, display)| {
                    let close = find_close(src, i + 2, &format!("\\{c}"))?;
                    Some(Span { start: i, end: close + 2, tex: clean(src, i, i + 2, close), display })
                });
                match found {
                    Some(s) if !s.tex.is_empty() => {
                        i = s.end;
                        out.push(s);
                    }
                    _ => i += 1 + src[i + 1..].chars().next().map_or(0, char::len_utf8),
                }
            }
            b'$' => {
                let display = b.get(i + 1) == Some(&b'$');
                let found = if display {
                    find_close(src, i + 2, "$$").map(|close| Span {
                        start: i,
                        end: close + 2,
                        tex: clean(src, i, i + 2, close),
                        display,
                    })
                } else {
                    inline_close(src, i + 1).map(|close| Span {
                        start: i,
                        end: close + 1,
                        tex: clean(src, i, i + 1, close),
                        display,
                    })
                };
                match found {
                    Some(s) if !s.tex.is_empty() => {
                        i = s.end;
                        out.push(s);
                    }
                    _ => i += if display { 2 } else { 1 },
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn find_byte(b: &[u8], from: usize, c: u8) -> Option<usize> {
    b[from..].iter().position(|&x| x == c).map(|p| p + from)
}

/// Indentation and quote markers before a fence.
fn strip_markers(line: &str) -> &str {
    line.trim_start_matches([' ', '\t', '>'])
}

fn closing_backticks(src: &str, from: usize, run: usize) -> Option<usize> {
    let b = src.as_bytes();
    let mut i = from;
    while i < b.len() {
        if b[i] == b'`' {
            let n = b[i..].iter().take_while(|&&c| c == b'`').count();
            if n == run {
                return Some(i + n);
            }
            i += n;
        } else if b[i] == b'\n' && blank_after(src, i) {
            return None;
        } else {
            i += 1;
        }
    }
    None
}

fn blank_after(src: &str, newline: usize) -> bool {
    let rest = &src[newline + 1..];
    let line = rest.split('\n').next().unwrap_or("");
    rest.contains('\n') && strip_markers(line).trim().is_empty()
}

/// Position of `close`, within the same paragraph.
fn find_close(src: &str, from: usize, close: &str) -> Option<usize> {
    let b = src.as_bytes();
    let mut i = from;
    while i < b.len() {
        if b[i..].starts_with(close.as_bytes()) {
            return Some(i);
        }
        match b[i] {
            b'\\' => i += 2,
            b'\n' if blank_after(src, i) => return None,
            b'`' => return None,
            _ => i += 1,
        }
    }
    None
}

/// Pandoc's rule keeps prices out: no space inside the dollars. Stricter after the closing one (no letter
/// either), so `$HOME/$USER` stays text.
fn inline_close(src: &str, from: usize) -> Option<usize> {
    let b = src.as_bytes();
    if b.get(from).is_none_or(|c| c.is_ascii_whitespace()) {
        return None;
    }
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'\n' | b'`' => return None,
            b'$' => {
                let tight = !b[i - 1].is_ascii_whitespace();
                return (tight && !b.get(i + 1).is_some_and(u8::is_ascii_alphanumeric)).then_some(i);
            }
            _ => i += 1,
        }
    }
    None
}

/// The formula text; continuation lines of a quoted formula lose their `>` markers.
fn clean(src: &str, span_start: usize, from: usize, to: usize) -> String {
    let line = src[..span_start].rfind('\n').map_or(0, |p| p + 1);
    let quoted = src[line..span_start].trim_start().starts_with('>');
    let mut out = String::new();
    for (n, part) in src[from..to].split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        out.push_str(if n > 0 && quoted { strip_markers(part) } else { part });
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(src: &str) -> Vec<(String, bool)> {
        scan(src).into_iter().map(|s| (s.tex, s.display)).collect()
    }

    #[test]
    fn finds_all_four_delimiters() {
        assert_eq!(
            found(r"a $x$ b \(y\) c $$z$$ d \[w\]"),
            [("x".into(), false), ("y".into(), false), ("z".into(), true), ("w".into(), true)]
        );
        assert_eq!(found("$$\na\n= b\n$$"), [("a\n= b".into(), true)]);
        assert_eq!(found("> \\[\n> a + b\n> \\]"), [("a + b".into(), true)]);
    }

    #[test]
    fn ignores_prices_code_escapes_and_unclosed() {
        for src in [
            "costs $5 and $10 today",
            "`$x$` and ``\\(y\\)``",
            "```sh\necho $HOME $PATH\n```",
            "  ~~~\n$$x$$\n  ~~~",
            r"\$x\$",
            "$$ not closed",
            "$$a\n\nb$$",
            "$ spaced $",
            "set $HOME/$USER first",
            "[link](a) \\[ not math",
        ] {
            assert!(scan(src).is_empty(), "{src:?}: {:?}", scan(src));
        }
    }
}
