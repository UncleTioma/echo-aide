//! Fonts: code → text (ToUnicode CMap, then simple encodings) and glyph widths.

use super::obj::{Dict, Lexer, Obj, Pdf};
use std::collections::HashMap;

const MAX_MAPPINGS: usize = 100_000;

#[derive(Default)]
pub(crate) struct CMap {
    chars: HashMap<u32, String>,
    /// `(lo, hi, first destination)` in UTF-16 units.
    ranges: Vec<(u32, u32, Vec<u16>)>,
}

fn be_code(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |acc, &x| (acc << 8) | u32::from(x))
}

fn utf16_units(b: &[u8]) -> Vec<u16> {
    if b.len() == 1 {
        return vec![u16::from(b[0])];
    }
    b.as_chunks::<2>().0.iter().take(16).map(|&c| u16::from_be_bytes(c)).collect()
}

impl CMap {
    pub(crate) fn parse(data: &[u8]) -> CMap {
        let mut map = CMap::default();
        let mut lx = Lexer::new(data, 0);
        let mut mode = 0u8; // 1 = bfchar, 2 = bfrange
        let mut args: Vec<Obj> = Vec::new();
        while let Some(o) = lx.object(0) {
            if let Obj::Op(op) = &o {
                mode = match op.as_str() {
                    "beginbfchar" => 1,
                    "beginbfrange" => 2,
                    _ => 0,
                };
                args.clear();
                continue;
            }
            if mode == 0 {
                continue;
            }
            args.push(o);
            if mode == 1 && args.len() == 2 {
                if let (Obj::Str(src), Obj::Str(dst)) = (&args[0], &args[1]) {
                    if map.chars.len() < MAX_MAPPINGS {
                        map.chars.insert(be_code(src), String::from_utf16_lossy(&utf16_units(dst)));
                    }
                }
                args.clear();
            } else if mode == 2 && args.len() == 3 {
                if let (Obj::Str(lo), Obj::Str(hi)) = (&args[0], &args[1]) {
                    let (lo, hi) = (be_code(lo), be_code(hi));
                    match &args[2] {
                        Obj::Str(dst) if map.ranges.len() < MAX_MAPPINGS && hi >= lo => {
                            map.ranges.push((lo, hi, utf16_units(dst)));
                        }
                        Obj::Arr(a) => {
                            for (i, d) in a.iter().enumerate().take(65_536) {
                                if let Obj::Str(d) = d {
                                    if map.chars.len() < MAX_MAPPINGS {
                                        map.chars.insert(
                                            lo.saturating_add(i as u32),
                                            String::from_utf16_lossy(&utf16_units(d)),
                                        );
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                args.clear();
            }
        }
        // Binary search needs them ordered by start.
        map.ranges.sort_by_key(|r| r.0);
        map
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.chars.is_empty() && self.ranges.is_empty()
    }

    pub(crate) fn get(&self, code: u32, out: &mut String) -> bool {
        if let Some(s) = self.chars.get(&code) {
            out.push_str(s);
            return true;
        }
        let k = self.ranges.partition_point(|r| r.0 <= code);
        let Some((lo, hi, dst)) = k.checked_sub(1).map(|i| &self.ranges[i]) else {
            return false;
        };
        if code > *hi {
            return false;
        }
        let mut units = dst.clone();
        if let Some(last) = units.last_mut() {
            *last = last.wrapping_add((code - lo) as u16);
        }
        out.push_str(&String::from_utf16_lossy(&units));
        true
    }
}

/// cp1252 0x80..0x9F.
const WIN_HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’',
    '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

fn win_ansi(code: u8) -> char {
    match code {
        0x80..=0x9F => WIN_HIGH[usize::from(code - 0x80)],
        _ => char::from(code),
    }
}

const GLYPHS: &[(&str, char)] = &[
    ("space", ' '),
    ("exclam", '!'),
    ("quotedbl", '"'),
    ("numbersign", '#'),
    ("dollar", '$'),
    ("percent", '%'),
    ("ampersand", '&'),
    ("quotesingle", '\''),
    ("parenleft", '('),
    ("parenright", ')'),
    ("asterisk", '*'),
    ("plus", '+'),
    ("comma", ','),
    ("hyphen", '-'),
    ("minus", '−'),
    ("period", '.'),
    ("slash", '/'),
    ("zero", '0'),
    ("one", '1'),
    ("two", '2'),
    ("three", '3'),
    ("four", '4'),
    ("five", '5'),
    ("six", '6'),
    ("seven", '7'),
    ("eight", '8'),
    ("nine", '9'),
    ("colon", ':'),
    ("semicolon", ';'),
    ("less", '<'),
    ("equal", '='),
    ("greater", '>'),
    ("question", '?'),
    ("at", '@'),
    ("bracketleft", '['),
    ("backslash", '\\'),
    ("bracketright", ']'),
    ("underscore", '_'),
    ("braceleft", '{'),
    ("bar", '|'),
    ("braceright", '}'),
    ("bullet", '•'),
    ("endash", '–'),
    ("emdash", '—'),
    ("quoteleft", '‘'),
    ("quoteright", '’'),
    ("quotedblleft", '“'),
    ("quotedblright", '”'),
    ("guillemotleft", '«'),
    ("guillemotright", '»'),
    ("ellipsis", '…'),
    ("fi", 'ﬁ'),
    ("fl", 'ﬂ'),
];

/// Adobe's Cyrillic `afiiNNNNN` names.
fn afii(n: u32) -> Option<char> {
    let c = match n {
        // Ё/ё sit between Е and Ж in this numbering, unlike in Unicode.
        10017..=10022 => 0x410 + (n - 10017),
        10023 => 0x401,
        10024..=10049 => 0x416 + (n - 10024),
        10065..=10070 => 0x430 + (n - 10065),
        10071 => 0x451,
        10072..=10097 => 0x436 + (n - 10072),
        10050 => 0x490,
        10098 => 0x491,
        10053 => 0x404,
        10101 => 0x454,
        10055 => 0x406,
        10103 => 0x456,
        10056 => 0x407,
        10104 => 0x457,
        61352 => 0x2116,
        _ => return None,
    };
    char::from_u32(c)
}

fn glyph_char(name: &str) -> Option<char> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(c);
    }
    if let Some(&(_, c)) = GLYPHS.iter().find(|g| g.0 == name) {
        return Some(c);
    }
    if let Some(n) = name.strip_prefix("afii") {
        return afii(n.parse().ok()?);
    }
    let hex = name
        .strip_prefix("uni")
        .filter(|h| h.len() == 4)
        .or_else(|| name.strip_prefix('u').filter(|h| (4..=6).contains(&h.len())))?;
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

#[derive(Default)]
pub(crate) struct Font {
    /// Composite (Type0) fonts use two-byte codes.
    two_byte: bool,
    to_unicode: Option<CMap>,
    differences: HashMap<u8, char>,
    widths: HashMap<u32, f64>,
    default_width: f64,
}

impl Font {
    /// Used when the content refers to a font the page does not define.
    pub(crate) fn fallback() -> Font {
        Font { default_width: 500.0, ..Default::default() }
    }

    /// True when its codes cannot be turned into text at all.
    pub(crate) fn unreadable(&self) -> bool {
        self.two_byte && self.to_unicode.is_none()
    }

    pub(crate) fn two_byte(&self) -> bool {
        self.two_byte
    }

    pub(crate) fn load(pdf: &Pdf<'_>, dict: &Dict) -> Font {
        let mut font = Font::fallback();
        let tu = pdf.key(dict, "ToUnicode");
        if let Some(data) = pdf.stream_data(&tu) {
            let map = CMap::parse(&data);
            if !map.is_empty() {
                font.to_unicode = Some(map);
            }
        }
        if pdf.key(dict, "Subtype").name() == Some("Type0") {
            font.two_byte = true;
            font.load_cid_widths(pdf, dict);
        } else {
            font.load_simple(pdf, dict);
        }
        font
    }

    fn load_simple(&mut self, pdf: &Pdf<'_>, dict: &Dict) {
        let first = pdf.key(dict, "FirstChar").num().unwrap_or(0.0).max(0.0) as u32;
        if let Obj::Arr(w) = &*pdf.key(dict, "Widths") {
            for (i, v) in w.iter().take(256).enumerate() {
                if let Some(v) = pdf.resolve_num(v) {
                    self.widths.insert(first.saturating_add(i as u32), v);
                }
            }
        }
        if let Some(desc) = pdf.key(dict, "FontDescriptor").dict() {
            if let Some(w) = pdf.key(desc, "MissingWidth").num().filter(|w| *w > 0.0) {
                self.default_width = w;
            }
        }
        if let Some(enc) = pdf.key(dict, "Encoding").dict() {
            if let Obj::Arr(diff) = &*pdf.key(enc, "Differences") {
                let mut code = 0u32;
                for item in diff.iter().take(2048) {
                    match item {
                        Obj::Num(n) => code = n.max(0.0) as u32,
                        Obj::Name(name) => {
                            if let (Ok(b), Some(c)) = (u8::try_from(code), glyph_char(name)) {
                                self.differences.insert(b, c);
                            }
                            code = code.saturating_add(1);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn load_cid_widths(&mut self, pdf: &Pdf<'_>, dict: &Dict) {
        self.default_width = 1000.0;
        let desc = pdf.key(dict, "DescendantFonts");
        let Obj::Arr(a) = &*desc else { return };
        let Some(cid) = a.first().map(|o| pdf.resolve(o)) else {
            return;
        };
        let Some(cid) = cid.dict() else { return };
        if let Some(dw) = pdf.key(cid, "DW").num() {
            self.default_width = dw;
        }
        let w = pdf.key(cid, "W");
        let Obj::Arr(w) = &*w else { return };
        let mut i = 0;
        while i + 1 < w.len() && self.widths.len() < MAX_MAPPINGS {
            let Some(first) = pdf.resolve_num(&w[i]) else {
                break;
            };
            let first = first.max(0.0) as u32;
            match &*pdf.resolve(&w[i + 1]) {
                Obj::Arr(list) => {
                    for (k, v) in list.iter().take(65_536).enumerate() {
                        if let Some(v) = pdf.resolve_num(v) {
                            self.widths.insert(first.saturating_add(k as u32), v);
                        }
                    }
                    i += 2;
                }
                last => {
                    let (Some(last), Some(v)) = (last.num(), w.get(i + 2).and_then(|v| pdf.resolve_num(v))) else {
                        break;
                    };
                    let last = (last.max(0.0) as u32).min(first.saturating_add(65_535));
                    for c in first..=last {
                        self.widths.insert(c, v);
                    }
                    i += 3;
                }
            }
        }
    }

    pub(crate) fn width(&self, code: u32) -> f64 {
        self.widths.get(&code).copied().unwrap_or(self.default_width)
    }

    /// Appends the text of `code`.
    pub(crate) fn text(&self, code: u32, out: &mut String) {
        if let Some(map) = &self.to_unicode {
            if map.get(code, out) {
                return;
            }
        }
        if self.two_byte {
            return;
        }
        let b = code as u8;
        out.push(self.differences.get(&b).copied().unwrap_or_else(|| win_ansi(b)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmap_chars_ranges_and_arrays() {
        let m = CMap::parse(
            b"2 beginbfchar <0001> <041F> <0002> <00660069> endbfchar\n\
              2 beginbfrange <0010> <0012> <0430> <0020> <0021> [<0041> <0042>] endbfrange",
        );
        let text = |c| {
            let mut s = String::new();
            m.get(c, &mut s);
            s
        };
        assert_eq!(text(1), "П");
        assert_eq!(text(2), "fi");
        assert_eq!(text(0x11), "б");
        assert_eq!(text(0x21), "B");
        assert_eq!(text(0x99), "");
    }

    #[test]
    fn glyph_names() {
        assert_eq!(glyph_char("afii10017"), Some('А'));
        assert_eq!(glyph_char("afii10097"), Some('я'));
        assert_eq!(glyph_char("afii10023"), Some('Ё'));
        assert_eq!(glyph_char("uni0456"), Some('і'));
        assert_eq!(glyph_char("comma"), Some(','));
        assert_eq!(glyph_char("g123"), None);
    }
}
