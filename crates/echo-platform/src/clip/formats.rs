//! What programs put on the clipboard or into a drag, and what we put there ourselves.

use std::sync::OnceLock;

use echo_core::clip::{self, FileRef, Marks};
use windows::core::PCWSTR;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};

use crate::icons::wic;
use crate::screen::clipboard::{build_dib, decode_dib_via_wic, decode_utf16_z, encode_utf16_z, parse_dib, parse_dropfiles};
use crate::windows::wide;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Format {
    Text,
    Files,
    Dib,
    Png,
    Html,
    Rtf,
    Exclude,
    CanInclude,
    CanUpload,
    ViewerIgnore,
    /// `Preferred DropEffect`: tells a paste of files to copy, not to move.
    DropEffect,
    /// Ours: the data came out of the history (`h`) or the shelf (`s`).
    Own,
}

const NAMED: [(Format, &str); 9] = [
    (Format::Png, "PNG"),
    (Format::Html, "HTML Format"),
    (Format::Rtf, "Rich Text Format"),
    (Format::Exclude, "ExcludeClipboardContentFromMonitorProcessing"),
    (Format::CanInclude, "CanIncludeInClipboardHistory"),
    (Format::CanUpload, "CanUploadToCloudClipboard"),
    (Format::ViewerIgnore, "Clipboard Viewer Ignore"),
    (Format::DropEffect, "Preferred DropEffect"),
    (Format::Own, "Echo Aide Entry"),
];

/// The id Windows gives a named format; 0, which no format has, when it cannot.
pub fn registered(name: &str) -> u16 {
    let name = wide(name);
    // SAFETY: NUL-terminated string that outlives the call.
    unsafe { RegisterClipboardFormatW(PCWSTR(name.as_ptr())) as u16 }
}

impl Format {
    pub fn id(self) -> u16 {
        static IDS: OnceLock<[u16; NAMED.len()]> = OnceLock::new();
        match self {
            Format::Text => CF_UNICODETEXT.0,
            Format::Files => CF_HDROP.0,
            Format::Dib => CF_DIB.0,
            named => {
                let ids = IDS.get_or_init(|| NAMED.map(|(_, name)| registered(name)));
                NAMED.iter().position(|(f, _)| *f == named).map_or(0, |i| ids[i])
            }
        }
    }
}

/// The clipboard, or the data of a drag.
pub trait Source {
    fn has(&self, format: Format) -> bool;
    /// `None` when it is missing, larger than `max` or its program does not deliver it.
    fn bytes(&self, format: Format, max: usize) -> Option<Vec<u8>>;
}

/// The formatting of a text, as the program wrote it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Rich {
    pub html: Vec<u8>,
    pub rtf: Vec<u8>,
}

impl Rich {
    pub fn is_empty(&self) -> bool {
        self.html.is_empty() && self.rtf.is_empty()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = (self.html.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(&self.html);
        out.extend_from_slice(&self.rtf);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Rich> {
        let (len, rest) = bytes.split_first_chunk::<4>()?;
        let (html, rtf) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        Some(Rich { html: html.to_vec(), rtf: rtf.to_vec() })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Content {
    Text { text: String, rich: Rich },
    Image { png: Vec<u8>, width: u32, height: u32, hash: u128 },
    Files(Vec<FileRef>),
}

pub enum Read {
    /// We put it there ourselves.
    Own,
    /// Its program asked histories to leave it alone.
    Private,
    /// Empty, too large or of a kind we do not keep.
    Nothing,
    Content(Content),
}

pub fn marks(src: &dyn Source) -> Marks {
    let can_include = src.has(Format::CanInclude).then(|| {
        let raw = src.bytes(Format::CanInclude, 64)?;
        raw.first_chunk::<4>().map(|b| u32::from_le_bytes(*b))
    });
    Marks { exclude: src.has(Format::Exclude), viewer_ignore: src.has(Format::ViewerIgnore), can_include }
}

/// The formats that keep data out of clipboard histories.
pub fn private_marks() -> Vec<(u16, Vec<u8>)> {
    [Format::Exclude, Format::CanInclude, Format::CanUpload, Format::ViewerIgnore]
        .map(|f| (f.id(), 0u32.to_le_bytes().to_vec()))
        .into()
}

fn file_ref(path: String) -> FileRef {
    let dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
    FileRef { path, dir, owned: false }
}

/// Reads the clipboard for the history: our own and private data never gets further than here.
pub fn read(src: &dyn Source) -> Read {
    if src.has(Format::Own) {
        Read::Own
    } else if marks(src).private() {
        Read::Private
    } else {
        content(src).map_or(Read::Nothing, Read::Content)
    }
}

/// Files first, then text, then a picture: a spreadsheet offers a picture of the cells too.
pub fn content(src: &dyn Source) -> Option<Content> {
    if src.has(Format::Files) {
        let paths = parse_dropfiles(&src.bytes(Format::Files, 16 * 1024 * 1024)?).ok()?;
        if !paths.is_empty() {
            return (paths.len() <= clip::MAX_FILES).then(|| Content::Files(paths.into_iter().map(file_ref).collect()));
        }
    }
    if src.has(Format::Text) {
        // UTF-16 takes at most twice the bytes of the UTF-8 it becomes; the exact limit is below.
        let text = decode_utf16_z(&src.bytes(Format::Text, clip::MAX_TEXT_BYTES * 2 + 2)?);
        if text.len() > clip::MAX_TEXT_BYTES {
            return None;
        }
        if !text.trim().is_empty() {
            return Some(Content::Text { text, rich: rich(src) });
        }
    }
    picture(src)
}

fn rich(src: &dyn Source) -> Rich {
    let get = |f| {
        let mut bytes = src.has(f).then(|| src.bytes(f, clip::MAX_RICH_BYTES)).flatten().unwrap_or_default();
        while bytes.last() == Some(&0) {
            bytes.pop();
        }
        bytes
    };
    let rich = Rich { html: get(Format::Html), rtf: get(Format::Rtf) };
    if rich.html.len() + rich.rtf.len() > clip::MAX_RICH_BYTES {
        return Rich { html: Vec::new(), ..rich };
    }
    rich
}

fn picture(src: &dyn Source) -> Option<Content> {
    let fits = |w: u32, h: u32| u64::from(w) * u64::from(h) <= clip::MAX_IMAGE_PIXELS && w > 0 && h > 0;
    if src.has(Format::Png) {
        let png = src.bytes(Format::Png, clip::MAX_PNG_BYTES);
        if let Some((png, (width, height))) = png.and_then(|p| wic::size_of_bytes(&p).ok().map(|size| (p, size))) {
            if fits(width, height) {
                return Some(Content::Image { hash: clip::hash_of("image", &png), png, width, height });
            }
        }
    }
    if !src.has(Format::Dib) {
        return None;
    }
    let raw = src.bytes(Format::Dib, clip::MAX_IMAGE_PIXELS as usize * 4 + 1024)?;
    let size = |at: usize| raw.get(at..at + 4).and_then(|b| b.first_chunk::<4>()).map(|b| i32::from_le_bytes(*b));
    if !fits(size(4)?.unsigned_abs(), size(8)?.unsigned_abs()) {
        return None;
    }
    let hash = clip::hash_of("image", &raw);
    let (width, height, bgra) = parse_dib(&raw).or_else(|_| decode_dib_via_wic(&raw)).ok()?;
    drop(raw);
    let png = echo_gfx::encode_png(width, height, &bgra).ok()?;
    (png.len() <= clip::MAX_PNG_BYTES).then_some(Content::Image { png, width, height, hash })
}

/// What goes on the clipboard or into a drag out of the popup.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Payload {
    pub text: Option<String>,
    pub rich: Rich,
    pub png: Option<Vec<u8>>,
    pub files: Vec<String>,
    /// `h` for the history, `s` for the shelf.
    pub from: u8,
}

fn dropfiles(files: &[String]) -> Vec<u8> {
    // DROPFILES: offset of the list, a point, two flags; the second one says UTF-16.
    let mut out = vec![0u8; 20];
    out[0] = 20;
    out[16] = 1;
    for unit in files.iter().flat_map(|f| f.encode_utf16().chain([0])).chain([0]) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

impl Payload {
    /// Clipboard formats, the best first: programs that take several choose in this order.
    pub fn formats(&self) -> Vec<(u16, Vec<u8>)> {
        let mut out = vec![(Format::Own.id(), vec![self.from])];
        if !self.files.is_empty() {
            out.push((Format::Files.id(), dropfiles(&self.files)));
            out.push((Format::DropEffect.id(), 1u32.to_le_bytes().to_vec()));
        }
        if let Some(png) = &self.png {
            out.push((Format::Png.id(), png.clone()));
            // Old programs know nothing but bitmaps.
            let dib = wic::decode_bytes(png, 0).ok().and_then(|b| build_dib(b.width, b.height, &b.bgra).ok());
            out.extend(dib.map(|d| (Format::Dib.id(), d)));
        }
        if let Some(text) = &self.text {
            let zero = |bytes: &[u8]| [bytes, &[0]].concat();
            if !self.rich.html.is_empty() {
                out.push((Format::Html.id(), zero(&self.rich.html)));
            }
            if !self.rich.rtf.is_empty() {
                out.push((Format::Rtf.id(), zero(&self.rich.rtf)));
            }
            out.push((Format::Text.id(), encode_utf16_z(text)));
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A clipboard in memory.
    #[derive(Default)]
    pub(crate) struct Fake(pub HashMap<u16, Vec<u8>>);

    impl Fake {
        pub(crate) fn with(formats: Vec<(u16, Vec<u8>)>) -> Fake {
            Fake(formats.into_iter().collect())
        }

        pub(crate) fn text(text: &str) -> Fake {
            Fake::with(vec![(Format::Text.id(), encode_utf16_z(text))])
        }

        fn and(mut self, format: Format, bytes: &[u8]) -> Fake {
            self.0.insert(format.id(), bytes.to_vec());
            self
        }
    }

    impl Source for Fake {
        fn has(&self, format: Format) -> bool {
            self.0.contains_key(&format.id())
        }
        fn bytes(&self, format: Format, max: usize) -> Option<Vec<u8>> {
            self.0.get(&format.id()).filter(|b| b.len() <= max).cloned()
        }
    }

    #[test]
    fn private_data_is_never_read() {
        let private = |f: Fake| matches!(read(&f), Read::Private);
        assert!(private(Fake::text("пароль").and(Format::Exclude, &[])));
        assert!(private(Fake::text("p").and(Format::ViewerIgnore, &[])));
        assert!(private(Fake::text("p").and(Format::CanInclude, &0u32.to_le_bytes())));
        assert!(private(Fake::text("p").and(Format::CanInclude, &[])));
        assert!(!private(Fake::text("p").and(Format::CanInclude, &1u32.to_le_bytes())));
        // What our password popup copies.
        let mut ours = Fake::text("p");
        ours.0.extend(private_marks());
        assert!(private(ours));
    }

    #[test]
    fn our_own_pastes_are_told_apart() {
        let payload = Payload { text: Some("x".into()), from: b'h', ..Default::default() };
        assert!(matches!(read(&Fake::with(payload.formats())), Read::Own));
    }

    #[test]
    fn text_keeps_its_formatting_and_wins_over_a_picture() {
        let f = Fake::text("cells").and(Format::Html, b"<b>cells</b>\0").and(Format::Dib, &[1, 2, 3]);
        let Read::Content(Content::Text { text, rich }) = read(&f) else { panic!() };
        assert_eq!((text.as_str(), rich.html.as_slice()), ("cells", b"<b>cells</b>".as_slice()));
        let back = Rich::from_bytes(&rich.to_bytes());
        assert!(back == Some(rich));
        assert!(Rich::from_bytes(&[9, 0, 0, 0, 1]).is_none());
        assert!(matches!(read(&Fake::text(" \n")), Read::Nothing));
        assert!(matches!(read(&Fake::default()), Read::Nothing));
        assert!(matches!(read(&Fake::text(&"я".repeat(600_000))), Read::Nothing));
    }

    #[test]
    fn a_picture_goes_there_and_back() {
        let bgra: Vec<u8> = [0, 0, 255, 255].repeat(6);
        let dib = build_dib(3, 2, &bgra).unwrap();
        let Read::Content(Content::Image { png, width, height, .. }) =
            read(&Fake::with(vec![(Format::Dib.id(), dib)]))
        else {
            panic!()
        };
        assert_eq!((width, height), (3, 2));
        let out = Payload { png: Some(png.clone()), ..Default::default() }.formats();
        assert!(out.iter().any(|(id, _)| *id == Format::Dib.id()));
        let fake = Fake::with(out.into_iter().filter(|(id, _)| *id != Format::Own.id()).collect());
        let Read::Content(Content::Image { png: again, .. }) = read(&fake) else { panic!() };
        assert!(png == again);
        assert_eq!(wic::decode_bytes(&png, 0).unwrap().bgra, bgra);
        // Three bytes that claim to be a picture.
        let junk = Fake::default().and(Format::Png, &[1, 2, 3]).and(Format::Dib, &[0; 40]);
        assert!(matches!(read(&junk), Read::Nothing));
    }

    #[test]
    fn copied_files_come_as_paths() {
        let temp = std::env::temp_dir().to_string_lossy().trim_end_matches('\\').to_string();
        let files = vec![temp, r"C:\немає\такого.txt".to_string()];
        let mut f = Fake::with(Payload { files: files.clone(), ..Default::default() }.formats());
        f.0.remove(&Format::Own.id());
        let Read::Content(Content::Files(refs)) = read(&f) else { panic!() };
        assert_eq!(refs.iter().map(|r| r.path.clone()).collect::<Vec<_>>(), files);
        assert_eq!(refs.iter().map(|r| r.dir).collect::<Vec<_>>(), [true, false]);
    }
}
