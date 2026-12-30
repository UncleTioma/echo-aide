//! `.lnk` shortcuts: target, icon location and AUMID, read directly (no shell item images).

use crate::windows::{ensure_com, from_wide, pcwstr, wide};
use ::windows::core::Interface;
use ::windows::Win32::Foundation::PROPERTYKEY;
use ::windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use ::windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use ::windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
use ::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use ::windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use std::ffi::c_void;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LnkInfo {
    pub target: String,
    pub arguments: String,
    pub icon_path: String,
    pub icon_index: i32,
    pub aumid: String,
}

/// Expands `%VAR%` references (unknown ones stay as written).
pub fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) if j > 0 => match std::env::var(&after[..j]) {
                Ok(v) => {
                    out.push_str(&v);
                    rest = &after[j + 1..];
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

/// The file behind a shortcut's icon location or target: quotes stripped; a bare name is looked up
/// in System32 and the Windows folder.
pub fn icon_file(location: &str, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let name = location.trim().trim_matches('"');
    if name.is_empty() {
        return None;
    }
    if name.contains(['\\', '/']) {
        return Some(PathBuf::from(name));
    }
    let windir = std::env::var_os("WINDIR").map(PathBuf::from)?;
    [windir.join("System32").join(name), windir.join(name)].into_iter().find(|p| exists(p))
}

pub fn read(path: &Path) -> Option<LnkInfo> {
    ensure_com();
    let p = wide(&path.to_string_lossy());
    // SAFETY: COM calls on interfaces we own; buffers are valid for each call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(pcwstr(&p), STGM_READ).ok()?;
        let mut info = LnkInfo::default();
        let mut buf = [0u16; 1024];
        let mut fd = WIN32_FIND_DATAW::default();
        if link.GetPath(&mut buf, &mut fd, 0).is_ok() {
            info.target = expand_env(&from_wide(&buf));
        }
        buf.fill(0);
        if link.GetArguments(&mut buf).is_ok() {
            info.arguments = from_wide(&buf);
        }
        buf.fill(0);
        let mut idx = 0i32;
        if link.GetIconLocation(&mut buf, &mut idx).is_ok() {
            info.icon_path = expand_env(&from_wide(&buf));
            info.icon_index = idx;
        }
        if let Ok(store) = link.cast::<IPropertyStore>() {
            let key: PROPERTYKEY = PKEY_AppUserModel_ID;
            if let Ok(v) = store.GetValue(&key) {
                if let Ok(s) = ::windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&v) {
                    info.aumid = s.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(s.0 as *const c_void));
                }
            }
        }
        Some(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_location_forms() {
        assert_eq!(icon_file("", |_| true), None);
        assert_eq!(icon_file(r#""C:\a b\x.ico""#, |_| false), Some(PathBuf::from(r"C:\a b\x.ico")));
        let found = icon_file("explorer.exe", |p| !p.to_string_lossy().contains("System32")).unwrap();
        assert!(found.ends_with("explorer.exe"));
        assert_eq!(icon_file("nothing.exe", |_| false), None);
    }

    #[test]
    fn expands_known_vars_only() {
        std::env::set_var("ECHO_TEST_X", "C:\\Apps");
        assert_eq!(expand_env("%ECHO_TEST_X%\\a.exe"), "C:\\Apps\\a.exe");
        assert_eq!(expand_env("%NO_SUCH_ECHO_VAR%\\a"), "%NO_SUCH_ECHO_VAR%\\a");
        assert_eq!(expand_env("100%"), "100%");
        assert_eq!(expand_env("a%%b"), "a%%b");
    }
}
