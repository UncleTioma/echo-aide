//! Small Win32 helpers shared by the scanners.

use std::path::PathBuf;

use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};

/// `%NAME%` expansion for registry strings (REG_EXPAND_SZ); unknown names stay as written.
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find('%') {
            Some(b) if b > 0 => match std::env::var(&after[..b]) {
                Ok(v) => {
                    out.push_str(&v);
                    rest = &after[b + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// A shell known folder (Desktop, Documents, ...), honouring redirection to OneDrive.
pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the returned buffer is copied and freed with CoTaskMemFree exactly once.
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// True for local fixed disks (network and removable drives are not indexed).
pub fn is_fixed_drive(root: &str) -> bool {
    let w: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `w` is NUL-terminated and outlives the call.
    unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) == 3 }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Sorted directory listing (like Go's `filepath.Walk`): `(name, is_dir)`.
pub fn sorted_dir(dir: &std::path::Path) -> Vec<(String, bool)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<(String, bool)> = rd
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false)))
        .collect();
    v.sort();
    v
}

/// Bytes in the machine's ANSI code page (old `.lnk` strings).
pub fn decode_ansi(bytes: &[u8]) -> String {
    if bytes.is_empty() || bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut out = vec![0u16; bytes.len()];
    // SAFETY: both slices are passed with their lengths; CP_ACP never yields more units than bytes.
    let n = unsafe { MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), bytes, Some(&mut out)) };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}
