use std::collections::HashSet;
use std::fs;
use std::path::Path;

#[derive(Debug)]
enum Kind {
    Word(String),
    Literal(String),
    Punct(u8),
}

#[derive(Debug)]
struct Token {
    kind: Kind,
    offset: usize,
}

// Tokenizing first prevents examples inside comments or strings becoming calls.
fn tokens(src: &str) -> Vec<Token> {
    let bytes = src.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i..].starts_with(b"/*") {
            i += 2;
            let mut depth = 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"/*") {
                    depth += 1;
                    i += 2;
                } else if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if bytes[i] == b'r' {
            let mut quote = i + 1;
            while bytes.get(quote) == Some(&b'#') {
                quote += 1;
            }
            if bytes.get(quote) == Some(&b'"') {
                let end_marker = format!("\"{}", "#".repeat(quote - i - 1));
                let content = quote + 1;
                if let Some(end) = src[content..].find(&end_marker) {
                    i = content + end + end_marker.len();
                    result.push(Token { kind: Kind::Literal(src[content..content + end].to_owned()), offset: start });
                    continue;
                }
            }
        }
        if bytes[i] == b'"' {
            i += 1;
            let mut value = String::new();
            while i < bytes.len() && bytes[i] != b'"' {
                let ch = src[i..].chars().next().unwrap();
                i += ch.len_utf8();
                if ch == '\\' && i < bytes.len() {
                    let escaped = src[i..].chars().next().unwrap();
                    i += escaped.len_utf8();
                    value.push(match escaped {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        other => other,
                    });
                } else {
                    value.push(ch);
                }
            }
            i = (i + 1).min(bytes.len());
            result.push(Token { kind: Kind::Literal(value), offset: start });
            continue;
        }
        // Skip character literals, while retaining lifetime identifiers.
        if bytes[i] == b'\'' {
            let mut end = i + 1;
            if bytes.get(end) == Some(&b'\\') {
                end += 1;
            }
            if let Some(ch) = src.get(end..).and_then(|s| s.chars().next()) {
                end += ch.len_utf8();
                if bytes.get(end) == Some(&b'\'') {
                    i = end + 1;
                    continue;
                }
            }
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            result.push(Token { kind: Kind::Word(src[start..i].to_owned()), offset: start });
        } else {
            let ch = src[i..].chars().next().unwrap();
            i += ch.len_utf8();
            result.push(Token { kind: Kind::Punct(bytes[start]), offset: start });
        }
    }
    result
}

fn keys(src: &str) -> Vec<(usize, String)> {
    let tokens = tokens(src);
    let mut found = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let Kind::Word(name) = &token.kind else {
            continue;
        };
        if !matches!(name.as_str(), "tr" | "tr_args" | "trn")
            || !matches!(tokens.get(index + 1).map(|t| &t.kind), Some(Kind::Punct(b'(')))
        {
            continue;
        }
        let mut arg = index + 2;
        if name == "trn" {
            let mut depth = 0;
            while let Some(token) = tokens.get(arg) {
                match token.kind {
                    Kind::Punct(b',') if depth == 0 => {
                        arg += 1;
                        break;
                    }
                    Kind::Punct(b')') if depth == 0 => break,
                    Kind::Punct(b'(' | b'[' | b'{') => depth += 1,
                    Kind::Punct(b')' | b']' | b'}') => depth -= 1,
                    _ => {}
                }
                arg += 1;
            }
        }
        if let Some(Token { kind: Kind::Literal(key), offset }) = tokens.get(arg) {
            let line = src[..*offset].bytes().filter(|b| *b == b'\n').count() + 1;
            found.push((line, key.clone()));
        }
    }
    found
}

fn scan(dir: &Path, translated: &HashSet<String>, missing: &mut Vec<String>) {
    let mut paths: Vec<_> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            let name = path.file_name().unwrap().to_string_lossy();
            // Integration test fixtures deliberately exercise untranslated keys.
            if !name.starts_with("target") && name != "tests" {
                scan(&path, translated, missing);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let src = fs::read_to_string(&path).unwrap();
            for (line, key) in keys(&src) {
                if !translated.contains(&key) {
                    missing.push(format!("{}:{line}: {key:?}", path.display()));
                }
            }
        }
    }
}

fn catalogue_key(key: &str) -> String {
    let mut chars = key.chars();
    let mut decoded = String::new();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => decoded.push('\n'),
                Some('t') => decoded.push('\t'),
                Some('\\') => decoded.push('\\'),
                Some(other) => {
                    decoded.push('\\');
                    decoded.push(other);
                }
                None => decoded.push('\\'),
            }
        } else {
            decoded.push(ch);
        }
    }
    decoded
}

#[test]
fn all_tr_keys_translated() {
    let catalogue = include_str!("../i18n/uk.txt");
    assert!(echo_core::i18n::validate(catalogue).is_empty());
    let translated = catalogue
        .lines()
        .filter_map(|line| {
            if line.trim_start().starts_with('#') {
                return None;
            }
            line.split_once('\t').map(|(key, _)| catalogue_key(key))
        })
        .collect();
    let mut missing = Vec::new();
    scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."), &translated, &mut missing);
    assert!(missing.is_empty(), "Missing Ukrainian translations:\n{}", missing.join("\n"));
}

#[test]
fn scanner_extracts_calls_and_ignores_examples() {
    assert_eq!(catalogue_key(r"line\n\t\\n"), "line\n\t\\n");
    let source = r####"
// tr("comment")
/* tr("comment") /* nested */ */
let example = "tr(\"inside a string\")";
let raw = r#"tr("inside raw string")"#;
let quote = '"';
tr ( "Say \"hello\"" );
tr_args("Hello, {name}", &[]);
trn(count(1, 2) + [1, 2][0], "{n} file", "{n} files");
trn({ let a = (1, 2); a.0 }, r#"raw key"#, "other");
"####;
    assert_eq!(
        keys(source),
        vec![(7, "Say \"hello\"".into()), (8, "Hello, {name}".into()), (9, "{n} file".into()), (10, "raw key".into()),]
    );
}
