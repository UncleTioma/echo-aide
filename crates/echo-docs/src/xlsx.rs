//! XLSX: sheets as rows of strings (shared and inline strings, numbers, booleans, dates).

use crate::civil::civil_from_days;
use crate::types::{push_capped, DocError, Document, Section, SectionKind, Table, MAX_TEXT_BYTES};
use crate::xml::{attr, local, scan, Ev};
use crate::zipio::ZipReader;
use std::collections::HashMap;

const MAX_SHEET_ROWS: usize = 200_000;
const MAX_COLS: usize = 16_384;
const MAX_CELLS: usize = 2_000_000;
const MAX_SHARED_STRINGS: usize = 2_000_000;

/// What a workbook may still allocate: one shared string can be referenced by millions of cells,
/// and a single far-right cell widens its whole row.
struct Budget {
    cells: usize,
    bytes: usize,
}

// ---------- number formats ----------

fn builtin_format(id: u32) -> Option<&'static str> {
    Some(match id {
        14 => "mm-dd-yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        27..=36 | 50..=58 => "mm-dd-yy",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        _ => return None,
    })
}

/// True when a number-format code shows a date or a time.
fn is_date_code(code: &str) -> bool {
    let up = code.to_uppercase().replace("AM/PM", "").replace("A/P", "");
    let mut chars = up.chars();
    let mut found = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                for q in chars.by_ref() {
                    if q == '"' {
                        break;
                    }
                }
            }
            '[' => {
                let mut inner = String::new();
                for q in chars.by_ref() {
                    if q == ']' {
                        break;
                    }
                    inner.push(q);
                }
                if matches!(inner.as_str(), "H" | "HH" | "M" | "MM" | "S" | "SS") {
                    found = true;
                }
            }
            '\\' | '_' | '*' => {
                chars.next();
            }
            'D' | 'M' | 'Y' | 'H' | 'S' => found = true,
            _ => {}
        }
    }
    found
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"];

/// Formats an Excel serial date with a (first section of a) number-format code.
fn format_serial(serial: f64, code: &str) -> Option<String> {
    if !serial.is_finite() || !(0.0..2_958_466.0).contains(&serial) {
        return None;
    }
    let mut days = serial.floor() as i64;
    let mut secs = ((serial - serial.floor()) * 86_400.0).round() as i64;
    if secs >= 86_400 {
        secs -= 86_400;
        days += 1;
    }
    // Excel counts 1900-02-29 which never existed: before March 1900 the base is one day later.
    let unix_days = days - if days >= 61 { 25_569 } else { 25_568 };
    let (y, m, d) = civil_from_days(unix_days);
    let weekday = unix_days.rem_euclid(7) as usize;
    let (hh, mi, ss) = (secs / 3600, secs % 3600 / 60, secs % 60);

    let code = code.split(';').next().unwrap_or(code);
    let ampm = {
        let u = code.to_uppercase();
        u.contains("AM/PM") || u.contains("A/P")
    };
    let chars: Vec<char> = code.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut last_was_hour = false;
    while i < chars.len() {
        let c = chars[i];
        let lc = c.to_ascii_lowercase();
        let run = chars[i..].iter().take_while(|x| x.to_ascii_lowercase() == lc).count();
        match lc {
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    out.push(chars[i]);
                    i += 1;
                }
                i += 1;
                continue;
            }
            '\\' => {
                if let Some(&n) = chars.get(i + 1) {
                    out.push(n);
                }
                i += 2;
                continue;
            }
            '_' => {
                out.push(' ');
                i += 2;
                continue;
            }
            '*' => {
                i += 2;
                continue;
            }
            '[' => {
                let end = chars[i..].iter().position(|&x| x == ']').map_or(chars.len(), |p| i + p);
                let inner: String = chars[i + 1..end.min(chars.len())].iter().collect();
                match inner.to_lowercase().as_str() {
                    "h" | "hh" => {
                        out.push_str(&format!("{}", days * 24 + hh));
                        last_was_hour = true;
                    }
                    "m" | "mm" => out.push_str(&format!("{}", (days * 24 + hh) * 60 + mi)),
                    "s" | "ss" => out.push_str(&format!("{}", ((days * 24 + hh) * 60 + mi) * 60 + ss)),
                    _ => {}
                }
                i = end + 1;
                continue;
            }
            'y' => {
                if run >= 3 {
                    out.push_str(&format!("{y:04}"));
                } else {
                    out.push_str(&format!("{:02}", y.rem_euclid(100)));
                }
            }
            'd' => match run {
                1 => out.push_str(&d.to_string()),
                2 => out.push_str(&format!("{d:02}")),
                3 => out.push_str(&WEEKDAYS[weekday][..3]),
                _ => out.push_str(WEEKDAYS[weekday]),
            },
            'm' => {
                // Minutes right after hours or right before seconds; months otherwise.
                let mut j = i + run;
                while j < chars.len() && matches!(chars[j], ':' | '.' | ' ') {
                    j += 1;
                }
                let before_s = chars.get(j).is_some_and(|x| x.eq_ignore_ascii_case(&'s'));
                if last_was_hour || before_s {
                    out.push_str(&if run >= 2 { format!("{mi:02}") } else { mi.to_string() });
                } else {
                    let name = MONTHS[(m as usize - 1) % 12];
                    match run {
                        1 => out.push_str(&m.to_string()),
                        2 => out.push_str(&format!("{m:02}")),
                        3 => out.push_str(&name[..3]),
                        _ => out.push_str(name),
                    }
                }
            }
            'h' => {
                let h = if ampm { (hh + 11) % 12 + 1 } else { hh };
                out.push_str(&if run >= 2 { format!("{h:02}") } else { h.to_string() });
                last_was_hour = true;
                i += run;
                continue;
            }
            's' => out.push_str(&if run >= 2 { format!("{ss:02}") } else { ss.to_string() }),
            'a' if chars[i..].iter().collect::<String>().to_uppercase().starts_with("AM/PM") => {
                out.push_str(if hh < 12 { "AM" } else { "PM" });
                i += 5;
                continue;
            }
            'a' if chars[i..].iter().collect::<String>().to_uppercase().starts_with("A/P") => {
                out.push_str(if hh < 12 { "A" } else { "P" });
                i += 3;
                continue;
            }
            _ => {
                out.push(c);
                i += 1;
                continue;
            }
        }
        last_was_hour = false;
        i += run;
    }
    Some(out)
}

// ---------- workbook parts ----------

fn read_shared_strings(zip: &mut ZipReader<'_>, warnings: &mut Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    let data = match zip.read("xl/sharedStrings.xml") {
        Ok(Some(d)) => d,
        Ok(None) => return out,
        Err(e) => {
            warnings.push(format!("shared strings skipped: {e}"));
            return out;
        }
    };
    let (mut cur, mut in_t, mut in_ph) = (String::new(), false, false);
    let r = scan(&data, |ev| match ev {
        Ev::Start(e) => match local(e).as_str() {
            "si" => cur.clear(),
            "t" => in_t = true,
            "rPh" => in_ph = true,
            _ => {}
        },
        Ev::Text(t) if in_t && !in_ph => cur.push_str(t),
        Ev::End(n) => match n {
            "t" => in_t = false,
            "rPh" => in_ph = false,
            "si" if out.len() < MAX_SHARED_STRINGS => out.push(std::mem::take(&mut cur)),
            _ => {}
        },
        _ => {}
    });
    if r.is_err() {
        warnings.push("xl/sharedStrings.xml is malformed; some strings are missing".into());
    }
    out
}

/// Per cell-style index: the date format code, or `None` for plain numbers.
fn read_date_styles(zip: &mut ZipReader<'_>) -> Vec<Option<String>> {
    let Ok(Some(data)) = zip.read("xl/styles.xml") else {
        return Vec::new();
    };
    let mut custom: HashMap<u32, String> = HashMap::new();
    let mut xfs: Vec<u32> = Vec::new();
    let mut in_cell_xfs = false;
    let _ = scan(&data, |ev| match ev {
        Ev::Start(e) => match local(e).as_str() {
            "numFmt" => {
                if let (Some(id), Some(code)) =
                    (attr(e, "numFmtId").and_then(|v| v.parse().ok()), attr(e, "formatCode"))
                {
                    custom.insert(id, code);
                }
            }
            "cellXfs" => in_cell_xfs = true,
            "xf" if in_cell_xfs && xfs.len() < 100_000 => {
                xfs.push(attr(e, "numFmtId").and_then(|v| v.parse().ok()).unwrap_or(0));
            }
            _ => {}
        },
        Ev::End("cellXfs") => in_cell_xfs = false,
        _ => {}
    });
    xfs.iter()
        .map(|id| {
            let code = custom.get(id).map(String::as_str).or_else(|| builtin_format(*id))?;
            is_date_code(code).then(|| code.to_owned())
        })
        .collect()
}

/// Sheet names with part paths, in workbook order.
fn sheet_list(zip: &mut ZipReader<'_>, warnings: &mut Vec<String>) -> Vec<(String, String)> {
    let mut sheets: Vec<(String, String)> = Vec::new(); // (name, rId)
    if let Ok(Some(wb)) = zip.read("xl/workbook.xml") {
        let r = scan(&wb, |ev| {
            if let Ev::Start(e) = ev {
                if local(e) == "sheet" {
                    if let (Some(name), Some(rid)) = (attr(e, "name"), attr(e, "id")) {
                        sheets.push((name, rid));
                    }
                }
            }
        });
        if r.is_err() {
            warnings.push("xl/workbook.xml is malformed".into());
        }
    }
    let mut rels: HashMap<String, String> = HashMap::new();
    if let Ok(Some(data)) = zip.read("xl/_rels/workbook.xml.rels") {
        let _ = scan(&data, |ev| {
            if let Ev::Start(e) = ev {
                if local(e) == "Relationship" {
                    if let (Some(id), Some(t)) = (attr(e, "Id"), attr(e, "Target")) {
                        rels.insert(id, t);
                    }
                }
            }
        });
    }
    let mut out = Vec::new();
    for (name, rid) in sheets {
        let Some(t) = rels.get(&rid) else { continue };
        let path = match t.strip_prefix('/') {
            Some(abs) => abs.to_owned(),
            None => normalize(&format!("xl/{t}")),
        };
        out.push((name, path));
    }
    if out.is_empty() {
        // No usable workbook.xml: fall back to the worksheet parts in numeric order.
        let mut found: Vec<(usize, String)> = zip
            .names()
            .filter_map(|n| {
                let k = n.strip_prefix("xl/worksheets/sheet")?.strip_suffix(".xml")?;
                Some((k.parse().ok()?, n.to_owned()))
            })
            .collect();
        found.sort();
        out = found.into_iter().map(|(k, p)| (format!("Sheet{k}"), p)).collect();
    }
    out
}

fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(p),
        }
    }
    parts.join("/")
}

/// `C12` → (row 12, col 3), 1-based.
fn parse_ref(r: &str) -> Option<(usize, usize)> {
    let split = r.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = r.split_at(split);
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    let mut col = 0usize;
    for b in letters.bytes() {
        if !b.is_ascii_alphabetic() {
            return None;
        }
        col = col * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1;
    }
    Some((digits.parse().ok()?, col))
}

struct Cell {
    col: usize,
    t: String,
    style: usize,
    v: String,
    inline: String,
}

fn cell_value(c: &Cell, shared: &[String], date_styles: &[Option<String>]) -> String {
    match c.t.as_str() {
        "s" => c.v.trim().parse::<usize>().ok().and_then(|i| shared.get(i).cloned()).unwrap_or_default(),
        "inlineStr" => c.inline.clone(),
        "b" => if c.v.trim() == "1" { "TRUE" } else { "FALSE" }.into(),
        "str" | "e" | "d" => c.v.clone(),
        _ => {
            let raw = c.v.trim();
            if let (Some(Some(code)), Ok(n)) = (date_styles.get(c.style), raw.parse::<f64>()) {
                if let Some(s) = format_serial(n, code) {
                    return s;
                }
            }
            raw.to_owned()
        }
    }
}

fn parse_sheet(
    data: &[u8],
    shared: &[String],
    date_styles: &[Option<String>],
    left: &mut Budget,
    warnings: &mut Vec<String>,
    name: &str,
) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row_idx = 0usize;
    let mut row_cells: Vec<(usize, String)> = Vec::new();
    let mut last_col = 0usize;
    let mut cell: Option<Cell> = None;
    let (mut in_v, mut in_is, mut in_t, mut in_ph) = (false, false, false, false);
    let mut skipped_rows = false;
    let mut over_budget = false;

    let r = scan(data, |ev| match ev {
        Ev::Start(e) => match local(e).as_str() {
            "row" => {
                row_idx = attr(e, "r").and_then(|v| v.parse().ok()).unwrap_or(row_idx + 1);
                row_cells.clear();
                last_col = 0;
            }
            "c" => {
                let col = attr(e, "r").and_then(|r| parse_ref(&r)).map_or(last_col + 1, |(_, col)| col);
                last_col = col;
                cell = Some(Cell {
                    col,
                    t: attr(e, "t").unwrap_or_default(),
                    style: attr(e, "s").and_then(|v| v.parse().ok()).unwrap_or(0),
                    v: String::new(),
                    inline: String::new(),
                });
            }
            "v" => in_v = true,
            "is" => in_is = true,
            "t" if in_is => in_t = true,
            "rPh" => in_ph = true,
            _ => {}
        },
        Ev::Text(t) => {
            if let Some(c) = cell.as_mut() {
                if in_v {
                    c.v.push_str(t);
                } else if in_t && !in_ph {
                    c.inline.push_str(t);
                }
            }
        }
        Ev::End(n) => match n {
            "v" => in_v = false,
            "is" => in_is = false,
            "t" => in_t = false,
            "rPh" => in_ph = false,
            "c" => {
                if let Some(c) = cell.take() {
                    let value = cell_value(&c, shared, date_styles);
                    if !value.is_empty() && (1..=MAX_COLS).contains(&c.col) {
                        if value.len() <= left.bytes && row_cells.len() < MAX_COLS {
                            left.bytes -= value.len();
                            row_cells.push((c.col, value));
                        } else {
                            over_budget = true;
                        }
                    }
                }
            }
            "row" => {
                if row_cells.is_empty() {
                    return;
                }
                if row_idx == 0 || row_idx > MAX_SHEET_ROWS {
                    skipped_rows = true;
                    return;
                }
                if rows.len() < row_idx {
                    rows.resize(row_idx, Vec::new());
                }
                let width = row_cells.iter().map(|c| c.0).max().unwrap_or(0);
                if width > left.cells {
                    over_budget = true;
                    return;
                }
                left.cells -= width;
                let mut out = vec![String::new(); width];
                for (col, v) in row_cells.drain(..) {
                    out[col - 1] = v;
                }
                rows[row_idx - 1] = out;
            }
            _ => {}
        },
    });
    if r.is_err() {
        warnings.push(format!("sheet {name} is malformed, rows may be missing"));
    }
    if skipped_rows {
        warnings.push(format!("sheet {name}: rows beyond {MAX_SHEET_ROWS} were skipped"));
    }
    if over_budget {
        warnings.push("workbook is too large: remaining cells were skipped".into());
    }
    rows
}

pub(crate) fn parse_xlsx(zip: &mut ZipReader<'_>, doc: &mut Document) -> Result<(), DocError> {
    if !zip.contains("xl/workbook.xml") && !zip.names().any(|n| n.starts_with("xl/worksheets/")) {
        return Err(DocError::Corrupt("xl/workbook.xml not found".into()));
    }
    let sheets = sheet_list(zip, &mut doc.warnings);
    if sheets.is_empty() {
        return Err(DocError::NoSheets);
    }
    let shared = read_shared_strings(zip, &mut doc.warnings);
    let date_styles = read_date_styles(zip);
    doc.metadata.insert("sheet_count".into(), sheets.len().to_string());

    let mut all = String::new();
    let mut left = Budget { cells: MAX_CELLS, bytes: 2 * MAX_TEXT_BYTES };
    for (i, (name, path)) in sheets.iter().enumerate() {
        let data = match zip.read(path) {
            Ok(Some(d)) => d,
            Ok(None) => {
                doc.warnings.push(format!("sheet {name}: part {path} is missing"));
                continue;
            }
            Err(e) => {
                doc.warnings.push(format!("sheet {name} skipped: {e}"));
                continue;
            }
        };
        let rows = parse_sheet(&data, &shared, &date_styles, &mut left, &mut doc.warnings, name);
        drop(data);
        // Trailing empty rows carry no information.
        let mut rows = rows;
        while rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        if rows.is_empty() {
            continue;
        }
        let mut sheet_text = String::new();
        for r in &rows {
            sheet_text.push_str(&r.join("\t"));
            sheet_text.push('\n');
        }
        let header = format!("\n### Аркуш: {name}\n");
        if !push_capped(&mut all, &header, &mut doc.warnings) || !push_capped(&mut all, &sheet_text, &mut doc.warnings)
        {
            break;
        }
        doc.sections.push(Section {
            kind: SectionKind::Sheet,
            number: i + 1,
            name: name.clone(),
            text: sheet_text.trim_end().to_owned(),
        });
        let mut it = rows.into_iter();
        let headers = it.next().unwrap_or_default();
        doc.tables.push(Table { sheet_name: name.clone(), headers, rows: it.collect() });
    }
    doc.text = all.trim().to_owned();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs() {
        assert_eq!(parse_ref("A1"), Some((1, 1)));
        assert_eq!(parse_ref("AB12"), Some((12, 28)));
        assert_eq!(parse_ref("12"), None);
        assert_eq!(parse_ref("A"), None);
    }

    #[test]
    fn row_nested_inside_a_cell_does_not_panic() {
        let xml = br#"<sheetData><row><c><v>1</v><row r="2"></c></row></sheetData>"#;
        let mut left = Budget { cells: 10, bytes: 100 };
        parse_sheet(xml, &[], &[], &mut left, &mut Vec::new(), "s");
    }

    #[test]
    fn shared_string_and_wide_row_bombs_are_bounded() {
        let shared = vec!["x".repeat(1000)];
        let row = |n: usize| format!(r#"<row r="{n}"><c r="XFD{n}" t="s"><v>0</v></c></row>"#);
        let xml = format!("<sheetData>{}</sheetData>", (1..=50).map(row).collect::<String>());
        let mut left = Budget { cells: 40_000, bytes: 100_000 };
        let mut warnings = Vec::new();
        let rows = parse_sheet(xml.as_bytes(), &shared, &[], &mut left, &mut warnings, "s");
        assert_eq!(rows.iter().filter(|r| !r.is_empty()).count(), 2);
        assert!(warnings.iter().any(|w| w.contains("too large")));
    }

    #[test]
    fn date_detection() {
        assert!(is_date_code("dd/mm/yyyy"));
        assert!(is_date_code("[$-409]h:mm AM/PM"));
        assert!(!is_date_code("#,##0.00"));
        assert!(!is_date_code("0.00E+00"));
        assert!(!is_date_code("General"));
        assert!(!is_date_code("#,##0 \"days\""));
    }

    #[test]
    fn serial_formats() {
        // 45366 = 2024-03-15; .5 = noon
        assert_eq!(format_serial(45366.0, "mm-dd-yy").unwrap(), "03-15-24");
        assert_eq!(format_serial(45366.0, "dd/mm/yyyy").unwrap(), "15/03/2024");
        assert_eq!(format_serial(45366.0, "yyyy-mm-dd").unwrap(), "2024-03-15");
        assert_eq!(format_serial(45366.5, "yyyy-mm-dd hh:mm:ss").unwrap(), "2024-03-15 12:00:00");
        assert_eq!(format_serial(45366.75, "h:mm AM/PM").unwrap(), "6:00 PM");
        assert_eq!(format_serial(45366.0, "d-mmm-yy").unwrap(), "15-Mar-24");
        assert_eq!(format_serial(45366.0, "dddd").unwrap(), "Friday");
        assert_eq!(format_serial(45366.0 + 1.0 / 24.0, "m/d/yy h:mm").unwrap(), "3/15/24 1:00");
        assert!(format_serial(-1.0, "yyyy").is_none());
        assert!(format_serial(f64::NAN, "yyyy").is_none());
    }
}
