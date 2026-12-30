//! Markdown subset → DOCX / TXT (port of Go `docexport`).
//!
//! Supported: `#`..`###` headings, `-`/`*` bullets (written as "• "), pipe tables, fenced code,
//! `**bold**` and `*italic*` runs. Everything else is a plain paragraph.

use crate::civil::rfc3339;
use crate::zipio::ZipWriter;
use std::io::Write;

#[derive(Default)]
struct Block {
    style: String,
    text: String,
    cells: Option<Vec<String>>,
    code: bool,
}

fn heading_of(trim: &str) -> Option<(usize, &str)> {
    let hashes = trim.bytes().take_while(|&b| b == b'#').count();
    if !(1..=3).contains(&hashes) {
        return None;
    }
    let rest = &trim[hashes..];
    let body = rest.trim_start();
    // `\s+` is required between the hashes and the text.
    (body.len() < rest.len()).then_some((hashes, body))
}

fn is_separator_cell(c: &str) -> bool {
    let c = c.strip_prefix(':').unwrap_or(c);
    let c = c.strip_suffix(':').unwrap_or(c);
    !c.is_empty() && c.bytes().all(|b| b == b'-')
}

fn blocks(markdown: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut code = false;
    for line in markdown.replace("\r\n", "\n").split('\n') {
        let trim = line.trim();
        if trim.starts_with("```") {
            code = !code;
            continue;
        }
        if code {
            out.push(Block { text: line.to_owned(), code: true, ..Default::default() });
            continue;
        }
        if trim.is_empty() {
            continue;
        }
        let mut b = Block { text: trim.to_owned(), ..Default::default() };
        if let Some((level, body)) = heading_of(trim) {
            b.style = format!("Heading{level}");
            b.text = body.to_owned();
        } else if trim.starts_with('|') && trim.ends_with('|') {
            let cells: Vec<String> = trim.trim_matches('|').split('|').map(|c| c.trim().to_owned()).collect();
            if cells.iter().all(|c| is_separator_cell(c)) {
                continue;
            }
            b.cells = Some(cells);
        } else if trim.starts_with("- ") || trim.starts_with("* ") {
            b.text = format!("• {}", &trim[2..]);
        }
        out.push(b);
    }
    out
}

/// XML text escape; characters XML 1.0 cannot carry become U+FFFD.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}' => out.push(c),
            _ => out.push('\u{fffd}'),
        }
    }
    out
}

struct Run<'a> {
    text: &'a str,
    bold: bool,
    italic: bool,
}

/// Toggles bold on `**` and italic on `*`; no nesting rules, unbalanced markers stay toggled.
fn inline(mut text: &str) -> Vec<Run<'_>> {
    let mut runs = Vec::new();
    let (mut bold, mut italic) = (false, false);
    while !text.is_empty() {
        let Some(i) = text.find('*') else {
            runs.push(Run { text, bold, italic });
            break;
        };
        if i > 0 {
            runs.push(Run { text: &text[..i], bold, italic });
        }
        text = &text[i..];
        if let Some(rest) = text.strip_prefix("**") {
            bold = !bold;
            text = rest;
        } else {
            italic = !italic;
            text = &text[1..];
        }
    }
    runs
}

fn paragraph(b: &Block) -> String {
    let mut out = String::from("<w:p><w:pPr><w:pStyle w:val=\"");
    out.push_str(if b.style.is_empty() { "Normal" } else { &b.style });
    out.push_str("\"/></w:pPr>");
    let runs = if b.code { vec![Run { text: &b.text, bold: false, italic: false }] } else { inline(&b.text) };
    for r in runs {
        out.push_str("<w:r><w:rPr>");
        if r.bold {
            out.push_str("<w:b/>");
        }
        if r.italic {
            out.push_str("<w:i/>");
        }
        if b.code {
            out.push_str(r#"<w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/>"#);
        }
        out.push_str("</w:rPr><w:t xml:space=\"preserve\">");
        out.push_str(&escape(r.text));
        out.push_str("</w:t></w:r>");
    }
    out.push_str("</w:p>");
    out
}

fn document(markdown: &str) -> String {
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    let mut in_table = false;
    let mut width = 0usize;
    for b in blocks(markdown) {
        if let Some(cells) = &b.cells {
            if !in_table {
                out.push_str("<w:tbl><w:tblPr><w:tblBorders>");
                for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
                    out.push_str(&format!(r#"<w:{side} w:val="single" w:sz="4" w:color="808080"/>"#));
                }
                out.push_str("</w:tblBorders></w:tblPr><w:tblGrid>");
                in_table = true;
                width = cells.len();
                // The schema requires a grid; Word lays columns out itself.
                for _ in 0..width {
                    out.push_str(r#"<w:gridCol w:w="2400"/>"#);
                }
                out.push_str("</w:tblGrid>");
            }
            out.push_str("<w:tr>");
            // Pad short rows so every row has at least as many cells as the grid.
            for i in 0..cells.len().max(width) {
                let text = cells.get(i).cloned().unwrap_or_default();
                out.push_str("<w:tc>");
                out.push_str(&paragraph(&Block { text, ..Default::default() }));
                out.push_str("</w:tc>");
            }
            out.push_str("</w:tr>");
            continue;
        }
        if in_table {
            out.push_str("</w:tbl>");
            in_table = false;
        }
        out.push_str(&paragraph(&b));
    }
    if in_table {
        out.push_str("</w:tbl>");
    }
    // A table must be followed by a paragraph before sectPr for Word; harmless otherwise.
    out.push_str("<w:p/><w:sectPr/></w:body></w:document>");
    out
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
</Types>"#;

const RELATIONSHIPS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#;

const STYLE_RELATIONSHIP: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="24"/></w:rPr></w:style>
</w:styles>"#;

fn core(title: &str, created_unix: i64) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<dc:title>{}</dc:title><dcterms:created xsi:type="dcterms:W3CDTF">{}</dcterms:created>
</cp:coreProperties>"#,
        escape(title),
        rfc3339(created_unix)
    )
}

/// Writes a complete OOXML package. `created_unix` is the creation time (seconds since 1970).
pub fn write_docx<W: Write>(out: W, title: &str, markdown: &str, created_unix: i64) -> std::io::Result<W> {
    let mut z = ZipWriter::new(out);
    z.add("[Content_Types].xml", CONTENT_TYPES.as_bytes())?;
    z.add("_rels/.rels", RELATIONSHIPS.as_bytes())?;
    z.add("word/document.xml", document(markdown).as_bytes())?;
    z.add("word/_rels/document.xml.rels", STYLE_RELATIONSHIP.as_bytes())?;
    z.add("word/styles.xml", STYLES.as_bytes())?;
    z.add("docProps/core.xml", core(title, created_unix).as_bytes())?;
    z.finish()
}

/// DOCX bytes for the Markdown subset.
pub fn docx(title: &str, markdown: &str, created_unix: i64) -> Vec<u8> {
    write_docx(Vec::new(), title, markdown, created_unix).unwrap_or_default()
}

/// Plain text keeping bullets and table columns (tab-separated), formatting removed.
pub fn txt(markdown: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for b in blocks(markdown) {
        let text = match &b.cells {
            Some(c) => c.join("\t"),
            None => b.text.clone(),
        };
        out.push(if b.code { text } else { inline(&text).iter().map(|r| r.text).collect() });
    }
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zipio::ZipReader;
    use crate::{parse, Kind};

    const MD: &str = "# Розмова & <тест>\n\n**Я** [00:01:02] Український *текст* & < >\n\n## Підсумок\n- Домовились\n1. Завдання\n\n| Ім’я | Роль |\n| --- | --- |\n| Олена | Автор & < > |\n```go\nfmt.Println(\"**code**\")\n```";

    #[test]
    fn docx_round_trip_matches_go_test() {
        let bytes = docx("Звіт & < >", MD, 1_710_498_030);
        let mut z = ZipReader::new(&bytes).unwrap();
        for name in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/styles.xml",
            "docProps/core.xml",
            "word/_rels/document.xml.rels",
        ] {
            let part = z.read(name).unwrap().unwrap_or_else(|| panic!("missing {name}"));
            // Every part must be well-formed XML.
            crate::xml::scan(&part, |_| {}).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        let doc = parse("report.docx", &bytes, Kind::Docx).unwrap();
        for want in ["Розмова & <тест>", "Я [00:01:02] Український текст & < >", "Підсумок", "**code**"]
        {
            assert!(doc.text.contains(want), "missing {want:?} in {}", doc.text);
        }
        assert_eq!(doc.title, "Звіт & < >");
        assert_eq!(doc.tables.len(), 1);
        assert_eq!(doc.tables[0].rows[0][1], "Автор & < >");
        assert!(doc.text.contains("# Розмова"));
        assert!(doc.text.contains("## Підсумок"));
    }

    #[test]
    fn txt_matches_go_test() {
        let got = txt("# Назва\n**Я**: *текст*\n- пункт\n1. крок\n| A | B |\n| --- | --- |\n| в | г |");
        assert_eq!(got, "Назва\nЯ: текст\n• пункт\n1. крок\nA\tB\nв\tг\n");
    }

    #[test]
    fn bold_and_italic_runs() {
        let b = docx("t", "plain **bold** and *it*", 0);
        let mut z = ZipReader::new(&b).unwrap();
        let xml = String::from_utf8(z.read("word/document.xml").unwrap().unwrap()).unwrap();
        assert!(xml.contains("<w:b/></w:rPr><w:t xml:space=\"preserve\">bold"));
        assert!(xml.contains("<w:i/></w:rPr><w:t xml:space=\"preserve\">it"));
    }

    #[test]
    fn core_has_utc_date_and_escaped_title() {
        let b = docx("a<b", "x", 1_710_498_030);
        let mut z = ZipReader::new(&b).unwrap();
        let core = String::from_utf8(z.read("docProps/core.xml").unwrap().unwrap()).unwrap();
        assert!(core.contains("2024-03-15T10:20:30Z"));
        assert!(core.contains("a&lt;b"));
    }

    #[test]
    fn control_characters_cannot_break_xml() {
        let b = docx("t\u{1}", "bad \u{0}\u{8} text \u{b}", 0);
        let mut z = ZipReader::new(&b).unwrap();
        let part = z.read("word/document.xml").unwrap().unwrap();
        crate::xml::scan(&part, |_| {}).unwrap();
    }

    #[test]
    fn ragged_table_rows_are_padded() {
        let b = docx("t", "| a | b | c |\n| 1 |", 0);
        let doc = parse("x.docx", &b, Kind::Docx).unwrap();
        assert_eq!(doc.tables[0].rows[0].len(), 3);
    }

    #[test]
    fn heading_needs_space() {
        assert!(heading_of("#nospace").is_none());
        assert!(heading_of("#### four").is_none());
        assert_eq!(heading_of("### x"), Some((3, "x")));
    }
}
