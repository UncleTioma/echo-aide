//! DOCX: paragraphs, headings, lists and tables from `word/document.xml`.

use crate::types::{push_capped, DocError, Document, Table};
use crate::xml::{attr, local, scan, Ev};
use crate::zipio::ZipReader;
use std::collections::HashMap;

/// `styleId` → heading level (0 = title/level 1) for styles that are headings.
fn heading_styles(zip: &mut ZipReader<'_>, warnings: &mut Vec<String>) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    let Ok(Some(data)) = zip.read("word/styles.xml") else {
        return map;
    };
    let mut cur_id: Option<String> = None;
    let r = scan(&data, |ev| match ev {
        Ev::Start(e) => match local(e).as_str() {
            "style" => cur_id = attr(e, "styleId"),
            "name" => {
                if let (Some(id), Some(name)) = (&cur_id, attr(e, "val")) {
                    let n = name.to_lowercase();
                    if n == "title" {
                        map.insert(id.clone(), 1);
                    } else if let Some(d) = n.strip_prefix("heading ") {
                        if let Ok(l) = d.trim().parse::<usize>() {
                            map.insert(id.clone(), l.clamp(1, 6));
                        }
                    }
                }
            }
            _ => {}
        },
        Ev::End("style") => cur_id = None,
        _ => {}
    });
    if r.is_err() {
        warnings.push("word/styles.xml is malformed; heading styles guessed by id".into());
    }
    map
}

fn fallback_heading_level(style: &str) -> usize {
    let s = style.to_lowercase();
    if s == "title" {
        return 1;
    }
    match s.strip_prefix("heading") {
        Some(d) => d.trim().parse::<usize>().map(|l| l.clamp(1, 6)).unwrap_or(0),
        None => 0,
    }
}

#[derive(Default)]
struct Para {
    text: String,
    style: Option<String>,
    list_level: Option<usize>,
}

pub(crate) fn parse_docx(zip: &mut ZipReader<'_>, doc: &mut Document) -> Result<(), DocError> {
    let xml = zip
        .read("word/document.xml")
        .map_err(DocError::Corrupt)?
        .ok_or_else(|| DocError::Corrupt("word/document.xml not found".into()))?;
    let headings = heading_styles(zip, &mut doc.warnings);

    if let Ok(Some(core)) = zip.read("docProps/core.xml") {
        let mut in_title = false;
        let mut title = String::new();
        let _ = scan(&core, |ev| match ev {
            Ev::Start(e) => in_title = local(e) == "title",
            Ev::End(_) => in_title = false,
            Ev::Text(t) if in_title => title.push_str(t),
            _ => {}
        });
        if !title.trim().is_empty() {
            doc.title = title.trim().to_owned();
        }
    }

    let mut prose: Vec<String> = Vec::new(); // paragraphs outside tables (the Go `Text`)
    let mut full: Vec<String> = Vec::new(); // paragraphs and tables in document order
    let mut tables: Vec<Table> = Vec::new();

    let mut tdepth = 0usize;
    let mut cur_table = Table::default();
    let mut row: Option<Vec<String>> = None;
    let mut cell: Option<Vec<String>> = None; // paragraphs of the current cell
    let mut pdepth = 0usize;
    let mut para = Para::default();
    let mut in_t = false;
    let mut in_ppr = false;
    let mut total = 0usize;
    let mut capped = false;

    let res = scan(&xml, |ev| {
        if capped {
            return;
        }
        match ev {
            Ev::Start(e) => match local(e).as_str() {
                "tbl" => {
                    tdepth += 1;
                    if tdepth == 1 {
                        cur_table = Table::default();
                    }
                }
                "tr" if tdepth == 1 => row = Some(Vec::new()),
                "tc" if tdepth == 1 => cell = Some(Vec::new()),
                "p" => {
                    pdepth += 1;
                    if pdepth == 1 {
                        para = Para::default();
                    } else if !para.text.is_empty() {
                        para.text.push(' ');
                    }
                }
                "pPr" => in_ppr = true,
                "pStyle" if in_ppr && pdepth == 1 => para.style = attr(e, "val"),
                "numPr" if in_ppr && pdepth == 1 => para.list_level = Some(0),
                "ilvl" if in_ppr && pdepth == 1 => {
                    if let Some(l) = attr(e, "val").and_then(|v| v.parse::<usize>().ok()) {
                        para.list_level = Some(l.min(8));
                    }
                }
                "t" => in_t = true,
                "tab" if !in_ppr => para.text.push('\t'),
                "br" | "cr" => para.text.push('\n'),
                "noBreakHyphen" => para.text.push('-'),
                _ => {}
            },
            Ev::Text(t) => {
                if in_t {
                    para.text.push_str(t);
                }
            }
            Ev::End(name) => match name {
                "t" => in_t = false,
                "pPr" => in_ppr = false,
                "p" => {
                    pdepth = pdepth.saturating_sub(1);
                    if pdepth > 0 {
                        return;
                    }
                    let body = para.text.trim();
                    if body.is_empty() {
                        return;
                    }
                    if let Some(c) = cell.as_mut() {
                        c.push(body.to_owned());
                        return;
                    }
                    if tdepth > 0 {
                        return; // paragraph outside any cell of a nested table
                    }
                    let level = para
                        .style
                        .as_ref()
                        .map(|s| headings.get(s).copied().unwrap_or_else(|| fallback_heading_level(s)))
                        .unwrap_or(0);
                    prose.push(body.to_owned());
                    let line = if level > 0 {
                        format!("{} {}", "#".repeat(level), body)
                    } else if let Some(l) = para.list_level {
                        format!("{}- {}", "  ".repeat(l), body)
                    } else {
                        body.to_owned()
                    };
                    total += line.len();
                    full.push(line);
                }
                "tc" if tdepth == 1 => {
                    let c = cell.take().unwrap_or_default().join("\n");
                    if let Some(r) = row.as_mut() {
                        r.push(c);
                    }
                }
                "tr" if tdepth == 1 => {
                    if let Some(r) = row.take() {
                        if !r.is_empty() {
                            if cur_table.headers.is_empty() {
                                cur_table.headers = r;
                            } else {
                                total += r.iter().map(|c| c.len() + 1).sum::<usize>();
                                cur_table.rows.push(r);
                            }
                        }
                    }
                }
                "tbl" => {
                    tdepth = tdepth.saturating_sub(1);
                    if tdepth == 0 && !cur_table.headers.is_empty() {
                        let t = std::mem::take(&mut cur_table);
                        full.push(t.headers.join("\t"));
                        for r in &t.rows {
                            full.push(r.join("\t"));
                        }
                        tables.push(t);
                    }
                }
                _ => {}
            },
        }
        if total > crate::types::MAX_TEXT_BYTES {
            capped = true;
        }
    });
    if let Err(e) = res {
        doc.warnings.push(format!("word/document.xml is malformed, text may be incomplete: {e}"));
    }
    if capped {
        doc.warnings.push("text truncated: document is too large".into());
    }
    let mut text = String::new();
    for l in &full {
        if !push_capped(&mut text, l, &mut doc.warnings) || !push_capped(&mut text, "\n", &mut doc.warnings) {
            break;
        }
    }
    doc.text = text.trim().to_owned();
    doc.prose = prose.join("\n").trim().to_owned();
    doc.tables = tables;
    Ok(())
}
