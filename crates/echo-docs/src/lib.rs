//! echo-docs: document parsing (TXT/MD/CSV/DOCX/PPTX/XLSX/PDF), LLM-context optimizer and DOCX/TXT export.
//!
//! No Windows, no I/O beyond `parse_file`. All parsers are bounded in memory and never panic on hostile
//! input (a panic inside a parser is caught and returned as [`DocError::Internal`]).

mod civil;
mod docx;
mod encoding;
mod export;
mod optimizer;
mod pdf;
mod pptx;
mod text;
mod types;
mod xlsx;
mod xml;
pub mod zipio;

pub use encoding::{decode_cp1251, decode_text};
pub use export::{docx as export_docx, txt as export_txt, write_docx};
pub use optimizer::{
    format_table_as_markdown, optimize_document_for_prompt, DEFAULT_MAX_PROMPT_CHARS, DEFAULT_MAX_TABLE_ROWS,
};
pub use text::parse_csv_records;
pub use types::{DocError, Document, Kind, Section, SectionKind, Table, MAX_FILE_SIZE, MAX_TEXT_BYTES};

use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

pub fn supported_extensions() -> &'static [&'static str] {
    &[".pdf", ".docx", ".xlsx", ".csv", ".pptx", ".txt", ".md", ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif"]
}

pub fn is_supported(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).and_then(Kind::from_extension).is_some()
}

/// Reads and parses a file; the kind comes from the extension. Size is checked before reading.
pub fn parse_file(path: &Path) -> Result<Document, DocError> {
    let meta = std::fs::metadata(path)?;
    if meta.len() == 0 {
        return Err(DocError::Empty);
    }
    if meta.len() > MAX_FILE_SIZE {
        return Err(DocError::TooLarge(meta.len()));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let kind = Kind::from_extension(ext).ok_or_else(|| DocError::Unsupported(format!(".{}", ext.to_lowercase())))?;
    // `take` guards against a file that grows between stat and read.
    let mut data = Vec::with_capacity(meta.len() as usize);
    std::fs::File::open(path)?.take(MAX_FILE_SIZE + 1).read_to_end(&mut data)?;
    parse(&name, &data, kind)
}

/// Parses bytes with the kind taken from the extension of `filename`.
pub fn parse_named(filename: &str, data: &[u8]) -> Result<Document, DocError> {
    let ext = Path::new(filename).extension().and_then(|e| e.to_str()).unwrap_or("");
    let kind = Kind::from_extension(ext).ok_or_else(|| DocError::Unsupported(format!(".{}", ext.to_lowercase())))?;
    parse(filename, data, kind)
}

/// Parses `data` as `kind`; `filename` is only used for display and the fallback title.
pub fn parse(filename: &str, data: &[u8], kind: Kind) -> Result<Document, DocError> {
    if data.is_empty() {
        return Err(DocError::Empty);
    }
    if data.len() as u64 > MAX_FILE_SIZE {
        return Err(DocError::TooLarge(data.len() as u64));
    }
    catch_unwind(AssertUnwindSafe(|| parse_inner(filename, data, kind))).unwrap_or_else(|p| {
        let msg = p
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        Err(DocError::Internal(msg))
    })
}

fn stem(filename: &str) -> String {
    Path::new(filename).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn parse_inner(filename: &str, data: &[u8], kind: Kind) -> Result<Document, DocError> {
    let base = Path::new(filename)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| filename.to_owned());
    let mut doc = Document {
        filename: base,
        file_type: kind.name().to_owned(),
        title: stem(filename),
        raw_size: data.len() as u64,
        ..Default::default()
    };
    let zip_err = DocError::Corrupt;
    match kind {
        Kind::Txt | Kind::Md => text::parse_text(data, &mut doc),
        Kind::Csv => text::parse_csv(data, &mut doc),
        Kind::Docx => {
            let mut z = zipio::ZipReader::new(data).map_err(zip_err)?;
            docx::parse_docx(&mut z, &mut doc)?;
        }
        Kind::Pptx => {
            let mut z = zipio::ZipReader::new(data).map_err(zip_err)?;
            pptx::parse_pptx(&mut z, &mut doc)?;
        }
        Kind::Xlsx => {
            let mut z = zipio::ZipReader::new(data).map_err(zip_err)?;
            xlsx::parse_xlsx(&mut z, &mut doc)?;
        }
        Kind::Pdf => pdf::parse_pdf(data, &mut doc)?,
        Kind::Image => {
            let ext = Path::new(filename).extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            doc.text = format!("[Зображення: {}]", doc.filename);
            doc.file_type = ext.clone();
            doc.metadata.insert("type".into(), "image".into());
            doc.metadata.insert("ext".into(), ext);
            doc.raw_bytes = Some(data.to_vec());
        }
    }
    Ok(doc)
}
