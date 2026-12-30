//! Web and mail addresses inside a copied text.

use std::ops::Range;

/// Nothing longer is an address somebody wants to open.
const MAX: usize = 8192;
const SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

fn starts(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// What no address contains: spaces, quotes, and the invisible signs that turn text around.
fn ends_address(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '<' | '>' | '"' | '`' | '\\' | '^' | '«' | '»' | '“' | '”' | '„')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Where an address stops; `|` belongs to it only after `?` or `#`, so tables still split.
fn address_end(text: &str) -> usize {
    let mut query = false;
    for (i, c) in text.char_indices() {
        if matches!(c, '?' | '#') {
            query = true;
        } else if ends_address(c) || (c == '|' && !query) {
            return i;
        }
    }
    text.len()
}

/// Leaves out the punctuation of the sentence around the address.
fn trimmed(address: &str) -> &str {
    let count = |c: char| address.matches(c).count();
    let mut left = [('(', ')'), ('[', ']'), ('{', '}')].map(|(open, close)| (close, count(open), count(close)));
    let mut out = address;
    while let Some(last) = out.chars().next_back() {
        let bracket = left.iter_mut().find(|(close, ..)| *close == last);
        let drop = match bracket {
            Some((_, open, close)) if *close > *open => {
                *close -= 1;
                true
            }
            Some(_) => false,
            None => {
                matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '|' | '\'' | '’' | '‘' | '…' | '。' | '，' | '、')
            }
        };
        if !drop {
            break;
        }
        out = &out[..out.len() - last.len_utf8()];
    }
    out
}

/// The host a web address begins with, after the scheme.
fn host(rest: &str) -> &str {
    &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())]
}

/// Where the address at the start of `text` ends, and where to go on when it is none after all.
fn web_or_mailto(text: &str) -> Option<Result<usize, usize>> {
    let www = starts(text, "www.");
    let scheme = SCHEMES.iter().find(|s| starts(text, s)).map(|s| s.len());
    if !www && scheme.is_none() {
        return None;
    }
    let end = address_end(text);
    let address = trimmed(&text[..end]);
    let rest = address.get(scheme.unwrap_or(4)..).unwrap_or_default();
    let named = rest.starts_with(|c: char| c.is_alphanumeric() || c == '[');
    let whole = match () {
        () if www => host(rest).contains('.'),
        () if starts(text, "mailto:") => rest.contains('@'),
        () => true,
    };
    Some(if named && whole && address.len() <= MAX { Ok(address.len()) } else { Err(end) })
}

/// A plain mail address around the `@` at `at`; `from` is where the last link ended.
fn mail(text: &str, from: usize, at: usize) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let name = |b: &u8| b.is_ascii_alphanumeric() || b"._%+-".contains(b);
    let start = at - bytes[from..at].iter().rev().take_while(|b| name(b)).count();
    let long = bytes[at + 1..].iter().take_while(|b| b.is_ascii_alphanumeric() || b".-".contains(b)).count();
    let domain = text[at + 1..at + 1 + long].trim_end_matches(['.', '-']);
    let end = at + 1 + domain.len();
    let zone = domain.rsplit_once('.').filter(|(name, _)| !name.is_empty()).map_or("", |(_, zone)| zone);
    let real = start < at && bytes[start] != b'.' && zone.len() >= 2 && zone.bytes().all(|b| b.is_ascii_alphabetic());
    // Not a part of something longer: `ftp://me@host.com`, `git@host.com:folder`, `имя@host.com`.
    let before = text[..start].chars().next_back();
    let after = &text[end..];
    let joined = before.is_some_and(|c| c == '/' || c == '@' || c.is_alphanumeric())
        || after.starts_with(|c: char| c == '@' || c == '/' || c.is_alphanumeric())
        || after.strip_prefix(':').is_some_and(|r| r.starts_with(|c: char| c.is_alphanumeric()));
    (real && !joined).then_some(start..end)
}

/// The addresses in `text`, in order. One pass: long texts are searched once, not on every frame.
pub fn find(text: &str) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let (mut i, mut last) = (0, 0);
    let bytes = text.as_bytes();
    while i < bytes.len() {
        let found = match bytes[i] {
            b'h' | b'H' | b'w' | b'W' | b'm' | b'M' => {
                let inside = text[last..i].chars().next_back().is_some_and(char::is_alphanumeric);
                match web_or_mailto(&text[i..]).filter(|_| !inside) {
                    Some(Ok(n)) => Some(i..i + n),
                    Some(Err(skip)) => {
                        i += skip;
                        continue;
                    }
                    None => None,
                }
            }
            b'@' => mail(text, last, i),
            _ => None,
        };
        match found {
            Some(link) => {
                (i, last) = (link.end, link.end);
                out.push(link);
            }
            None => i += 1,
        }
    }
    out
}

/// What to open for a link found here: always a web or a mail address.
pub fn target(link: &str) -> String {
    match () {
        () if openable(link) => link.to_string(),
        () if starts(link, "www.") => format!("https://{link}"),
        () => format!("mailto:{link}"),
    }
}

/// Files, scripts and the addresses of other programs are never opened from a text.
pub fn openable(address: &str) -> bool {
    SCHEMES.iter().any(|s| starts(address, s)) && address_end(address) == address.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(text: &str) -> Vec<&str> {
        find(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn finds_whole_addresses_and_leaves_the_sentence_out() {
        let shop = "https://shop.example.com/tsyfrovyi-ostsylohraf-example-abc1234x-hd?AB123456-78=&srsltid=Ab1Cd2Ef3Gh4Jk5Lm6Np7Qr8St9UVw1Xy2Za3Bc4De5Fg6Hj7Kl8Mn9Pq1R";
        assert_eq!(links(&format!("Цифровий осцилограф  1 82526 82526\r\n{shop}")), [shop]);
        for (text, link) in [
            ("See https://a.com/x.", "https://a.com/x"),
            ("(https://a.com/x), then", "https://a.com/x"),
            ("(see https://uk.wikipedia.org/wiki/Ехо_(міфологія)).", "https://uk.wikipedia.org/wiki/Ехо_(міфологія)"),
            ("https://a.com/x_", "https://a.com/x_"),
            ("[link](https://a.com/a[1])", "https://a.com/a[1]"),
            ("Дивись «https://приклад.укр/шлях?а=б»!", "https://приклад.укр/шлях?а=б"),
            ("HTTP://A.COM", "HTTP://A.COM"),
            ("<a href=\"http://localhost:3000/\">", "http://localhost:3000/"),
            ("www.example.com/a, ok", "www.example.com/a"),
            ("Пишіть:mailto:me@a.com?subject=x.", "mailto:me@a.com?subject=x"),
            ("Mail first.last+tag@mail.example.org.", "first.last+tag@mail.example.org"),
            ("e-mail:me@a.com", "me@a.com"),
            ("https://medium.com/@me/a", "https://medium.com/@me/a"),
            ("https://a.com/😀/b\u{202e}moc.live", "https://a.com/😀/b"),
            (
                "https://www.example.com/a.html?utm_campaign=1-[x]-[%D0%9C]&utm_content=cid|23400416115&gad_source=1&gclid=Cj-W_B",
                "https://www.example.com/a.html?utm_campaign=1-[x]-[%D0%9C]&utm_content=cid|23400416115&gad_source=1&gclid=Cj-W_B",
            ),
            ("https://a.com|text", "https://a.com"),
            ("https://a.com/x#a|b", "https://a.com/x#a|b"),
            ("https://a.com/x?a=1|", "https://a.com/x?a=1"),
        ] {
            assert_eq!(links(text), [link], "{text}");
        }
        assert_eq!(links("https://a.com http://b.com\nme@c.com"), ["https://a.com", "http://b.com", "me@c.com"]);
    }

    #[test]
    fn nothing_else_is_a_link() {
        for text in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-settings:about ftp://a.com ftp://me@a.com",
            "C:\\Users\\me\\www",
            "https:// and http://, www. www.local mailto:",
            "xhttps://a.com",
            "git@github.com:me/repo.git",
            "a@b, @me, me@localhost, 5@6.7",
            "",
        ] {
            assert!(links(text).is_empty(), "{text}: {:?}", links(text));
        }
    }

    #[test]
    fn an_endless_line_is_read_once() {
        let start = std::time::Instant::now();
        for piece in ["www.", "https://", "www.a/", "a@", "(", "https://a.com/)"] {
            let _ = find(&piece.repeat(1_000_000 / piece.len()));
        }
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn only_web_and_mail_are_opened() {
        assert_eq!(target("www.a.com"), "https://www.a.com");
        assert_eq!(target("me@a.com"), "mailto:me@a.com");
        assert_eq!(target("HTTPS://a.com/ї"), "HTTPS://a.com/ї");
        assert!(openable(
            "https://www.example.com/a.html?utm_campaign=1-[x]-[%D0%9C]&utm_content=cid|23400416115&gad_source=1&gclid=Cj-W_B"
        ));
        for bad in [
            "file:///c:/x.exe",
            "javascript:alert(1)",
            "calc.exe",
            "ms-settings:",
            "https://a.com\" --flag",
            "https://a.com/a b",
            "https://a.com/a\x00",
            "https://a.com/\u{202e}b",
            "https://a.com|text",
            "",
        ] {
            assert!(!openable(bad), "{bad}");
        }
        let text = "www.a.com me@b.com http://c.com mailto:x@y.z";
        let found = find(text);
        assert!(found.len() == 4 && found.into_iter().all(|r| openable(&target(&text[r]))));
    }
}
