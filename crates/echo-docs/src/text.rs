//! TXT / MD / CSV.

use crate::encoding::decode_text;
use crate::types::{push_capped, Document, Table, MAX_TEXT_BYTES};

/// Tables above this many rows are cut (the text keeps going until `MAX_TEXT_BYTES`).
pub(crate) const MAX_TABLE_ROWS: usize = 100_000;
/// Each field costs a `String`, so a file of bare commas must not allocate millions of them.
const MAX_FIELDS: usize = 2_000_000;

pub(crate) fn parse_text(data: &[u8], doc: &mut Document) {
    let decoded = decode_text(data);
    let trimmed = decoded.trim();
    if trimmed.len() > MAX_TEXT_BYTES {
        let mut cut = MAX_TEXT_BYTES;
        while !trimmed.is_char_boundary(cut) {
            cut -= 1;
        }
        doc.text = trimmed[..cut].to_owned();
        doc.warnings.push("text truncated: document is too large".into());
    } else {
        doc.text = trimmed.to_owned();
    }
}

/// Delimiter guess for the first line: Ukrainian Excel writes `;`.
fn sniff_delimiter(text: &str) -> char {
    let first = text.lines().next().unwrap_or("");
    let mut counts = [0usize; 3]; // , ; \t
    let mut quoted = false;
    for c in first.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => counts[0] += 1,
            ';' if !quoted => counts[1] += 1,
            '\t' if !quoted => counts[2] += 1,
            _ => {}
        }
    }
    if counts[1] > counts[0] && counts[1] >= counts[2] {
        ';'
    } else if counts[2] > counts[0] {
        '\t'
    } else {
        ','
    }
}

/// Lenient RFC 4180 reader: quotes, doubled quotes, CRLF, blank lines skipped, ragged rows allowed.
pub fn parse_csv_records(text: &str) -> Vec<Vec<String>> {
    let delim = sniff_delimiter(text);
    let mut records = Vec::new();
    let mut rec: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut started = false;
    let mut fields = 0usize;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => {
                in_quotes = true;
                started = true;
            }
            c if c == delim => {
                fields += 1;
                if fields >= MAX_FIELDS {
                    break;
                }
                rec.push(std::mem::take(&mut field));
                started = true;
            }
            '\r' => {}
            '\n' => {
                if started || !rec.is_empty() {
                    fields += 1;
                    rec.push(std::mem::take(&mut field));
                    records.push(std::mem::take(&mut rec));
                }
                started = false;
            }
            c => {
                field.push(c);
                started = true;
            }
        }
    }
    if started || !rec.is_empty() {
        rec.push(field);
        records.push(rec);
    }
    records
}

pub(crate) fn parse_csv(data: &[u8], doc: &mut Document) {
    let decoded = decode_text(data);
    let records = parse_csv_records(&decoded);
    if records.is_empty() {
        return;
    }
    if records.iter().map(Vec::len).sum::<usize>() >= MAX_FIELDS {
        doc.warnings.push("text truncated: document is too large".into());
    }
    let mut text = String::new();
    for rec in &records {
        if !push_capped(&mut text, &rec.join("\t"), &mut doc.warnings)
            || !push_capped(&mut text, "\n", &mut doc.warnings)
        {
            break;
        }
    }
    doc.text = text.trim().to_owned();
    let mut it = records.into_iter();
    let headers = it.next().unwrap_or_default();
    let mut rows: Vec<Vec<String>> = it.take(MAX_TABLE_ROWS + 1).collect();
    if rows.len() > MAX_TABLE_ROWS {
        rows.truncate(MAX_TABLE_ROWS);
        doc.warnings.push(format!("table truncated to {MAX_TABLE_ROWS} rows"));
    }
    doc.tables.push(Table { sheet_name: String::new(), headers, rows });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_and_blank_lines() {
        let r = parse_csv_records("a,b\r\n\r\n\"x, y\",\"he said \"\"hi\"\"\"\n1,2,3");
        assert_eq!(r.len(), 3);
        assert_eq!(r[1], vec!["x, y", "he said \"hi\""]);
        assert_eq!(r[2].len(), 3);
    }

    #[test]
    fn semicolon_delimiter_and_multiline_field() {
        let r = parse_csv_records("Ім'я;Вік\n\"Олена\nК\";30\n");
        assert_eq!(r[0], vec!["Ім'я", "Вік"]);
        assert_eq!(r[1], vec!["Олена\nК", "30"]);
    }

    #[test]
    fn field_count_is_capped() {
        let r = parse_csv_records(&",".repeat(MAX_FIELDS + 10));
        assert!(r.iter().map(Vec::len).sum::<usize>() <= MAX_FIELDS);
    }

    #[test]
    fn trailing_empty_field_kept() {
        assert_eq!(parse_csv_records("a,b,\n"), vec![vec!["a", "b", ""]]);
    }
}
