//! Icons of search results: a target's own one, or the one Windows shows for its type. Never
//! waits for a network, a removable or a sleeping drive, nor downloads a cloud file.

use super::{lnk, IconBitmap, IconService, IconSource};
use crate::scan::registry::Key;
use crate::windows::{ensure_com, from_wide, pcwstr, wide};
use ::windows::core::{HRESULT, PCWSTR, PWSTR};
use ::windows::Win32::Foundation::CloseHandle;
use ::windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use ::windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use ::windows::Win32::System::Com::CoTaskMemFree;
use ::windows::Win32::System::Power::GetDevicePowerState;
use ::windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY};
use ::windows::Win32::UI::Shell::{
    AssocQueryStringW, IShellItem2, SHCreateItemFromParsingName, SHLoadIndirectString, ASSOCF_INIT_IGNOREUNKNOWN,
    ASSOCSTR_APPICONREFERENCE, ASSOCSTR_DEFAULTICON,
};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DRIVE_FIXED: u32 = 3;
/// The plain sheet and the folder every Windows draws itself.
const DOCUMENT: i32 = -2;
const FOLDER: i32 = -3;

/// Loads icons for one size and theme. Blocking: call from a worker thread.
pub struct ShellIcons<'a> {
    pub service: &'a IconService,
    pub px: u32,
    pub dark: bool,
}

impl ShellIcons<'_> {
    /// The icon of a launch target: a program, a shortcut, a `shell:AppsFolder` app, a Steam game.
    pub fn own(&self, target: &str) -> Option<Arc<IconBitmap>> {
        if let Some(id) = target.strip_prefix(r"shell:AppsFolder\") {
            if id.contains('!') {
                return self.service.get(&IconSource::Aumid(id.into()), self.px, self.dark);
            }
            return self.file(Path::new(&desktop_app(target)?), 0);
        }
        if let Some(id) = target.strip_prefix("steam://rungameid/") {
            return self.location(&steam_icon(id)?);
        }
        let path = Path::new(target);
        if !at_hand(path) {
            return None;
        }
        match extension(target).as_str() {
            ".lnk" => {
                let info = lnk::read(path)?;
                self.service.link_icon(&info, self.px, self.dark, &at_hand).or_else(|| match extension(&info.target) {
                    // A program without an icon keeps the caller's glyph.
                    ext if matches!(ext.as_str(), "" | ".exe") => None,
                    ext => self.of_type(&ext),
                })
            }
            ".url" => {
                let (file, index, url) = internet_shortcut(&decode(&std::fs::read(path).ok()?));
                file.and_then(|f| self.file(Path::new(&lnk::expand_env(&f)), index))
                    .or_else(|| self.own(url.as_deref().filter(|u| u.starts_with("steam://"))?))
                    .or_else(|| self.of_type(".url"))
            }
            ".exe" | ".ico" | ".cpl" => self.file(path, 0),
            ext => self.of_type(ext),
        }
    }

    /// The icon of an extension (with the dot), as Explorer shows it; a plain sheet when it has none.
    pub fn of_type(&self, ext: &str) -> Option<Arc<IconBitmap>> {
        let known = if ext.len() > 1 { self.registered(ext) } else { None };
        known.or_else(|| self.windows_own(DOCUMENT))
    }

    pub fn folder(&self) -> Option<Arc<IconBitmap>> {
        self.windows_own(FOLDER)
    }

    fn registered(&self, ext: &str) -> Option<Arc<IconBitmap>> {
        [ASSOCSTR_DEFAULTICON, ASSOCSTR_APPICONREFERENCE]
            .into_iter()
            .find_map(|what| self.location(&association(ext, what)?))
    }

    /// `file,index` as the registry writes it, or a Store app's `@{package?resource}`.
    fn location(&self, text: &str) -> Option<Arc<IconBitmap>> {
        if text.starts_with('@') {
            let picture = PathBuf::from(indirect(text)?);
            return at_hand(&picture).then(|| self.service.picture(&picture, self.px))?;
        }
        let (file, index) = split_location(text)?;
        self.file(&lnk::icon_file(&lnk::expand_env(file), |f| f.is_file())?, index)
    }

    fn file(&self, path: &Path, index: i32) -> Option<Arc<IconBitmap>> {
        if !at_hand(path) {
            return None;
        }
        self.service.get(&IconSource::File { path: path.into(), index }, self.px, self.dark)
    }

    fn windows_own(&self, index: i32) -> Option<Arc<IconBitmap>> {
        self.file(&lnk::icon_file("imageres.dll", |f| f.is_file())?, index)
    }
}

fn extension(path: &str) -> String {
    echo_core::catalog::ext_lower(path)
}

/// `"C:\a.dll",-3`, `C:\a.dll,2` or a bare file. `%1` means "the file itself", which has no
/// picture this module could show.
fn split_location(text: &str) -> Option<(&str, i32)> {
    let text = text.trim();
    let (file, index) = match text.rsplit_once(',') {
        Some((file, index)) => match index.trim().parse() {
            Ok(index) => (file, index),
            Err(_) => (text, 0),
        },
        None => (text, 0),
    };
    let file = file.trim().trim_matches('"');
    (!file.is_empty() && !file.starts_with("%1") && !file.starts_with("%L")).then_some((file, index))
}

/// Icon file, icon index and address of an internet shortcut.
fn internet_shortcut(text: &str) -> (Option<String>, i32, Option<String>) {
    let value = |name: &str| {
        text.lines().find_map(|l| {
            let (key, value) = l.split_once('=')?;
            (key.trim().eq_ignore_ascii_case(name) && !value.trim().is_empty()).then(|| value.trim().to_string())
        })
    };
    let index = value("IconIndex").and_then(|v| v.parse().ok()).unwrap_or(0);
    // A site's own picture is on the web, not on this PC.
    let file = value("IconFile").filter(|f| !f.contains("://"));
    (file, index, value("URL"))
}

fn decode(bytes: &[u8]) -> String {
    match bytes.strip_prefix(&[0xff, 0xfe]) {
        Some(rest) => String::from_utf16_lossy(
            &rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>(),
        ),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn association(ext: &str, what: ::windows::Win32::UI::Shell::ASSOCSTR) -> Option<String> {
    let name = wide(ext);
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    // SAFETY: NUL-terminated name; `len` tells the size of the buffer.
    let found = unsafe {
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN,
            what,
            pcwstr(&name),
            PCWSTR::null(),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut len,
        )
    };
    (found == HRESULT(0)).then(|| from_wide(&buffer)).filter(|s| !s.is_empty())
}

fn indirect(text: &str) -> Option<String> {
    let source = wide(text);
    let mut buffer = [0u16; 1024];
    // SAFETY: NUL-terminated source and a buffer whose length the call gets.
    unsafe { SHLoadIndirectString(pcwstr(&source), &mut buffer, None) }.ok()?;
    Some(from_wide(&buffer)).filter(|s| !s.is_empty())
}

/// The program behind an entry of the Apps folder that is not a package.
pub(crate) fn desktop_app(target: &str) -> Option<String> {
    ensure_com();
    let name = wide(target);
    // SAFETY: COM calls on an item we own; the string is copied and freed once.
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(pcwstr(&name), None).ok()?;
        let path = item.GetString(&PKEY_Link_TargetParsingPath).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text.filter(|t| !t.is_empty())
    }
}

fn steam_icon(id: &str) -> Option<String> {
    let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Steam App {id}");
    Key::open(HKEY_LOCAL_MACHINE, &key, KEY_WOW64_64KEY)?.string("DisplayIcon")
}

/// Whether a file can be read now without waiting: on a fixed disk that is not asleep, and really
/// there, not only in a cloud.
pub fn at_hand(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let Some(letter) = drive_letter(&text) else { return false };
    let root = wide(&format!(r"{letter}:\"));
    // SAFETY: NUL-terminated root; asks the drive table, not the drive.
    if unsafe { GetDriveTypeW(pcwstr(&root)) } != DRIVE_FIXED || asleep(letter) {
        return false;
    }
    // Offline, or fetched when opened or read.
    const ELSEWHERE: u32 = 0x1000 | 0x0004_0000 | 0x0040_0000;
    std::fs::symlink_metadata(path).is_ok_and(|m| !m.file_type().is_symlink() && m.file_attributes() & ELSEWHERE == 0)
}

/// Of a local path; `None` for shares and anything relative.
fn drive_letter(path: &str) -> Option<char> {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let mut chars = path.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    (chars.next() == Some(':') && matches!(chars.next(), Some('\\' | '/'))).then_some(letter)
}

/// A disk that has spun down. One that does not tell counts as awake.
fn asleep(letter: char) -> bool {
    let device = wide(&format!(r"\\.\{letter}:"));
    // SAFETY: opened without any access, which neither reads nor wakes the disk; closed below.
    unsafe {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let flags = FILE_FLAGS_AND_ATTRIBUTES(0);
        let Ok(handle) = CreateFileW(pcwstr(&device), 0, share, None, OPEN_EXISTING, flags, None) else { return false };
        let mut on = true.into();
        let told = GetDevicePowerState(handle, &mut on).as_bool();
        let _ = CloseHandle(handle);
        told && !on.as_bool()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Temp {
            let dir = std::env::temp_dir().join(format!("echo-shell-icons-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Temp(dir)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn windows(name: &str) -> String {
        format!(r"{}\{name}", std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()))
    }

    #[test]
    fn programs_types_and_folders_have_icons_at_the_asked_size() {
        let dir = Temp::new("sizes");
        let service = IconService::new(&dir.0, 0);
        for px in [24, 36, 48, 72] {
            let icons = ShellIcons { service: &service, px, dark: true };
            let (notepad, explorer) = (icons.own(&windows("notepad.exe")), icons.own(&windows("explorer.exe")));
            let (text, folder, plain) = (icons.of_type(".txt"), icons.folder(), icons.of_type(""));
            for icon in [&notepad, &explorer, &text, &folder, &plain] {
                let icon = icon.as_ref().expect("an icon");
                assert_eq!((icon.width, icon.height), (px, px));
                assert!(icon.bgra.as_chunks::<4>().0.iter().any(|p| p[3] > 250));
            }
            assert_ne!(notepad, explorer);
            assert_ne!(folder, plain);
            assert_eq!(icons.of_type(".echo-no-such-type"), plain, "an unknown type is a plain sheet");
        }
    }

    #[test]
    fn a_broken_or_missing_file_has_no_icon() {
        let dir = Temp::new("broken");
        let service = IconService::new(&dir.0, 0);
        let icons = ShellIcons { service: &service, px: 24, dark: true };
        let broken = dir.0.join("broken.exe");
        std::fs::write(&broken, b"not a program").unwrap();
        for target in [broken.to_string_lossy().as_ref(), r"C:\no\such.exe", r"C:\no\such.lnk", "", "https://a.b"] {
            assert_eq!(icons.own(target), None, "{target}");
        }
    }

    #[test]
    fn an_internet_shortcut_shows_the_file_it_names() {
        let dir = Temp::new("url");
        let service = IconService::new(&dir.0, 0);
        let icons = ShellIcons { service: &service, px: 24, dark: true };
        let link = dir.0.join("game.url");
        std::fs::write(
            &link,
            "[InternetShortcut]\r\nURL=steam://x\r\nIconIndex=0\r\nIconFile=%WINDIR%\\explorer.exe\r\n",
        )
        .unwrap();
        assert_eq!(icons.own(&link.to_string_lossy()), icons.own(&windows("explorer.exe")));
        std::fs::write(&link, "[InternetShortcut]\r\nURL=https://a.b\r\nIconFile=https://a.b/favicon.ico\r\n").unwrap();
        assert_eq!(icons.own(&link.to_string_lossy()), icons.of_type(".url"));
        assert_eq!(internet_shortcut(&decode(b"\xff\xfeU\0R\0L\0=\0a\0")).2.as_deref(), Some("a"));
    }

    #[test]
    fn shares_and_absent_drives_are_left_alone() {
        for path in [r"\\server\share\a.exe", r"\\?\UNC\server\share\a.exe", "//server/a.exe", "a.exe", "C:a.exe"] {
            assert_eq!(drive_letter(path), None, "{path}");
            assert!(!at_hand(Path::new(path)));
        }
        assert_eq!(drive_letter(r"\\?\D:\a.exe"), Some('D'));
        assert!(at_hand(Path::new(&windows("explorer.exe"))));
        let absent = ('A'..='Z').rev().find(|l| {
            let root = wide(&format!(r"{l}:\"));
            // SAFETY: NUL-terminated root.
            unsafe { GetDriveTypeW(pcwstr(&root)) == 1 }
        });
        if let Some(letter) = absent {
            assert!(!at_hand(Path::new(&format!(r"{letter}:\a.exe"))));
        }
    }

    #[test]
    fn registry_locations() {
        assert_eq!(split_location(r#""C:\a b\x.dll",-3"#), Some((r"C:\a b\x.dll", -3)));
        assert_eq!(split_location(r"C:\x.dll, 2"), Some((r"C:\x.dll", 2)));
        assert_eq!(split_location(r"C:\a,b.ico"), Some((r"C:\a,b.ico", 0)));
        assert_eq!(split_location("%1"), None);
        assert_eq!(split_location(r#""%1""#), None);
        assert_eq!(split_location(""), None);
    }

    /// Counts only: which programs a PC has is nobody's business.
    #[test]
    #[ignore = "measurement on the apps and types of this PC"]
    fn coverage() {
        use crate::scan::{CatalogScanner, ScanOptions, ALL_SOURCES};
        let dir = Temp::new("coverage");
        let service = IconService::new(&dir.0, 0);
        let icons = ShellIcons { service: &service, px: 24, dark: true };
        let mut scan = CatalogScanner::new(ScanOptions::default());
        scan.rescan(&ALL_SOURCES);
        let mut count = std::collections::BTreeMap::<_, (u32, u32, std::time::Duration)>::new();
        for e in scan.entries() {
            let t = std::time::Instant::now();
            let found = icons.own(&echo_core::spotlight::target(&e.launch)).is_some();
            let c = count.entry(e.kind.label()).or_default();
            *c = (c.0 + u32::from(found), c.1 + 1, c.2.max(t.elapsed()));
        }
        println!("found, all, slowest: {count:?}");
        let plain = icons.of_type("");
        for ext in [".pdf", ".docx", ".xlsx", ".png", ".jpg", ".mp3", ".mp4", ".zip", ".html", ".md", ".rs", ".url"] {
            let t = std::time::Instant::now();
            let own = icons.of_type(ext) != plain;
            println!("{ext} own icon: {own}, {:?}", t.elapsed());
        }
    }
}
