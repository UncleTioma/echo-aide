//! Hostile input: random bytes and damaged documents must return, never panic.

mod common;

use echo_docs::{parse, DocError, Kind};

/// xorshift64*, fixed seed so failures repeat.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

const KINDS: [Kind; 7] = [Kind::Txt, Kind::Csv, Kind::Md, Kind::Docx, Kind::Pptx, Kind::Xlsx, Kind::Pdf];

/// `catch_unwind` inside `parse` turns a panic into `Internal`, so that is the failure here.
fn check(name: &str, data: &[u8], kind: Kind) {
    if let Err(DocError::Internal(m)) = parse(name, data, kind) {
        panic!("parser panicked on {name} ({kind:?}): {m}");
    }
}

#[test]
fn random_bytes() {
    let mut rng = Rng(0x00EC_40D0_C5A1_7E55);
    let prefixes: [&[u8]; 4] = [b"", b"PK\x03\x04", b"%PDF-1.4\n1 0 obj\n", b"\xFF\xFE"];
    for i in 0..300 {
        let mut data = prefixes[i % prefixes.len()].to_vec();
        let len = 1 + rng.below(3000);
        data.extend((0..len).map(|_| rng.next() as u8));
        for kind in KINDS {
            check("r", &data, kind);
        }
    }
}

#[test]
fn mutated_documents() {
    let seeds = [
        (common::docx(), Kind::Docx),
        (common::pptx(), Kind::Pptx),
        (common::xlsx(), Kind::Xlsx),
        (common::pdf_latin(), Kind::Pdf),
        (common::pdf_cyrillic(), Kind::Pdf),
        (common::pdf_object_stream(), Kind::Pdf),
    ];
    let tokens: [&[u8]; 10] =
        [b"<<", b">>", b"[", b"(", b" 1 0 R ", b"999999999999", b"-1e308", b"stream", b"</", b"\0"];
    let mut rng = Rng(42);
    for (seed, kind) in &seeds {
        for _ in 0..600 {
            let mut d = seed.clone();
            for _ in 0..1 + rng.below(8) {
                let at = rng.below(d.len());
                match rng.below(4) {
                    0 => d[at] = rng.next() as u8,
                    1 => d.truncate(at.max(1)),
                    2 => {
                        let t = tokens[rng.below(tokens.len())];
                        d.splice(at..at, t.iter().copied());
                    }
                    _ => {
                        let end = (at + rng.below(64)).min(d.len());
                        d.drain(at..end);
                    }
                }
                if d.is_empty() {
                    d.push(b'x');
                }
            }
            check("m", &d, *kind);
        }
    }
}

/// XML and PDF content mutated *inside* a valid container, so the inner parsers are reached.
#[test]
fn mutated_parts() {
    let mut rng = Rng(7);
    let junk = [
        "<",
        ">",
        "</w:p>",
        "<w:tbl>",
        "</w:tc>",
        "&",
        "&#99999999;",
        "<c r=\"ZZZZ99999999\">",
        "<row r=\"4294967295\">",
        "\u{0}",
    ];
    let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s" s="1"><v>0</v></c></row></sheetData></worksheet>"#;
    let cases = [("word/document.xml", common::DOCX_XML, Kind::Docx), ("xl/worksheets/sheet1.xml", sheet, Kind::Xlsx)];
    for (part, xml, kind) in cases {
        for _ in 0..800 {
            let mut x: Vec<char> = xml.chars().collect();
            for _ in 0..1 + rng.below(6) {
                let at = rng.below(x.len());
                let j = junk[rng.below(junk.len())];
                x.splice(at..(at + rng.below(10)).min(x.len()), j.chars());
            }
            let x: String = x.into_iter().collect();
            let zip = echo_docs::zipio::build(&[(part, x.as_bytes())]);
            check("p", &zip, kind);
        }
    }
    let ops = ["BT", "ET", "Tj", "TJ", "Do", "q", "Q", "cm", "Tf", "ID", "(", "<", "[", "]", "1e999", "/F1"];
    for _ in 0..800 {
        let content: String = (0..rng.below(80)).map(|_| format!("{} ", ops[rng.below(ops.len())])).collect();
        let objects = [
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R 2 0 R] >>".to_vec(),
            b"<< /Type /Page /Contents 4 0 R /Resources << /XObject << /F1 4 0 R >> >> >>".to_vec(),
            common::stream("/Subtype /Form", content.as_bytes()),
        ];
        check("c", &common::pdf(&objects, ""), Kind::Pdf);
    }
}

/// A form that draws itself and a cyclic page tree must terminate quickly.
#[test]
fn recursion_bombs_terminate() {
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [2 0 R 3 0 R] >>".to_vec(),
        b"<< /Type /Page /Contents 4 0 R /Resources << /XObject << /X 4 0 R >> >> >>".to_vec(),
        common::stream("/Subtype /Form", "/X Do ".repeat(200).as_bytes()),
    ];
    let start = std::time::Instant::now();
    check("bomb", &common::pdf(&objects, ""), Kind::Pdf);
    assert!(start.elapsed().as_secs() < 60);
}

/// Thousands of pages pointing at unterminated objects must not rescan the file each time.
#[test]
fn unterminated_objects_stay_linear() {
    let mut pdf = b"%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n".to_vec();
    let kids: String = (3..4003).map(|n| format!("{n} 0 R ")).collect();
    pdf.extend(format!("2 0 obj << /Type /Pages /Kids [{kids}] >> endobj\n").bytes());
    for n in 3..4003 {
        pdf.extend(format!("{n} 0 obj << /Type /Page /Contents {n} 1 R /A [ (\n").bytes());
        pdf.extend(b"trailer [ <48 stream\n");
    }
    pdf.resize(pdf.len() + 4_000_000, b' ');
    let start = std::time::Instant::now();
    check("u", &pdf, Kind::Pdf);
    assert!(start.elapsed().as_secs() < 30, "{:?}", start.elapsed());
}

#[test]
fn zip_bomb_part_is_refused() {
    let zeros = vec![b' '; echo_docs::zipio::MAX_ENTRY_BYTES + 1];
    let z = echo_docs::zipio::build(&[("word/document.xml", &zeros)]);
    assert!(z.len() < 1_000_000);
    assert!(matches!(parse("b.docx", &z, Kind::Docx), Err(DocError::Corrupt(_))));
}
