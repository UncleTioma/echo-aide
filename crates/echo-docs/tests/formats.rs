//! Port of Go `parser_test.go` plus format-specific checks.

mod common;

use echo_docs::{parse, parse_file, parse_named, DocError, Kind, SectionKind};

fn temp(name: &str, data: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-docs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, data).unwrap();
    p
}

#[test]
fn text_and_markdown() {
    let p = temp("sample.txt", b"Hello Echo Assistant!\nLine 2 of instructions.");
    let d = parse_file(&p).unwrap();
    assert_eq!(d.file_type, "txt");
    assert_eq!(d.filename, "sample.txt");
    assert_eq!(d.title, "sample");
    assert!(d.text.contains("Hello Echo Assistant!"));

    let p = temp("readme.md", b"  # Readme Title\n- Bullet 1\n- Bullet 2\n\n");
    let d = parse_file(&p).unwrap();
    assert_eq!(d.file_type, "md");
    assert_eq!(d.text, "# Readme Title\n- Bullet 1\n- Bullet 2");
}

#[test]
fn csv() {
    let p = temp(
        "budget.csv",
        b"Item,Category,Amount\nServer Hosting,Infrastructure,1200\nDomain Name,Infrastructure,50\n",
    );
    let d = parse_file(&p).unwrap();
    assert_eq!(d.file_type, "csv");
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].headers[0], "Item");
    assert_eq!(d.tables[0].headers.len(), 3);
    assert_eq!(d.tables[0].rows.len(), 2);
    assert!(d.text.starts_with("Item\tCategory\tAmount\n"));
}

#[test]
fn xlsx() {
    let p = temp("report.xlsx", &common::xlsx());
    let d = parse_file(&p).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert_eq!(d.file_type, "xlsx");
    assert_eq!(d.metadata["sheet_count"], "3");
    assert_eq!(d.tables.len(), 2, "the empty sheet is skipped");
    let t = &d.tables[0];
    assert_eq!(t.sheet_name, "Штат");
    assert_eq!(t.headers, ["Department", "Headcount", "Budget"]);
    assert_eq!(t.rows[0], ["Engineering", "25", "250000"]);
    assert!(t.rows[1].is_empty(), "row 3 is a gap");
    assert_eq!(t.rows[2], ["", "", "TRUE", "formula"]);
    assert_eq!(d.tables[1].headers, ["15/03/2024", "03-15-24", "45366"]);
    assert!(d.text.starts_with("### Аркуш: Штат\nDepartment\tHeadcount\tBudget\n"));
    assert!(d.text.contains("\n### Аркуш: Dates\n"));
    assert_eq!(d.sections[1].number, 3);
    assert_eq!(d.sections[1].kind, SectionKind::Sheet);
}

#[test]
fn docx() {
    let p = temp("document.docx", &common::docx());
    let d = parse_file(&p).unwrap();
    assert_eq!(d.file_type, "docx");
    assert_eq!(
        d.text,
        "# Project Specification Summary\nRequirements for version 1.0.\n  - Nested item\nFeature\tStatus\nAuth\tDone"
    );
    assert_eq!(d.prose, "Project Specification Summary\nRequirements for version 1.0.\nNested item");
    assert_eq!(d.tables.len(), 1);
    assert_eq!(d.tables[0].headers[0], "Feature");
    assert_eq!(d.tables[0].rows, [["Auth", "Done"]]);
}

#[test]
fn pptx() {
    let p = temp("presentation.pptx", &common::pptx());
    let d = parse_file(&p).unwrap();
    assert_eq!(d.file_type, "pptx");
    assert_eq!(d.total_pages, 3);
    assert_eq!(
        d.text,
        "--- Слайд 1 ---\nSlide 1 Title: Q3 Review\nRevenue grew by 25% YoY.\n\n--- Слайд 2 ---\nДругий слайд\n\n--- Слайд 3 ---\nTenth"
    );
    assert_eq!(d.sections.len(), 3);
}

#[test]
fn pdf_latin_pages_in_reading_order() {
    let d = parse("a.pdf", &common::pdf_latin(), Kind::Pdf).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    assert_eq!(d.total_pages, 2);
    assert_eq!(d.sections[0].text, "Hello PDF\nSecond line (here)");
    assert_eq!(d.sections[1].text, "Page two “quoted”\nand more");
    assert!(d.text.starts_with("--- Сторінка 1 ---\nHello PDF"));
    assert!(d.text.contains("\n\n--- Сторінка 2 ---\n"));
    assert!(!d.is_scanned_pdf);
}

#[test]
fn pdf_cyrillic_with_to_unicode() {
    let d = parse("ua.pdf", &common::pdf_cyrillic(), Kind::Pdf).unwrap();
    assert!(d.warnings.is_empty(), "{:?}", d.warnings);
    let page = &d.sections[0].text;
    let lines: Vec<&str> = page.lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(lines, common::CYRILLIC, "{page:?}");
}

#[test]
fn pdf_object_stream_differences_and_inline_image() {
    let d = parse("o.pdf", &common::pdf_object_stream(), Kind::Pdf).unwrap();
    assert_eq!(d.sections[0].text, "АББА", "{:?}", d.warnings);
}

#[test]
fn pdf_scanned_is_flagged() {
    let bytes = common::pdf_scanned();
    let d = parse("scan.pdf", &bytes, Kind::Pdf).unwrap();
    assert!(d.is_scanned_pdf);
    assert!(d.text.starts_with("Документ не містить доступного текстового шару"));
    assert_eq!(d.raw_bytes.as_deref(), Some(bytes.as_slice()));
    assert_eq!(d.total_pages, 1);
}

#[test]
fn pdf_encrypted_is_a_warning() {
    let d = parse("locked.pdf", &common::pdf_encrypted(), Kind::Pdf).unwrap();
    assert!(d.is_encrypted && !d.is_scanned_pdf);
    assert!(d.text.is_empty());
    assert!(d.warnings[0].contains("encrypted"));
}

#[test]
fn limits_and_errors() {
    let p = temp("empty.pdf", b"");
    assert!(matches!(parse_file(&p), Err(DocError::Empty)));
    let p = temp("test.unknown", b"data");
    assert!(matches!(parse_file(&p), Err(DocError::Unsupported(e)) if e == ".unknown"));
    let big = vec![b'a'; echo_docs::MAX_FILE_SIZE as usize + 1];
    assert!(matches!(parse_named("big.txt", &big), Err(DocError::TooLarge(_))));
    for name in ["x.docx", "x.xlsx", "x.pptx", "x.pdf"] {
        assert!(matches!(parse_named(name, b"not a document"), Err(DocError::Corrupt(_))), "{name}");
    }
}

#[test]
fn image_keeps_raw_bytes() {
    let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00];
    let d = parse_file(&temp("screen.png", &png)).unwrap();
    assert_eq!(d.file_type, "png");
    assert_eq!(d.raw_bytes.as_deref(), Some(&png[..]));
    assert_eq!(d.text, "[Зображення: screen.png]");
}

#[test]
fn text_encodings_from_files() {
    // "Привіт" in Windows-1251 and UTF-16 LE with BOM.
    let cp = [0xCF, 0xF0, 0xE8, 0xE2, 0xB3, 0xF2];
    assert_eq!(parse_named("a.txt", &cp).unwrap().text, "Привіт");
    let mut le = vec![0xFF, 0xFE];
    le.extend("Привіт;1".encode_utf16().flat_map(u16::to_le_bytes));
    let d = parse_named("a.csv", &le).unwrap();
    assert_eq!(d.tables[0].headers, ["Привіт", "1"]);
}
