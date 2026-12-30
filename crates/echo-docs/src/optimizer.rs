//! Compacts a parsed document for an LLM prompt (port of Go `optimizer.go`, same wording).

use crate::types::{Document, Table};

pub const DEFAULT_MAX_PROMPT_CHARS: usize = 25_000;
pub const DEFAULT_MAX_TABLE_ROWS: usize = 30;

fn sanitize_cell(val: &str) -> String {
    val.replace('|', "\\|").replace('\n', " ").replace('\r', "").trim().to_owned()
}

/// Compact Markdown table; `max_rows == 0` means the default limit.
pub fn format_table_as_markdown(table: &Table, max_rows: usize) -> String {
    if table.headers.is_empty() && table.rows.is_empty() {
        return String::new();
    }
    let max_rows = if max_rows == 0 { DEFAULT_MAX_TABLE_ROWS } else { max_rows };
    let mut sb = String::new();
    if !table.sheet_name.is_empty() {
        sb.push_str(&format!("#### Таблиця / Аркуш: {}\n", table.sheet_name));
    }
    let mut headers = table.headers.clone();
    let mut num_cols = headers.len();
    if num_cols == 0 && !table.rows.is_empty() {
        num_cols = table.rows[0].len();
        for c in 0..num_cols {
            headers.push(format!("Колонка_{}", c + 1));
        }
    }
    let clean_header: Vec<String> = headers.iter().map(|h| sanitize_cell(h)).collect();
    sb.push_str(&format!("| {} |\n", clean_header.join(" | ")));
    sb.push_str(&format!("| {} |\n", vec!["---"; num_cols].join(" | ")));

    let total = table.rows.len();
    for row in table.rows.iter().take(max_rows) {
        let clean: Vec<String> =
            (0..num_cols).map(|c| row.get(c).map(|v| sanitize_cell(v)).unwrap_or_default()).collect();
        sb.push_str(&format!("| {} |\n", clean.join(" | ")));
    }
    if total > max_rows {
        sb.push_str(&format!("\n> *(Таблиця скорочена: показано {max_rows} з {total} рядків для економії токенів)*\n"));
    }
    sb
}

fn clean_text(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut prev_empty = false;
    for l in text.split('\n') {
        let t = l.trim();
        if t.is_empty() {
            if !prev_empty {
                out.push("");
                prev_empty = true;
            }
        } else {
            out.push(t);
            prev_empty = false;
        }
    }
    out.join("\n")
}

/// Text + tables as a token-efficient context; cut at `max_chars` bytes (0 = default).
pub fn optimize_document_for_prompt(doc: &Document, max_chars: usize) -> String {
    let max_chars = if max_chars == 0 { DEFAULT_MAX_PROMPT_CHARS } else { max_chars };
    let mut sb = format!("=== Документ: {} (тип: {}", doc.filename, doc.file_type);
    if doc.total_pages > 0 {
        sb.push_str(&format!(", сторінок/слайдів: {}", doc.total_pages));
    }
    sb.push_str(") ===\n\n");

    if !doc.tables.is_empty() {
        sb.push_str("### Структуровані табличні дані:\n");
        for t in &doc.tables {
            sb.push_str(&format_table_as_markdown(t, DEFAULT_MAX_TABLE_ROWS));
            sb.push('\n');
        }
    }

    if !doc.text.is_empty() && doc.tables.is_empty() {
        sb.push_str("### Текстовий вміст:\n");
        sb.push_str(&clean_text(&doc.text));
        sb.push('\n');
    } else if doc.file_type == "docx" && !doc.tables.is_empty() {
        // Tables are already printed above; use the prose without them (the Go `Text`).
        let prose = if doc.prose.is_empty() { &doc.text } else { &doc.prose };
        if !prose.is_empty() {
            sb.push_str("### Текстові параграфи:\n");
            sb.push_str(&clean_text(prose));
            sb.push('\n');
        }
    }

    if sb.len() > max_chars {
        let total = sb.len();
        let mut cut = max_chars;
        while !sb.is_char_boundary(cut) {
            cut -= 1;
        }
        sb.truncate(cut);
        sb.push_str(&format!(
            "\n\n> [Увага: вміст документа скорочено для економії токенів. Загальний розмір тексту: {total} символів]"
        ));
    }
    sb
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn format_table_as_markdown_basic() {
        let t = Table {
            sheet_name: "Finance".into(),
            headers: s(&["Month", "Revenue", "Expense"]),
            rows: vec![s(&["Jan", "10000", "7000"]), s(&["Feb", "12000", "7500"])],
        };
        let md = format_table_as_markdown(&t, 10);
        assert!(md.contains("| Month | Revenue | Expense |"), "{md}");
        assert!(md.contains("| Jan | 10000 | 7000 |"), "{md}");
        assert!(md.contains("#### Таблиця / Аркуш: Finance"));
    }

    #[test]
    fn large_table_sampling() {
        let rows = (1..=200).map(|i| vec![i.to_string(), format!("val_{i}")]).collect();
        let t = Table { sheet_name: "BigSheet".into(), headers: s(&["ID", "Value"]), rows };
        let md = format_table_as_markdown(&t, 10);
        assert!(md.contains("показано 10 з 200 рядків"), "{md}");
        assert!(!md.contains("val_11 "));
    }

    #[test]
    fn optimize_document_for_prompt_has_header_and_table() {
        let doc = Document {
            filename: "financials.xlsx".into(),
            file_type: "xlsx".into(),
            tables: vec![Table {
                sheet_name: "Q1".into(),
                headers: s(&["Col1", "Col2"]),
                rows: vec![s(&["A", "100"]), s(&["B", "200"])],
            }],
            ..Default::default()
        };
        let opt = optimize_document_for_prompt(&doc, 2000);
        assert!(opt.contains("Документ: financials.xlsx (тип: xlsx)"), "{opt}");
        assert!(opt.contains("| Col1 | Col2 |"), "{opt}");
    }

    #[test]
    fn optimize_truncation() {
        let doc = Document {
            filename: "long.txt".into(),
            file_type: "txt".into(),
            text: "Long text sentence here. ".repeat(500),
            ..Default::default()
        };
        let opt = optimize_document_for_prompt(&doc, 200);
        assert!(opt.len() <= 500, "len {}", opt.len());
        assert!(opt.contains("скорочено для економії токенів"));
    }

    #[test]
    fn truncation_never_splits_a_char() {
        let doc = Document {
            filename: "u.txt".into(),
            file_type: "txt".into(),
            text: "Привіт ".repeat(100),
            ..Default::default()
        };
        for n in 60..90 {
            let _ = optimize_document_for_prompt(&doc, n);
        }
    }

    #[test]
    fn headerless_table_gets_numbered_columns() {
        let t = Table { rows: vec![s(&["a|b", "c\nd"])], ..Default::default() };
        let md = format_table_as_markdown(&t, 0);
        assert!(md.contains("| Колонка_1 | Колонка_2 |"));
        assert!(md.contains("| a\\|b | c d |"));
    }

    #[test]
    fn docx_prose_used_when_tables_exist() {
        let doc = Document {
            filename: "a.docx".into(),
            file_type: "docx".into(),
            text: "Intro\nA\tB".into(),
            prose: "Intro".into(),
            tables: vec![Table { headers: s(&["A", "B"]), ..Default::default() }],
            ..Default::default()
        };
        let o = optimize_document_for_prompt(&doc, 0);
        assert!(o.contains("### Текстові параграфи:\nIntro"));
        assert!(!o.contains("A\tB"));
    }
}
