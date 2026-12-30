//! Icons straight from files and packages. No `IShellItemImageFactory`.

use super::{appx, bitmap, wic, IconBitmap};
use crate::windows::{from_wide, pcwstr, wide};
use ::windows::core::PWSTR;
use ::windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use ::windows::Win32::Storage::Packaging::Appx::{FindPackagesByPackageFamily, GetPackagePathByFullName};
use ::windows::Win32::UI::WindowsAndMessaging::{PrivateExtractIconsW, HICON};
use std::path::{Path, PathBuf};

/// Icon `index` (negative = resource id) of an exe, dll or ico file, at about `px` pixels.
pub fn from_file(path: &Path, index: i32, px: u32) -> Option<IconBitmap> {
    let w: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    let mut name = [0u16; 260];
    if w.len() >= name.len() {
        return None;
    }
    name[..w.len()].copy_from_slice(&w);
    let mut icons = [HICON::default()];
    // SAFETY: name is NUL-terminated; the one returned icon is ours to destroy.
    let n = unsafe { PrivateExtractIconsW(&name, index, px as i32, px as i32, Some(&mut icons), None, 0) };
    if n == 0 || n == u32::MAX || icons[0].is_invalid() {
        return None;
    }
    bitmap::take_hicon(icons[0])
}

/// Install directory of the current version of a package family.
pub fn package_dir(family: &str) -> Option<PathBuf> {
    const PACKAGE_FILTER_HEAD: u32 = 0x10;
    let fam = wide(family);
    let (mut count, mut len) = (0u32, 0u32);
    // SAFETY: the first call only reports sizes; the second gets buffers of exactly those sizes.
    unsafe {
        let r = FindPackagesByPackageFamily(pcwstr(&fam), PACKAGE_FILTER_HEAD, &mut count, None, &mut len, None, None);
        if r != ERROR_INSUFFICIENT_BUFFER || count == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut chars = vec![0u16; len as usize];
        let r = FindPackagesByPackageFamily(
            pcwstr(&fam),
            PACKAGE_FILTER_HEAD,
            &mut count,
            Some(names.as_mut_ptr()),
            &mut len,
            Some(PWSTR(chars.as_mut_ptr())),
            None,
        );
        if r != ERROR_SUCCESS || count == 0 {
            return None;
        }
        let full = wide(&names[0].to_string().ok()?);
        let mut plen = 0u32;
        if GetPackagePathByFullName(pcwstr(&full), &mut plen, None) != ERROR_INSUFFICIENT_BUFFER {
            return None;
        }
        let mut path = vec![0u16; plen as usize];
        if GetPackagePathByFullName(pcwstr(&full), &mut plen, Some(PWSTR(path.as_mut_ptr()))) != ERROR_SUCCESS {
            return None;
        }
        Some(PathBuf::from(from_wide(&path)))
    }
}

/// Logo file of a packaged app `Family!AppId` for the wanted size and theme.
pub fn aumid_logo(aumid: &str, px: u32, dark: bool) -> Option<PathBuf> {
    let (family, app) = aumid.split_once('!')?;
    appx::logo_in_package(&package_dir(family)?, app, px, dark)
}

/// Decodes a logo file, never larger than `px`.
pub fn from_image(path: &Path, px: u32) -> Option<IconBitmap> {
    wic::decode_file(path, px).ok()
}
