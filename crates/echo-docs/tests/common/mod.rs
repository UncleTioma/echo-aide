//! Fixtures built in code: tiny OOXML packages and hand-written PDFs.
#![allow(dead_code)]

use echo_docs::zipio::build;
use miniz_oxide::deflate::compress_to_vec_zlib;

pub const DOCX_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Project Specification Summary</w:t></w:r></w:p>
    <w:p><w:r><w:t xml:space="preserve">Requirements for </w:t></w:r><w:r><w:t>version 1.0.</w:t></w:r></w:p>
    <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Nested item</w:t></w:r><w:r><w:instrText>HIDDEN</w:instrText></w:r></w:p>
    <w:tbl>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Feature</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Status</w:t></w:r></w:p></w:tc>
      </w:tr>
      <w:tr>
        <w:tc><w:p><w:r><w:t>Auth</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>Done</w:t></w:r></w:p></w:tc>
      </w:tr>
    </w:tbl>
  </w:body>
</w:document>"#;

pub fn docx() -> Vec<u8> {
    build(&[("word/document.xml", DOCX_XML.as_bytes())])
}

fn slide(paragraphs: &[&str]) -> String {
    let body: String = paragraphs.iter().map(|p| format!("<a:p><a:r><a:t>{p}</a:t></a:r></a:p>")).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody>{body}</p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
    )
}

/// Slides stored out of order, including 10 (must sort after 2).
pub fn pptx() -> Vec<u8> {
    let s1 = slide(&["Slide 1 Title: Q3 Review", "Revenue grew by 25% YoY."]);
    let s2 = slide(&["Другий слайд"]);
    let s10 = slide(&["Tenth"]);
    build(&[
        ("ppt/slides/slide10.xml", s10.as_bytes()),
        ("ppt/slides/slide2.xml", s2.as_bytes()),
        ("ppt/slides/_rels/slide1.xml.rels", b"<Relationships/>"),
        ("ppt/slides/slide1.xml", s1.as_bytes()),
    ])
}

pub fn xlsx() -> Vec<u8> {
    let workbook = r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Штат" sheetId="1" r:id="rId1"/><sheet name="Empty" sheetId="2" r:id="rId2"/><sheet name="Dates" sheetId="3" r:id="rId3"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Target="/xl/worksheets/sheet3.xml"/></Relationships>"#;
    let shared = r#"<sst><si><t>Department</t></si><si><t>Headcount</t></si><si><r><t>Eng</t></r><r><t>ineering</t></r><rPh sb="0" eb="1"><t>phonetic</t></rPh></si></sst>"#;
    let styles = r#"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="dd/mm/yyyy"/></numFmts><cellStyleXfs><xf numFmtId="14"/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="164"/><xf numFmtId="14"/></cellXfs></styleSheet>"#;
    let sheet1 = r#"<worksheet><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>Budget</t></is></c></row>
<row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>25</v></c><c r="C2"><v>250000</v></c></row>
<row r="4"><c r="C4" t="b"><v>1</v></c><c r="D4" t="str"><f>A1&amp;"x"</f><v>formula</v></c><c r="E4" s="2"/></row>
</sheetData></worksheet>"#;
    let sheet2 = r#"<worksheet><sheetData/></worksheet>"#;
    let sheet3 = r#"<worksheet><sheetData><row><c s="1"><v>45366</v></c><c s="2"><v>45366</v></c><c><v>45366</v></c></row></sheetData></worksheet>"#;
    build(&[
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/sharedStrings.xml", shared.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
        ("xl/worksheets/sheet2.xml", sheet2.as_bytes()),
        ("xl/worksheets/sheet3.xml", sheet3.as_bytes()),
    ])
}

/// Assembles a PDF with a correct xref table from object bodies (object `i+1` = `objects[i]`).
pub fn pdf(objects: &[Vec<u8>], trailer_extra: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(
        format!("trailer\n<< /Size {} /Root 1 0 R {trailer_extra} >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1)
            .bytes(),
    );
    out
}

pub fn stream(dict_extra: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< /Length {} {dict_extra} >>\nstream\n", data.len()).into_bytes();
    v.extend(data);
    v.extend(b"\nendstream");
    v
}

fn s(x: &str) -> Vec<u8> {
    x.as_bytes().to_vec()
}

/// Two pages, Helvetica/WinAnsi, uncompressed. Lines are written bottom-up on page 1.
pub fn pdf_latin() -> Vec<u8> {
    pdf(
        &[
            s("<< /Type /Catalog /Pages 2 0 R >>"),
            s("<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 /Resources << /Font << /F1 5 0 R >> >> >>"),
            s("<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>"),
            stream(
                "",
                b"BT /F1 12 Tf 72 680 Td (Second line \\(here\\)) Tj ET\nBT /F1 12 Tf 72 700 Td (Hello PDF) Tj ET",
            ),
            s("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"),
            s("<< /Type /Page /Parent 2 0 R /Contents 7 0 R >>"),
            stream("", b"BT /F1 12 Tf 14 TL 72 700 Td (Page two \\223quoted\\224) Tj (and more) ' ET"),
        ],
        "",
    )
}

/// The Cyrillic words used by `pdf_cyrillic`.
pub const CYRILLIC: [&str; 2] = ["Привіт, світе!", "Ґанок і їжак"];

/// Type0 / Identity-H font with a ToUnicode CMap, Flate content, a form XObject and kerned `TJ`.
pub fn pdf_cyrillic() -> Vec<u8> {
    // Glyph ids are arbitrary: only the CMap knows what they mean.
    let mut glyphs: Vec<char> = CYRILLIC.concat().chars().collect();
    glyphs.sort_unstable();
    glyphs.dedup();
    let gid = |c: char| glyphs.iter().position(|&g| g == c).unwrap_or(0) + 1;
    let hex = |text: &str| -> String { text.chars().map(|c| format!("{:04X}", gid(c))).collect() };

    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
         1 begincodespacerange <0000> <FFFF> endcodespacerange\n",
    );
    cmap.push_str(&format!("{} beginbfchar\n", glyphs.len()));
    for &c in &glyphs {
        cmap.push_str(&format!("<{:04X}> <{:04X}>\n", gid(c), c as u32));
    }
    cmap.push_str("endbfchar endcmap end end");

    let (head, tail) = CYRILLIC[0].split_once(' ').unwrap();
    let content = format!(
        "q 1 0 0 1 0 0 cm BT /F1 12 Tf 1 0 0 1 72 700 Tm [<{}> -600 <{}>] TJ ET Q /X1 Do",
        hex(head),
        hex(tail)
    );
    let form = format!("BT /F1 12 Tf 72 600 Td <{}> Tj ET", hex(CYRILLIC[1]));
    let flate = |d: &str| compress_to_vec_zlib(d.as_bytes(), 6);
    pdf(
        &[
            s("<< /Type /Catalog /Pages 2 0 R >>"),
            s("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            s("<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /X1 8 0 R >> >> >>"),
            stream("/Filter /FlateDecode", &flate(&content)),
            s("<< /Type /Font /Subtype /Type0 /BaseFont /Fake /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>"),
            s("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Fake /DW 500 >>"),
            stream("/Filter /FlateDecode", &flate(&cmap)),
            stream("/Type /XObject /Subtype /Form", form.as_bytes()),
        ],
        "",
    )
}

/// Catalog, page tree and font live in an object stream; there is no cross-reference data at all.
pub fn pdf_object_stream() -> Vec<u8> {
    let members = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>"),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        (3, "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>"),
        (5, "<< /Type /Font /Subtype /TrueType /Encoding << /Differences [65 /afii10017 /afii10018] >> >>"),
    ];
    let mut head = String::new();
    let mut body = String::new();
    for (n, o) in members {
        head.push_str(&format!("{n} {} ", body.len()));
        body.push_str(o);
        body.push('\n');
    }
    let packed = compress_to_vec_zlib(format!("{head}{body}").as_bytes(), 6);
    let mut out = b"%PDF-1.7\n".to_vec();
    out.extend(b"4 0 obj\n");
    out.extend(stream("", b"BT /F1 10 Tf 10 10 Td (ABBA) Tj BI /W 1 ID \x00(( EI ET"));
    out.extend(b"\nendobj\n6 0 obj\n");
    out.extend(stream(&format!("/Type /ObjStm /N 4 /First {} /Filter /FlateDecode", head.len()), &packed));
    out.extend(b"\nendobj\n%%EOF\n");
    out
}

pub fn pdf_scanned() -> Vec<u8> {
    pdf(
        &[
            s("<< /Type /Catalog /Pages 2 0 R >>"),
            s("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            s("<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>"),
            stream("", b"q 612 0 0 792 0 0 cm /Im1 Do Q"),
        ],
        "",
    )
}

pub fn pdf_encrypted() -> Vec<u8> {
    pdf(
        &[
            s("<< /Type /Catalog /Pages 2 0 R >>"),
            s("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
            s("<< /Type /Page /Parent 2 0 R >>"),
            s("<< /Filter /Standard /V 2 /R 3 >>"),
        ],
        "/Encrypt 4 0 R",
    )
}
