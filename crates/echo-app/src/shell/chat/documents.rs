//! Attached documents become prompt text; `/export` writes answers back out as files.

use echo_core::{
    chat::export::{Format, Request},
    chat::ChatMessage,
    i18n::tr,
};
use echo_docs::{Kind, DEFAULT_MAX_PROMPT_CHARS};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Office and PDF files, which are parsed here. Plain text and images go as they are.
pub fn is_document(name: &str) -> bool {
    matches!(kind(name), Some(Kind::Docx | Kind::Pdf | Kind::Pptx | Kind::Xlsx))
}

fn kind(name: &str) -> Option<Kind> {
    Path::new(name).extension().and_then(|e| e.to_str()).and_then(Kind::from_extension)
}

/// The text of a document as the model gets it.
pub fn prompt_text(name: &str, data: &[u8]) -> Result<String, String> {
    let document = echo_docs::parse_named(name, data).map_err(|e| format!("{name}: {e}"))?;
    if document.text.trim().is_empty() && document.tables.is_empty() {
        return Err(format!("{name}: {}", tr("No text was found in the document.")));
    }
    Ok(echo_docs::optimize_document_for_prompt(&document, DEFAULT_MAX_PROMPT_CHARS))
}

/// Where exports go: `Documents\Echo`, or inside `ECHO_HOME` when that is set.
pub fn export_dir() -> Option<PathBuf> {
    match std::env::var_os("ECHO_HOME") {
        Some(home) => Some(PathBuf::from(home).join("exports")),
        None => echo_platform::scan::documents_dir().map(|d| d.join("Echo")),
    }
}

/// Writes into `dir`, never over an existing file.
pub fn export<'a>(
    dir: &Path,
    title: &str,
    messages: impl Iterator<Item = &'a ChatMessage>,
    request: Request,
    now_unix: i64,
) -> Result<PathBuf, String> {
    let Some(markdown) = echo_core::chat::export::markdown(messages, request.all) else {
        return Err(tr("There is nothing to export yet.").into());
    };
    let bytes = match request.format {
        Format::Docx => echo_docs::export_docx(title, &markdown, now_unix),
        Format::Markdown => markdown.into_bytes(),
        Format::Text => echo_docs::export_txt(&markdown).into_bytes(),
    };
    let stem = echo_core::chat::export::file_stem(title);
    let extension = request.format.extension();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for n in 1..1000 {
        let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
        let path = dir.join(format!("{stem}{suffix}.{extension}"));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => return file.write_all(&bytes).map(|()| path).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err(tr("There is nothing to export yet.").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_docx_is_read_as_text() {
        let docx = echo_docs::export_docx("t", "Quarterly report\n\n| a | b |\n| 1 | 2 |", 0);
        let text = prompt_text("r.docx", &docx).unwrap();
        assert!(text.contains("Quarterly report"), "{text}");
        assert!(is_document("R.DOCX") && !is_document("a.txt") && !is_document("a.png"));
        assert!(prompt_text("bad.pdf", b"nonsense").unwrap_err().starts_with("bad.pdf: "));
    }

    #[test]
    fn exports_do_not_overwrite() {
        let dir = std::env::temp_dir().join(format!("echo-export-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let chat = [ChatMessage { role: "assistant".into(), content: "**hi**".into(), ..Default::default() }];
        let request = Request { format: Format::Markdown, all: false };
        let first = export(&dir, "x", chat.iter(), request, 0).unwrap();
        let second = export(&dir, "x", chat.iter(), request, 0).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "**hi**");
        let docx = export(&dir, "x", chat.iter(), Request { format: Format::Docx, all: true }, 0).unwrap();
        assert!(prompt_text("x.docx", &std::fs::read(docx).unwrap()).unwrap().contains("hi"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
