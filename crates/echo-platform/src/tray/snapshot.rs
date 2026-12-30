//! `OwnedHicon` RAII wrapper and `HKCU\Control Panel\NotifyIconSettings` `IconSnapshot` reader.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_BINARY,
    REG_DWORD, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
use windows::Win32::UI::WindowsAndMessaging::{CopyIcon, DestroyIcon, HICON};

use super::clicks::IconId;
use crate::icons::bitmap::from_hicon;
use crate::icons::IconBitmap;

const MAX_SNAPSHOT_BYTES: usize = 128 * 1024;
const SNAPSHOT_TTL: Duration = Duration::from_secs(30);

/// Owned copy of a tray icon handle (`CopyIcon` -> `DestroyIcon`).
pub struct OwnedHicon(HICON);

// SAFETY: `HICON` is a session-global USER handle; `CopyIcon` creates a process-local copy
// that can be destroyed from any thread with `DestroyIcon`.
unsafe impl Send for OwnedHicon {}
// SAFETY: access to `OwnedHicon` is synchronized through the host mutex.
unsafe impl Sync for OwnedHicon {}

impl OwnedHicon {
    pub fn copy_from(raw: isize) -> Option<Self> {
        if raw == 0 {
            return None;
        }
        let src = HICON(raw as *mut c_void);
        // SAFETY: `src` is a handle supplied by a tray application; `CopyIcon` fails cleanly if invalid.
        let copied = unsafe { CopyIcon(src) }.ok()?;
        (!copied.is_invalid()).then_some(Self(copied))
    }

    pub fn to_bitmap(&self) -> Option<IconBitmap> {
        from_hicon(self.0)
    }
}

impl Drop for OwnedHicon {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` came from `CopyIcon` and is destroyed once.
            let _ = unsafe { DestroyIcon(self.0) };
        }
    }
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `RegOpenKeyExW` and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// One icon of a program that Windows has seen.
#[derive(Clone, Debug)]
pub(crate) struct Recorded {
    pub id: IconId,
    /// Its first tooltip.
    pub tip: String,
}

#[derive(Default)]
struct Program {
    picture: Snapshot,
    icons: Vec<Recorded>,
}

/// The picture Windows remembers of a program's tray icon.
#[derive(Default)]
enum Snapshot {
    #[default]
    None,
    Png(Vec<u8>),
    Decoded(std::sync::Arc<IconBitmap>),
}

/// The programs that ever had a tray icon, by lower-case exe path. Pictures are decoded when asked for.
#[derive(Default)]
pub(crate) struct SnapshotCache {
    loaded_at: Option<Instant>,
    entries: HashMap<String, Program>,
}

impl SnapshotCache {
    pub(crate) fn get(&mut self, exe: &str) -> Option<std::sync::Arc<IconBitmap>> {
        if exe.is_empty() {
            return None;
        }
        self.load();
        let entry = &mut self.entries.get_mut(&exe.to_lowercase())?.picture;
        if let Snapshot::Png(png) = entry {
            *entry = decode_png_bytes(png).map_or(Snapshot::None, |b| Snapshot::Decoded(std::sync::Arc::new(b)));
        }
        match entry {
            Snapshot::Decoded(b) => Some(b.clone()),
            _ => None,
        }
    }

    /// Whether Windows has seen a tray icon of this program.
    pub(crate) fn recorded(&mut self, exe: &str) -> bool {
        self.load();
        self.entries.contains_key(&exe.to_lowercase())
    }

    pub(crate) fn records(&mut self, exe: &str) -> Vec<Recorded> {
        self.load();
        self.entries.get(&exe.to_lowercase()).map(|p| p.icons.clone()).unwrap_or_default()
    }

    fn load(&mut self) {
        if self.loaded_at.is_none_or(|t| t.elapsed() > SNAPSHOT_TTL) {
            self.entries = read_icon_snapshots();
            self.loaded_at = Some(Instant::now());
        }
    }
}

pub(crate) fn parse_guid(s: &str) -> Option<windows::core::GUID> {
    let trimmed = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut hex = String::with_capacity(32);
    for (i, part) in trimmed.split('-').enumerate() {
        let want = match i {
            0 => 8,
            1..=3 => 4,
            4 => 12,
            _ => return None,
        };
        if part.len() != want || !part.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        hex.push_str(part);
    }
    if hex.len() != 32 {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok().map(windows::core::GUID::from_u128)
}

/// As it lies in memory, and in the messages.
pub(super) fn guid_bytes(g: &windows::core::GUID) -> [u8; 16] {
    let mut b = [0; 16];
    b[..4].copy_from_slice(&g.data1.to_le_bytes());
    b[4..6].copy_from_slice(&g.data2.to_le_bytes());
    b[6..8].copy_from_slice(&g.data3.to_le_bytes());
    b[8..].copy_from_slice(&g.data4);
    b
}

fn expand_tray_path(path: &str) -> String {
    let Some(rest) = path.strip_prefix('{') else {
        return path.to_string();
    };
    let Some(end) = rest.find('}') else {
        return path.to_string();
    };
    let Some(guid) = parse_guid(&path[..=end + 1]) else {
        return path.to_string();
    };
    // SAFETY: `SHGetKnownFolderPath` allocates a string freed with `CoTaskMemFree`.
    let folder = unsafe {
        let Ok(p) = SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None) else {
            return path.to_string();
        };
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    };
    let Some(dir) = folder.filter(|d| !d.is_empty()) else {
        return path.to_string();
    };
    let suffix = path[end + 2..].trim_start_matches(['\\', '/']);
    if suffix.is_empty() {
        dir
    } else {
        format!("{}\\{suffix}", dir.trim_end_matches(['\\', '/']))
    }
}

fn read_icon_snapshots() -> HashMap<String, Program> {
    let mut out: HashMap<String, Program> = HashMap::new();
    let subkey = crate::windows::wide(r"Control Panel\NotifyIconSettings");
    let mut root_hkey = HKEY::default();
    // SAFETY: `subkey` is NUL-terminated; `root_hkey` receives the opened registry key.
    let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), None, KEY_READ, &mut root_hkey) };
    if err != ERROR_SUCCESS {
        return out;
    }
    let root = RegKey(root_hkey);
    for index in 0..512u32 {
        let mut name_buf = [0u16; 260];
        let mut name_len = name_buf.len() as u32;
        // SAFETY: `name_buf` is valid for `name_len` UTF-16 code units.
        let r = unsafe {
            RegEnumKeyExW(root.0, index, Some(PWSTR(name_buf.as_mut_ptr())), &mut name_len, None, None, None, None)
        };
        if r != ERROR_SUCCESS {
            break;
        }
        let mut sub_hkey = HKEY::default();
        // SAFETY: `name_buf` was NUL-terminated by `RegEnumKeyExW`.
        if unsafe { RegOpenKeyExW(root.0, PCWSTR(name_buf.as_ptr()), None, KEY_READ, &mut sub_hkey) } != ERROR_SUCCESS {
            continue;
        }
        let sub = RegKey(sub_hkey);
        let Some(exe) = reg_read_sz(sub.0, "ExecutablePath") else {
            continue;
        };
        let png = reg_read_binary(sub.0, "IconSnapshot").and_then(|raw| {
            let at = raw.windows(4).position(|w| w == [0x89, b'P', b'N', b'G'])?;
            (raw.len() - at <= MAX_SNAPSHOT_BYTES).then(|| raw[at..].to_vec())
        });
        let exe = expand_tray_path(&exe).to_lowercase();
        let program = out.entry(exe).or_default();
        // A program may have several records; one with a picture wins.
        if let Some(png) = png {
            program.picture = Snapshot::Png(png);
        }
        let guid = reg_read_sz(sub.0, "IconGuid").and_then(|g| parse_guid(&g)).map(|g| IconId::Guid(guid_bytes(&g)));
        if let Some(id) = guid.or_else(|| reg_read_dword(sub.0, "UID").map(IconId::Uid)) {
            program.icons.push(Recorded { id, tip: reg_read_sz(sub.0, "InitialTooltip").unwrap_or_default() });
        }
    }
    out
}

fn reg_read_sz(key: HKEY, name: &str) -> Option<String> {
    let name_w = crate::windows::wide(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut size = 0u32;
    // SAFETY: queries type and required buffer size.
    let err = unsafe { RegQueryValueExW(key, PCWSTR(name_w.as_ptr()), None, Some(&mut ty), None, Some(&mut size)) };
    if err != ERROR_SUCCESS || ty != REG_SZ || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let mut size2 = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `size2` bytes for the value data.
    let err = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr().cast::<u8>()),
            Some(&mut size2),
        )
    };
    if err != ERROR_SUCCESS {
        return None;
    }
    let units = (size2 as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..units]).trim_end_matches('\0').to_string())
}

fn reg_read_dword(key: HKEY, name: &str) -> Option<u32> {
    let name_w = crate::windows::wide(name);
    let (mut ty, mut value, mut size) = (REG_VALUE_TYPE(0), 0u32, 4u32);
    let data = Some((&mut value as *mut u32).cast::<u8>());
    // SAFETY: `value` holds the `size` bytes the call may write.
    let err = unsafe { RegQueryValueExW(key, PCWSTR(name_w.as_ptr()), None, Some(&mut ty), data, Some(&mut size)) };
    (err == ERROR_SUCCESS && ty == REG_DWORD).then_some(value)
}

fn reg_read_binary(key: HKEY, name: &str) -> Option<Vec<u8>> {
    let name_w = crate::windows::wide(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut size = 0u32;
    // SAFETY: queries type and required buffer size.
    let err = unsafe { RegQueryValueExW(key, PCWSTR(name_w.as_ptr()), None, Some(&mut ty), None, Some(&mut size)) };
    if err != ERROR_SUCCESS || ty != REG_BINARY || size == 0 || size as usize > MAX_SNAPSHOT_BYTES * 2 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let mut size2 = size;
    // SAFETY: `buf` holds `size2` bytes for the value data.
    let err = unsafe {
        RegQueryValueExW(key, PCWSTR(name_w.as_ptr()), None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut size2))
    };
    if err != ERROR_SUCCESS {
        return None;
    }
    buf.truncate(size2 as usize);
    Some(buf)
}

fn decode_png_bytes(bytes: &[u8]) -> Option<IconBitmap> {
    crate::windows::ensure_com();
    // SAFETY: COM is initialized; `bytes` outlives `InitializeFromMemory` and pixels are copied out.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder =
            factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let conv = factory.CreateFormatConverter().ok()?;
        conv.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 1024 || h > 1024 {
            return None;
        }
        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut bgra).ok()?;
        Some(IconBitmap { width: w, height: h, bgra })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_folder_guids() {
        let g = parse_guid("{6D809377-6AF0-444B-8957-A3773F02200E}").unwrap();
        assert_eq!(g, windows::core::GUID::from_u128(0x6D809377_6AF0_444B_8957_A3773F02200E));
        assert_eq!(guid_bytes(&g)[..9], [0x77, 0x93, 0x80, 0x6D, 0xF0, 0x6A, 0x4B, 0x44, 0x89]);
        assert!(parse_guid("not-a-guid").is_none());
        assert!(parse_guid("{6D809377-6AF0-444B-8957-A3773F02200Z}").is_none());
    }

    #[test]
    fn expands_known_folder_prefix_in_snapshot_path() {
        let expanded = expand_tray_path(r"{F38BF404-1D43-42F2-9305-67DE0B28FC23}\notepad.exe");
        assert!(expanded.to_ascii_lowercase().ends_with(r"\notepad.exe"), "{expanded}");
        assert!(!expanded.starts_with('{'), "{expanded}");
        assert_eq!(expand_tray_path(r"C:\Tools\app.exe"), r"C:\Tools\app.exe");
    }

    #[test]
    fn decode_png_bytes_handles_valid_and_corrupt_input() {
        let bmp =
            IconBitmap { width: 2, height: 2, bgra: vec![10, 20, 30, 255, 0, 0, 0, 0, 255, 0, 0, 255, 0, 255, 0, 255] };
        let png = crate::screen::encode_png(bmp.width, bmp.height, &bmp.bgra).unwrap();
        let decoded = decode_png_bytes(&png).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert_eq!(decoded.bgra, bmp.bgra);
        assert_eq!(decode_png_bytes(b"not a png"), None);
    }
}
