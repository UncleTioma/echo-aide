//! Public data types.

use std::collections::BTreeMap;
use std::fmt;

/// Files above this size are refused before reading (as in the Go parser).
pub const MAX_FILE_SIZE: u64 = 25 * 1024 * 1024;
/// Parsed text is cut here with a warning; protects the UI and the LLM prompt from huge sheets.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Txt,
    Md,
    Csv,
    Docx,
    Pptx,
    Xlsx,
    Pdf,
    Image,
}

impl Kind {
    /// Kind by file extension (with or without the dot, any case).
    pub fn from_extension(ext: &str) -> Option<Kind> {
        Some(match ext.trim_start_matches('.').to_lowercase().as_str() {
            "txt" => Kind::Txt,
            "md" => Kind::Md,
            "csv" => Kind::Csv,
            "docx" => Kind::Docx,
            "pptx" => Kind::Pptx,
            "xlsx" => Kind::Xlsx,
            "pdf" => Kind::Pdf,
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" => Kind::Image,
            _ => return None,
        })
    }

    /// Value of the `file_type` field in the Go parser (images use their extension instead).
    pub fn name(self) -> &'static str {
        match self {
            Kind::Txt => "txt",
            Kind::Md => "md",
            Kind::Csv => "csv",
            Kind::Docx => "docx",
            Kind::Pptx => "pptx",
            Kind::Xlsx => "xlsx",
            Kind::Pdf => "pdf",
            Kind::Image => "image",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Page,
    Sheet,
    Slide,
}

/// One page of a PDF, one sheet of a workbook or one slide of a deck.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub kind: SectionKind,
    /// 1-based number (sheets: position in the workbook).
    pub number: usize,
    /// Sheet name; empty for pages and slides.
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub sheet_name: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct Document {
    pub filename: String,
    /// Extension-like type: `txt`, `docx`, … (`png`, `jpg` for images).
    pub file_type: String,
    /// Document title (docx core properties), else the file name without extension.
    pub title: String,
    pub total_pages: usize,
    /// Whole text with structure markers; same as the Go `Text` except where noted in the report.
    pub text: String,
    /// DOCX only: paragraphs without table content (the Go `Text`); empty for other kinds.
    pub prose: String,
    pub sections: Vec<Section>,
    pub tables: Vec<Table>,
    pub metadata: BTreeMap<String, String>,
    pub raw_size: u64,
    pub is_scanned_pdf: bool,
    pub is_encrypted: bool,
    /// Original bytes of images and scanned PDFs (to hand to a vision model).
    pub raw_bytes: Option<Vec<u8>>,
    /// Recoverable problems: truncated text, bad XML part, unreadable font, …
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub enum DocError {
    Io(std::io::Error),
    Empty,
    TooLarge(u64),
    Unsupported(String),
    /// Broken or hostile container (not a zip, bomb, no required part, …).
    Corrupt(String),
    NoSheets,
    /// A bug inside a parser (caught panic); the file is reported as unreadable.
    Internal(String),
}

impl fmt::Display for DocError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocError::Io(e) => write!(f, "cannot read file: {e}"),
            DocError::Empty => write!(f, "file is empty"),
            DocError::TooLarge(n) => write!(f, "file is larger than 25 MB ({n} bytes)"),
            DocError::Unsupported(ext) => write!(f, "unsupported file format: {ext}"),
            DocError::Corrupt(m) => write!(f, "cannot read document (corrupt or protected): {m}"),
            DocError::NoSheets => write!(f, "workbook has no sheets"),
            DocError::Internal(m) => write!(f, "internal parser error: {m}"),
        }
    }
}

impl std::error::Error for DocError {}

impl From<std::io::Error> for DocError {
    fn from(e: std::io::Error) -> Self {
        DocError::Io(e)
    }
}

/// Appends `s` to `out` unless `out` is full; returns false once the cap is hit.
pub(crate) fn push_capped(out: &mut String, s: &str, warnings: &mut Vec<String>) -> bool {
    if out.len() + s.len() > MAX_TEXT_BYTES {
        if !warnings.iter().any(|w| w.starts_with("text truncated")) {
            warnings.push("text truncated: document is too large".into());
        }
        return false;
    }
    out.push_str(s);
    true
}
