//! Clipboard history and the shelf: what is kept, for how long, and how it is found. The two are
//! separate lists of the same entries, shown as one ([`merged`]); Windows, files and encryption are in `echo-platform`.
//!
//! Nothing here may end up in a log: `Debug` of an entry shows its kind only.

pub mod card;
pub mod intro;
pub mod links;
mod list;
pub mod merged;
pub mod reader;
mod select;
#[cfg(test)]
mod tests;

pub use list::{Full, Limits, List, New, HISTORY, SHELF};
pub use merged::{Item, Place};
pub use select::Selection;

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::i18n::{tr, tr_args};

/// A longer text is not kept at all.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// More of a text than this is on disk only; search and the row use the beginning.
pub const HEAD_BYTES: usize = 16 * 1024;
/// About three 4K monitors in one screenshot.
pub const MAX_IMAGE_PIXELS: u64 = 26_000_000;
pub const MAX_PNG_BYTES: usize = 32 * 1024 * 1024;
/// HTML and RTF beyond this is dropped; the plain text stays.
pub const MAX_RICH_BYTES: usize = 2 * 1024 * 1024;
/// Files that exist only during a drag are copied up to this much per drop.
pub const MAX_COPIED_BYTES: u64 = 200 * 1024 * 1024;
/// Paths in one entry; a longer list is not kept, since pasting a part of it would mislead.
pub const MAX_FILES: usize = 2000;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    pub path: String,
    #[serde(default)]
    pub dir: bool,
    /// The file is Echo's own copy and goes away with the entry. Never set for a user's file.
    #[serde(default)]
    pub owned: bool,
}

impl FileRef {
    pub fn name(&self) -> &str {
        let trimmed = self.path.trim_end_matches(['\\', '/']);
        trimmed.rsplit(['\\', '/']).next().filter(|n| !n.is_empty()).unwrap_or(&self.path)
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Body {
    /// `text` is the whole text, or its beginning when `more` is set.
    Text {
        text: String,
        more: bool,
    },
    Image {
        width: u32,
        height: u32,
    },
    Files(Vec<FileRef>),
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub body: Body,
    pub hash: u128,
    /// Unix milliseconds.
    pub at: i64,
    /// Name of the program it came from; empty when unknown.
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub pinned: bool,
    /// What it takes in Echo's own files.
    #[serde(default)]
    pub bytes: u64,
    /// The text has its formatting (HTML, RTF) on disk too.
    #[serde(default)]
    pub rich: bool,
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Entry({}, {:?})", self.id, self.kind())
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Body::Text { .. } => "Text",
            Body::Image { .. } => "Image",
            Body::Files(_) => "Files",
        })
    }
}

impl fmt::Debug for FileRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FileRef")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Text,
    Link,
    /// `#rrggbb` and `#rgb`.
    Color(u32),
    Image,
    Files,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Filter {
    #[default]
    All,
    Pictures,
    Texts,
    Files,
    /// Whatever lies on the shelf.
    Shelf,
}

impl Filter {
    pub const ALL: [Filter; 5] = [Filter::All, Filter::Pictures, Filter::Texts, Filter::Files, Filter::Shelf];

    /// The one beside it, round and round.
    pub fn next(self, back: bool) -> Filter {
        let n = Self::ALL.len();
        let at = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(at + if back { n - 1 } else { 1 }) % n]
    }

    pub fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Pictures => "Pictures",
            Filter::Texts => "Texts",
            Filter::Files => "Files",
            Filter::Shelf => "Shelf",
        }
    }

    fn takes(self, kind: Kind, on_shelf: bool) -> bool {
        match self {
            Filter::All => true,
            Filter::Pictures => kind == Kind::Image,
            Filter::Texts => matches!(kind, Kind::Text | Kind::Link | Kind::Color(_)),
            Filter::Files => kind == Kind::Files,
            Filter::Shelf => on_shelf,
        }
    }
}

/// A web or mail address and nothing else.
pub fn is_link(text: &str) -> bool {
    let t = text.trim();
    let rest = ["https://", "http://", "mailto:"]
        .iter()
        .find_map(|p| t.get(..p.len()).filter(|head| head.eq_ignore_ascii_case(p)).map(|_| &t[p.len()..]));
    rest.is_some_and(|r| !r.is_empty()) && t.len() <= 4096 && !t.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn color(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => u32::from_str_radix(&hex.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        _ => None,
    }
}

/// The first non-empty lines, whitespace squeezed: what a row shows.
pub fn preview_lines(text: &str, max: usize) -> Vec<String> {
    text.lines()
        .map(|l| l.chars().take(400).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .take(max)
        .collect()
}

impl Entry {
    /// Tells the same content in either list, and stays when it moves between them.
    pub fn key(&self) -> u64 {
        self.hash as u64
    }

    pub fn kind(&self) -> Kind {
        match &self.body {
            Body::Image { .. } => Kind::Image,
            Body::Files(_) => Kind::Files,
            Body::Text { more: true, .. } => Kind::Text,
            Body::Text { text, .. } if is_link(text) => Kind::Link,
            Body::Text { text, .. } => color(text).map_or(Kind::Text, Kind::Color),
        }
    }

    /// One line naming the entry, for screen readers and the pill.
    pub fn title(&self) -> String {
        match &self.body {
            Body::Text { text, .. } => preview_lines(text, 1).pop().unwrap_or_else(|| tr("Empty text").into()),
            Body::Image { width, height } => format!("{} {width} × {height}", tr("Picture")),
            Body::Files(files) => match files.as_slice() {
                [one] => one.name().into(),
                many => tr_args("{n} files", &[("n", &many.len().to_string())]),
            },
        }
    }

    /// Files a picture or a text is saved as while it is dragged. The time is local.
    pub fn file_name(&self, local: (i32, u32, u32, u32, u32, u32)) -> String {
        let (y, mo, d, h, mi, s) = local;
        let stamp = format!("{y:04}-{mo:02}-{d:02} {h:02}-{mi:02}-{s:02}");
        match self.kind() {
            Kind::Image => format!("{} {stamp}.png", tr("Picture")),
            _ => format!("{} {stamp}.txt", tr("Text")),
        }
    }

    pub(crate) fn matches(&self, words: &[String]) -> bool {
        if words.is_empty() {
            return true;
        }
        let mut hay = match &self.body {
            Body::Text { text, .. } => text.to_lowercase(),
            Body::Image { .. } => self.title().to_lowercase(),
            Body::Files(files) => files.iter().map(|f| f.path.to_lowercase()).collect::<Vec<_>>().join("\n"),
        };
        hay.push('\n');
        hay.push_str(&self.source.to_lowercase());
        words.iter().all(|w| hay.contains(w.as_str()))
    }
}

/// Tells a repeated copy. Two differently seeded 64-bit hashes; kept only inside the encrypted file.
pub fn hash_of(tag: &str, bytes: &[u8]) -> u128 {
    let half = |seed: u64| {
        let mut h = DefaultHasher::new();
        (seed, tag, bytes).hash(&mut h);
        u128::from(h.finish())
    };
    half(1) << 64 | half(2)
}

/// Cuts at a character boundary.
pub fn head(text: &str) -> &str {
    let mut end = text.len().min(HEAD_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// How long the history keeps an entry, from the saved setting.
pub fn keep_ms(setting: &str) -> i64 {
    const HOUR: i64 = 3_600_000;
    match setting {
        "8h" => 8 * HOUR,
        "7d" => 7 * 24 * HOUR,
        _ => 24 * HOUR,
    }
}

/// What a program put beside the data to keep it out of clipboard histories.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// `ExcludeClipboardContentFromMonitorProcessing` is there, whatever is in it.
    pub exclude: bool,
    /// `Clipboard Viewer Ignore` is there.
    pub viewer_ignore: bool,
    /// `CanIncludeInClipboardHistory` is there: its value, or `None` when it cannot be read.
    pub can_include: Option<Option<u32>>,
}

impl Marks {
    pub fn private(self) -> bool {
        self.exclude || self.viewer_ignore || self.can_include.is_some_and(|v| v.unwrap_or(0) == 0)
    }
}

/// Whether a dropped path will be gone after the drop: programs unpack into the temp folder.
pub fn is_temporary(path: &Path, temp: &Path) -> bool {
    let lower = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let (path, temp) = (lower(path), lower(temp));
    !temp.is_empty() && path.strip_prefix(&temp).is_some_and(|rest| rest.starts_with('\\'))
}

/// A name from another program made safe for our folder: no path, no reserved characters.
pub fn safe_file_name(name: &str) -> String {
    let last = name.rsplit(['\\', '/']).next().unwrap_or("");
    let clean: String =
        last.chars().map(|c| if c.is_control() || r#"<>:"|?*"#.contains(c) { '_' } else { c }).take(120).collect();
    let clean = clean.trim_matches([' ', '.']);
    let stem = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
    let numbered = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"));
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered;
    match clean {
        "" => "file".into(),
        _ if device => format!("_{clean}"),
        _ => clean.into(),
    }
}

/// How long to wait for a burst of changes to end before reading, given the time since its first.
/// Programs replace the clipboard several times for one copy.
pub fn settle_ms(since_first: u64) -> u32 {
    500u64.saturating_sub(since_first).clamp(1, 60) as u32
}
