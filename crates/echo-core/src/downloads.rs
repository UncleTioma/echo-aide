//! Pure Downloads folder filtering, sorting, classification, and formatting rules.
//! File names and paths are omitted from `Debug` output.

use crate::i18n::{language, tr, tr_args, tr_in, Language};
use std::fmt;

pub const MAX_RECENT: usize = 20;
pub const HUB_ROWS: usize = 4;

const UNFINISHED_EXTS: [&str; 4] = ["crdownload", "part", "partial", "tmp"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Document,
    Spreadsheet,
    Presentation,
    Image,
    Audio,
    Video,
    Archive,
    Code,
    Installer,
    Other,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RawEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub hidden: bool,
    pub system: bool,
    pub size: u64,
    pub modified_ms: i64,
}

impl fmt::Debug for RawEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawEntry")
            .field("is_dir", &self.is_dir)
            .field("hidden", &self.hidden)
            .field("system", &self.system)
            .field("size", &self.size)
            .field("modified_ms", &self.modified_ms)
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct DownloadFile {
    pub name: String,
    pub path: String,
    pub size: u64,
    pub modified_ms: i64,
    pub kind: FileKind,
}

impl fmt::Debug for DownloadFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DownloadFile")
            .field("kind", &self.kind)
            .field("size", &self.size)
            .field("modified_ms", &self.modified_ms)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DownloadsStatus {
    #[default]
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct DownloadsData {
    pub status: DownloadsStatus,
    pub folder: Option<String>,
    pub files: Vec<DownloadFile>,
    pub now_ms: i64,
}

impl fmt::Debug for DownloadsData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DownloadsData")
            .field("status", &self.status)
            .field("has_folder", &self.folder.is_some())
            .field("count", &self.files.len())
            .field("now_ms", &self.now_ms)
            .finish()
    }
}

fn ext_lower(name: &str) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    if ext.is_empty() || ext.contains(['\\', '/']) {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

pub fn is_unfinished(name: &str) -> bool {
    ext_lower(name).is_some_and(|ext| UNFINISHED_EXTS.contains(&ext.as_str()))
}

pub fn should_include(entry: &RawEntry) -> bool {
    !entry.is_dir
        && !entry.hidden
        && !entry.system
        && !entry.name.is_empty()
        && !entry.name.eq_ignore_ascii_case("desktop.ini")
        && !is_unfinished(&entry.name)
}

pub fn classify(name: &str) -> FileKind {
    match ext_lower(name).as_deref() {
        Some("pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "epub") => FileKind::Document,
        Some("xls" | "xlsx" | "ods" | "csv" | "tsv") => FileKind::Spreadsheet,
        Some("ppt" | "pptx" | "odp" | "key") => FileKind::Presentation,
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "heic" | "avif") => FileKind::Image,
        Some("mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac") => FileKind::Audio,
        Some("mp4" | "mkv" | "webm" | "mov" | "avi") => FileKind::Video,
        Some("zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" | "bz2" | "iso") => FileKind::Archive,
        Some(
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "go" | "c" | "cpp" | "h" | "json" | "toml" | "yaml" | "yml"
            | "xml" | "html" | "css" | "sh" | "ps1" | "sql",
        ) => FileKind::Code,
        Some("exe" | "msi" | "msix" | "appx" | "bat" | "cmd") => FileKind::Installer,
        _ => FileKind::Other,
    }
}

pub fn recent_files(entries: Vec<RawEntry>, limit: usize) -> Vec<DownloadFile> {
    let mut files: Vec<DownloadFile> = entries
        .into_iter()
        .filter(should_include)
        .map(|e| DownloadFile {
            kind: classify(&e.name),
            name: e.name,
            path: e.path,
            size: e.size,
            modified_ms: e.modified_ms,
        })
        .collect();
    files.sort_by(|a, b| {
        b.modified_ms.cmp(&a.modified_ms).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    files.truncate(limit);
    files
}

/// Truncates `name` to fit within `max_width`, preserving the file extension when possible.
pub fn fit_filename(name: &str, max_width: f32, mut measure: impl FnMut(&str) -> f32) -> String {
    if max_width <= 0.0 || measure(name) <= max_width {
        return name.to_string();
    }
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return name.to_string();
    };
    if stem.is_empty() || ext.is_empty() || ext.len() > 12 || ext.chars().any(char::is_whitespace) {
        return name.to_string();
    }
    let tail = format!("….{ext}");
    if measure(&tail) > max_width {
        return name.to_string();
    }
    let bounds: Vec<usize> = stem.char_indices().map(|(i, _)| i).chain([stem.len()]).collect();
    let (mut lo, mut hi) = (1usize, bounds.len().saturating_sub(1));
    if hi < 1 {
        return name.to_string();
    }
    let first = format!("{}{tail}", &stem[..bounds[1]]);
    if measure(&first) > max_width {
        return name.to_string();
    }
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate = format!("{}{tail}", &stem[..bounds[mid]]);
        if measure(&candidate) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    format!("{}{tail}", &stem[..bounds[lo]])
}

pub fn format_size(bytes: u64) -> String {
    let (value, unit) = if bytes < 1024 {
        (bytes.to_string(), tr_in("size", "B"))
    } else if bytes < 1_048_576 {
        (format!("{:.0}", bytes as f64 / 1024.0), tr("KB"))
    } else if bytes < 1_073_741_824 {
        (format!("{:.1}", bytes as f64 / 1_048_576.0), tr("MB"))
    } else {
        (format!("{:.1}", bytes as f64 / 1_073_741_824.0), tr("GB"))
    };
    let value = if language() == Language::Uk { value.replace('.', ",") } else { value };
    format!("{value} {unit}")
}

pub fn format_age(modified_ms: i64, now_ms: i64) -> String {
    let diff_secs = now_ms.saturating_sub(modified_ms).max(0) / 1000;
    if diff_secs < 60 {
        return tr_in("age", "now").to_string();
    }
    let mins = diff_secs / 60;
    if mins < 60 {
        return tr_args("{n} min", &[("n", &mins.to_string())]);
    }
    let hours = mins / 60;
    if hours < 24 {
        return tr_args("{n} h", &[("n", &hours.to_string())]);
    }
    let days = hours / 24;
    tr_args("{n} d", &[("n", &days.to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(name: &str, modified_ms: i64, size: u64) -> RawEntry {
        RawEntry {
            name: name.into(),
            path: format!(r"C:\Downloads\{name}"),
            is_dir: false,
            hidden: false,
            system: false,
            size,
            modified_ms,
        }
    }

    #[test]
    fn filters_hidden_system_desktop_ini_dirs_and_unfinished_files() {
        let mut hidden = raw("secret.pdf", 900, 10);
        hidden.hidden = true;
        let mut system = raw("sys.bin", 950, 10);
        system.system = true;
        let mut dir = raw("extracted", 990, 0);
        dir.is_dir = true;
        let entries = vec![
            hidden,
            system,
            dir,
            raw("desktop.ini", 980, 128),
            raw("Desktop.INI", 980, 128),
            raw("movie.mp4.crdownload", 970, 500),
            raw("archive.part", 960, 500),
            raw("installer.PARTIAL", 955, 500),
            raw("temp.tmp", 940, 500),
            raw(".tmp", 930, 500),
            raw("older.txt", 100, 50),
            raw("newest.pdf", 500, 2048),
            raw("middle.zip", 300, 4096),
        ];
        let out = recent_files(entries, 10);
        let names: Vec<&str> = out.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["newest.pdf", "middle.zip", "older.txt"]);
        assert_eq!(out[0].kind, FileKind::Document);
        assert_eq!(out[1].kind, FileKind::Archive);
    }

    #[test]
    fn sorts_newest_first_breaks_ties_by_name_and_respects_limit() {
        let entries = vec![raw("b.txt", 200, 10), raw("a.txt", 200, 10), raw("c.txt", 300, 10), raw("d.txt", 100, 10)];
        let out = recent_files(entries, 3);
        let names: Vec<&str> = out.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["c.txt", "a.txt", "b.txt"]);
    }

    #[test]
    fn fit_filename_preserves_extension_when_truncated() {
        let measure = |s: &str| s.chars().count() as f32 * 7.0;
        let full = "quarterly-financial-report-2026.pdf";
        assert_eq!(fit_filename(full, 1000.0, measure), full);
        let fitted = fit_filename(full, 112.0, measure);
        assert!(fitted.ends_with("….pdf"), "{fitted}");
        assert!(measure(&fitted) <= 112.0, "{fitted}");
        assert_eq!(fit_filename("README", 20.0, measure), "README");
    }

    #[test]
    fn debug_never_exposes_file_names_or_paths() {
        let file = DownloadFile {
            name: "private-tax-return.pdf".into(),
            path: r"C:\Users\secret\Downloads\private-tax-return.pdf".into(),
            size: 1234,
            modified_ms: 5678,
            kind: FileKind::Document,
        };
        let data = DownloadsData {
            status: DownloadsStatus::Ready,
            folder: Some(r"C:\Users\secret\Downloads".into()),
            files: vec![file.clone()],
            now_ms: 9000,
        };
        for text in [format!("{file:?}"), format!("{data:?}")] {
            assert!(!text.contains("private-tax-return"), "{text}");
            assert!(!text.contains("secret"), "{text}");
        }
    }

    #[test]
    fn classifies_and_formats_sizes_and_ages() {
        assert_eq!(classify("notes.DOCX"), FileKind::Document);
        assert_eq!(classify("sheet.xlsx"), FileKind::Spreadsheet);
        assert_eq!(classify("deck.pptx"), FileKind::Presentation);
        assert_eq!(classify("photo.png"), FileKind::Image);
        assert_eq!(classify("track.flac"), FileKind::Audio);
        assert_eq!(classify("clip.mp4"), FileKind::Video);
        assert_eq!(classify("bundle.7z"), FileKind::Archive);
        assert_eq!(classify("main.rs"), FileKind::Code);
        assert_eq!(classify("setup.msi"), FileKind::Installer);
        assert_eq!(classify("blob.bin"), FileKind::Other);
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(2048), "2 KB");
        assert_eq!(format_size(2 * 1_048_576), "2.0 MB");
        assert_eq!(format_age(1_000_000, 1_020_000), "now");
        assert_eq!(format_age(1_000_000, 1_300_000), "5 min");
        assert_eq!(format_age(1_000_000, 1_000_000 + 3 * 3_600_000), "3 h");
        assert_eq!(format_age(1_000_000, 1_000_000 + 2 * 86_400_000), "2 d");
    }
}
