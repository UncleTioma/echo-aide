//! Registry reads: `App Paths` (as in Go) and `Uninstall` entries (extra source).

use echo_core::catalog::UninstallRaw;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
    KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_EXPAND_SZ, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
};

use super::sys::{expand_env, wide};

pub struct Key(HKEY);

impl Key {
    pub fn open(root: HKEY, path: &str, extra: REG_SAM_FLAGS) -> Option<Key> {
        let p = wide(path);
        let mut h = HKEY::default();
        // SAFETY: `p` is NUL-terminated; `h` receives a handle closed in Drop.
        let r = unsafe { RegOpenKeyExW(root, PCWSTR(p.as_ptr()), None, KEY_READ | extra, &mut h) };
        (r == ERROR_SUCCESS).then_some(Key(h))
    }

    pub fn subkeys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf = vec![0u16; 512];
        for i in 0.. {
            let mut len = buf.len() as u32;
            // SAFETY: `buf` has `len` units; the call writes at most that many.
            let r: WIN32_ERROR = unsafe {
                RegEnumKeyExW(self.0, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None)
            };
            if r != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        out
    }

    /// A string value (`""` = default value). `REG_EXPAND_SZ` is expanded.
    pub fn string(&self, name: &str) -> Option<String> {
        let n = wide(name);
        let mut ty = REG_VALUE_TYPE(0);
        let mut size = 0u32;
        // SAFETY: first call only asks for the size.
        let r = unsafe { RegQueryValueExW(self.0, PCWSTR(n.as_ptr()), None, Some(&mut ty), None, Some(&mut size)) };
        if r != ERROR_SUCCESS || (ty != REG_SZ && ty != REG_EXPAND_SZ) || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
        let mut size2 = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `size2` bytes.
        let r = unsafe {
            RegQueryValueExW(
                self.0,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut size2),
            )
        };
        if r != ERROR_SUCCESS {
            return None;
        }
        let units = (size2 as usize / 2).min(buf.len());
        let s = String::from_utf16_lossy(&buf[..units]);
        let s = s.trim_end_matches('\0').to_string();
        Some(if ty == REG_EXPAND_SZ { expand_env(&s) } else { s })
    }

    pub fn dword(&self, name: &str) -> Option<u32> {
        let n = wide(name);
        let mut v = 0u32;
        let mut size = 4u32;
        let mut ty = REG_VALUE_TYPE(0);
        // SAFETY: `v` is 4 bytes, `size` says so.
        let r = unsafe {
            RegQueryValueExW(
                self.0,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut ty),
                Some(&mut v as *mut u32 as *mut u8),
                Some(&mut size),
            )
        };
        (r == ERROR_SUCCESS).then_some(v)
    }

    pub fn child(&self, name: &str) -> Option<Key> {
        Key::open(self.0, name, REG_SAM_FLAGS(0))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// `(key name, default value)` of `App Paths`, HKLM first, then HKCU (Go order).
pub fn app_paths() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let Some(k) = Key::open(root, r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths", REG_SAM_FLAGS(0)) else {
            continue;
        };
        for n in k.subkeys() {
            if let Some(v) = k.child(&n).and_then(|s| s.string("")) {
                if !v.is_empty() {
                    out.push((n, v));
                }
            }
        }
    }
    out
}

fn first_exe(icon: &str) -> Option<String> {
    // `"C:\x\a.exe",0` or `C:\x\a.exe,-3`
    let s = icon.trim();
    let s = if let Some(rest) = s.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        s.rsplit_once(',').map_or(s, |(a, _)| a)
    };
    let s = s.trim().to_string();
    (s.to_lowercase().ends_with(".exe") && std::path::Path::new(&s).is_file()).then_some(s)
}

/// Uninstall entries (HKLM 64 and 32 bit views, HKCU) that name an existing exe.
pub fn uninstall_entries() -> Vec<UninstallRaw> {
    let mut out = Vec::new();
    let path = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    for (root, view) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, REG_SAM_FLAGS(0)),
    ] {
        let Some(k) = Key::open(root, path, view) else { continue };
        for n in k.subkeys() {
            let Some(s) = k.child(&n) else { continue };
            if s.dword("SystemComponent") == Some(1)
                || s.string("ParentKeyName").is_some()
                || s.string("ReleaseType").is_some()
            {
                continue;
            }
            let Some(name) = s.string("DisplayName").filter(|n| !n.trim().is_empty()) else { continue };
            let exe = s.string("DisplayIcon").and_then(|i| first_exe(&i));
            if let Some(exe) = exe {
                out.push(UninstallRaw { display_name: name, exe });
            }
        }
    }
    out
}

/// `HKCU\Software\Valve\Steam` `SteamPath`.
pub fn steam_path() -> Option<String> {
    Key::open(HKEY_CURRENT_USER, r"Software\Valve\Steam", REG_SAM_FLAGS(0))?.string("SteamPath")
}
