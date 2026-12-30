//! PDF text extraction (no external PDF library): page tree, fonts, content streams.
//!
//! Not supported: decryption, LZW filters, vertical writing, OCR.

mod content;
mod font;
mod obj;

use crate::types::{push_capped, DocError, Document, Section, SectionKind};
use content::Interp;
use obj::{find, Dict, Obj, Pdf};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const MAX_PAGES: usize = 5_000;
/// Content bytes of one page, all its streams together.
const MAX_PAGE_CONTENT: usize = 32 * 1024 * 1024;

const SCANNED_TEXT: &str = "Документ не містить доступного текстового шару (відскановане зображення або фото). Вміст файлу передано в модель ШІ для розпізнавання.";

struct Page {
    dict: Rc<Obj>,
    resources: Rc<Obj>,
}

/// `/Encrypt` in a trailer or cross-reference stream dictionary.
fn is_encrypted(data: &[u8], trailer: &Dict) -> bool {
    if trailer.contains_key("Encrypt") {
        return true;
    }
    let mut i = 0;
    while let Some(p) = find(data, b"/Encrypt", i) {
        i = p + 8;
        let window = &data[..data.len().min(i + 4096)];
        let mut lx = obj::Lexer::new(window, i);
        // A reference or an inline dictionary; `/EncryptMetadata` yields a name or bool.
        if data.get(i).is_some_and(|b| !b.is_ascii_alphanumeric())
            && matches!(lx.object(0), Some(Obj::Ref(_) | Obj::Dict(_)))
        {
            return true;
        }
    }
    false
}

fn catalog_pages(pdf: &Pdf<'_>, trailer: &Dict) -> Option<Rc<Obj>> {
    let root = pdf.key(trailer, "Root");
    let catalog = if root.dict().is_some() {
        root
    } else {
        // Cross-reference streams carry /Root instead of a trailer: look for the catalog itself.
        pdf.numbers()
            .into_iter()
            .rev()
            .map(|n| pdf.get(n))
            .find(|o| o.dict().and_then(|d| d.get("Type")).and_then(Obj::name) == Some("Catalog"))?
    };
    let pages = pdf.key(catalog.dict()?, "Pages");
    pages.dict().is_some().then_some(pages)
}

fn walk(pdf: &Pdf<'_>, node: Rc<Obj>, inherited: Rc<Obj>, seen: &mut HashSet<u32>, out: &mut Vec<Page>, depth: usize) {
    let Some(d) = node.dict() else { return };
    let own = pdf.key(d, "Resources");
    let resources = if own.dict().is_some() { own } else { inherited };
    let kids = pdf.key(d, "Kids");
    match &*kids {
        Obj::Arr(kids) if depth < 32 => {
            for kid in kids {
                if out.len() >= MAX_PAGES {
                    return;
                }
                if let Obj::Ref(n) = kid {
                    if !seen.insert(*n) {
                        continue;
                    }
                }
                walk(pdf, pdf.resolve(kid), resources.clone(), seen, out, depth + 1);
            }
        }
        _ => {
            if d.get("Type").and_then(Obj::name) != Some("Pages") {
                out.push(Page { dict: node.clone(), resources });
            }
        }
    }
}

fn pages(pdf: &Pdf<'_>, trailer: &Dict) -> Vec<Page> {
    let mut out = Vec::new();
    if let Some(root) = catalog_pages(pdf, trailer) {
        walk(pdf, root, Rc::new(Obj::Null), &mut HashSet::new(), &mut out, 0);
    }
    if out.is_empty() {
        // Broken page tree: take page objects in number order.
        for n in pdf.numbers() {
            let o = pdf.get(n);
            let Some(d) = o.dict() else { continue };
            if d.get("Type").and_then(Obj::name) == Some("Page") && out.len() < MAX_PAGES {
                let resources = pdf.key(d, "Resources");
                out.push(Page { dict: o.clone(), resources });
            }
        }
    }
    out
}

fn page_content(pdf: &Pdf<'_>, page: &Dict) -> Vec<u8> {
    let contents = pdf.key(page, "Contents");
    let mut out = Vec::new();
    let mut add = |o: &Obj| {
        if out.len() < MAX_PAGE_CONTENT {
            if let Some(d) = pdf.stream_data(o) {
                out.extend(d);
                out.push(b'\n');
            }
        }
    };
    match &*contents {
        Obj::Arr(a) => a.iter().take(10_000).for_each(|o| add(&pdf.resolve(o))),
        other => add(other),
    }
    out
}

pub(crate) fn parse_pdf(data: &[u8], doc: &mut Document) -> Result<(), DocError> {
    if find(&data[..data.len().min(1024)], b"%PDF-", 0).is_none() {
        return Err(DocError::Corrupt("not a PDF file".into()));
    }
    let pdf = Pdf::open(data);
    if !pdf.has_objects() {
        return Err(DocError::Corrupt("no objects in PDF".into()));
    }
    let trailer = pdf.trailer();
    if is_encrypted(data, &trailer) {
        doc.is_encrypted = true;
        doc.warnings.push("PDF is encrypted (password protected): text cannot be read".into());
        return Ok(());
    }
    let pages = pages(&pdf, &trailer);
    if pages.is_empty() {
        return Err(DocError::Corrupt("no pages in PDF".into()));
    }
    doc.total_pages = pages.len();
    if pages.len() >= MAX_PAGES {
        doc.warnings.push(format!("only the first {MAX_PAGES} pages were read"));
    }

    let mut fonts = HashMap::new();
    let mut text = String::new();
    let (mut unreadable, mut cut) = (false, false);
    let empty = Dict::new();
    for (i, page) in pages.iter().enumerate() {
        let Some(d) = page.dict.dict() else { continue };
        let content = page_content(&pdf, d);
        let mut interp = Interp::new(&pdf, &mut fonts);
        interp.run(&content, page.resources.dict().unwrap_or(&empty));
        unreadable |= interp.unreadable_font;
        cut |= interp.cut;
        let page_text = interp.layout();
        let page_text = page_text.trim();
        if page_text.is_empty() {
            continue;
        }
        let mut chunk = String::new();
        if !text.is_empty() {
            chunk.push_str("\n\n");
        }
        chunk.push_str(&format!("--- Сторінка {} ---\n{page_text}", i + 1));
        if !push_capped(&mut text, &chunk, &mut doc.warnings) {
            break;
        }
        doc.sections.push(Section {
            kind: SectionKind::Page,
            number: i + 1,
            name: String::new(),
            text: page_text.to_owned(),
        });
    }
    if unreadable {
        doc.warnings.push("some text uses a font without a Unicode map and was skipped".into());
    }
    if cut || pdf.skipped_streams.get() {
        doc.warnings.push("some PDF data is unsupported or too large; text may be incomplete".into());
    }
    doc.text = text.trim().to_owned();
    if doc.text.is_empty() {
        doc.is_scanned_pdf = true;
        doc.text = SCANNED_TEXT.into();
        doc.raw_bytes = Some(data.to_vec());
    }
    Ok(())
}
