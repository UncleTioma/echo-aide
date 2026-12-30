//! PPTX: text of each slide in numeric order.

use crate::types::{push_capped, DocError, Document, Section, SectionKind};
use crate::xml::{local, scan, Ev};
use crate::zipio::ZipReader;

fn slide_number(name: &str) -> Option<usize> {
    let n = name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?;
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

fn slide_text(xml: &[u8], warnings: &mut Vec<String>, name: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_t = false;
    let r = scan(xml, |ev| match ev {
        Ev::Start(e) => match local(e).as_str() {
            "p" => cur.clear(),
            "t" => in_t = true,
            "br" => cur.push('\n'),
            _ => {}
        },
        Ev::Text(t) if in_t => cur.push_str(t),
        Ev::End(n) => match n {
            "t" => in_t = false,
            "p" => {
                let t = cur.trim();
                if !t.is_empty() {
                    lines.push(t.to_owned());
                }
                cur.clear();
            }
            _ => {}
        },
        _ => {}
    });
    if r.is_err() {
        warnings.push(format!("{name} is malformed, text may be incomplete"));
    }
    lines.join("\n")
}

pub(crate) fn parse_pptx(zip: &mut ZipReader<'_>, doc: &mut Document) -> Result<(), DocError> {
    let mut slides: Vec<(usize, String)> =
        zip.names().filter_map(|n| slide_number(n).map(|k| (k, n.to_owned()))).collect();
    slides.sort();
    doc.total_pages = slides.len();

    let mut sb = String::new();
    for (idx, (_, name)) in slides.iter().enumerate() {
        let data = match zip.read(name) {
            Ok(Some(d)) => d,
            Ok(None) => continue,
            Err(e) => {
                doc.warnings.push(format!("slide {} skipped: {e}", idx + 1));
                continue;
            }
        };
        let text = slide_text(&data, &mut doc.warnings, name);
        if text.is_empty() {
            continue;
        }
        let mut chunk = String::new();
        if idx > 0 {
            chunk.push_str("\n\n");
        }
        chunk.push_str(&format!("--- Слайд {} ---\n", idx + 1));
        chunk.push_str(&text);
        if !push_capped(&mut sb, &chunk, &mut doc.warnings) {
            break;
        }
        doc.sections.push(Section { kind: SectionKind::Slide, number: idx + 1, name: String::new(), text });
    }
    doc.text = sb.trim().to_owned();
    Ok(())
}
