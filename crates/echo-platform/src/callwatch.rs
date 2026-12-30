use std::io;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_READ,
    REG_SAM_FLAGS, REG_VALUE_TYPE,
};

const MICROPHONE_REGISTRY_PATH: &str =
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
const WINDOWS_EPOCH_SECS: i64 = 11_644_473_600;
const REG_QWORD_TYPE: REG_VALUE_TYPE = REG_VALUE_TYPE(11);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveMicrophone {
    pub id: String,
    pub app: String,
    pub started_at: SystemTime,
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` was opened by RegOpenKeyExW/RegCreateKeyExW and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_key(root: HKEY, subkey: &str, access: REG_SAM_FLAGS) -> io::Result<Option<RegKey>> {
    let subkey_w = wide_z(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: `subkey_w` is NUL-terminated; `hkey` receives the opened handle on ERROR_SUCCESS.
    let err = unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), None, access, &mut hkey) };
    if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(err.0 as i32));
    }
    Ok(Some(RegKey(hkey)))
}

fn enum_subkeys(key: &RegKey) -> io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut buf = vec![0_u16; 512];
    for idx in 0_u32.. {
        let mut len = buf.len() as u32;
        // SAFETY: `buf` has `len` UTF-16 code units and receives the NUL-terminated subkey name.
        let err = unsafe { RegEnumKeyExW(key.0, idx, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
        if err == ERROR_NO_MORE_ITEMS {
            break;
        }
        if err != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(err.0 as i32));
        }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    Ok(out)
}

fn read_qword(key: &RegKey, name: &str) -> io::Result<Option<u64>> {
    let name_w = wide_z(name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut value = 0_u64;
    let mut size = std::mem::size_of::<u64>() as u32;
    // SAFETY: `name_w` is NUL-terminated; `value` is 8 bytes matching `size`.
    let err = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut ty),
            Some(std::ptr::from_mut(&mut value).cast::<u8>()),
            Some(&mut size),
        )
    };
    if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(err.0 as i32));
    }
    if ty != REG_QWORD_TYPE || size != 8 {
        return Ok(None);
    }
    Ok(Some(value))
}

fn filetime_to_system_time(filetime: u64) -> SystemTime {
    let secs = (filetime / 10_000_000) as i64 - WINDOWS_EPOCH_SECS;
    let nanos = ((filetime % 10_000_000) * 100) as u32;
    if secs >= 0 {
        UNIX_EPOCH + Duration::new(secs as u64, nanos)
    } else {
        UNIX_EPOCH.checked_sub(Duration::from_secs((-secs) as u64)).unwrap_or(UNIX_EPOCH)
    }
}

fn read_microphone_use(root: &RegKey, subkey: &str, id: &str, app: &str) -> io::Result<Option<ActiveMicrophone>> {
    let Some(key) = open_key(root.0, subkey, KEY_QUERY_VALUE)? else {
        return Ok(None);
    };
    let Some(start) = read_qword(&key, "LastUsedTimeStart")? else {
        return Ok(None);
    };
    let Some(stop) = read_qword(&key, "LastUsedTimeStop")? else {
        return Ok(None);
    };
    if start == 0 || stop != 0 {
        return Ok(None);
    }
    Ok(Some(ActiveMicrophone { id: id.to_string(), app: app.to_string(), started_at: filetime_to_system_time(start) }))
}

pub fn active_microphones() -> io::Result<Vec<ActiveMicrophone>> {
    active_microphones_at(HKEY_CURRENT_USER, MICROPHONE_REGISTRY_PATH)
}

pub fn active_microphones_at(hive: HKEY, path: &str) -> io::Result<Vec<ActiveMicrophone>> {
    let Some(root) = open_key(hive, path, KEY_READ)? else {
        return Ok(Vec::new());
    };
    let names = enum_subkeys(&root)?;
    let mut result = Vec::new();
    for name in names {
        if name == "NonPackaged" {
            let Some(non_packaged) = open_key(root.0, &name, KEY_READ)? else {
                continue;
            };
            let exes = enum_subkeys(&non_packaged)?;
            for exe in exes {
                let id = format!("{name}\\{exe}");
                if let Some(entry) = read_microphone_use(&non_packaged, &exe, &id, &exe)? {
                    result.push(entry);
                }
            }
        } else if let Some(entry) = read_microphone_use(&root, &name, &name, &name)? {
            result.push(entry);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{
        RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    };

    struct TempRegKey {
        subkey: String,
    }

    impl TempRegKey {
        fn new(name: &str) -> Self {
            Self { subkey: format!(r"Software\EchoAideTest\Callwatch_{}_{}", std::process::id(), name) }
        }
    }

    impl Drop for TempRegKey {
        fn drop(&mut self) {
            let w = wide_z(&self.subkey);
            // SAFETY: deletes only the test key under HKCU.
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(w.as_ptr()));
            }
        }
    }

    fn create_reg_key(subkey: &str) -> RegKey {
        let w = wide_z(subkey);
        let mut h = HKEY::default();
        // SAFETY: `w` is NUL-terminated; `h` receives the created key handle.
        let err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(w.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut h,
                None,
            )
        };
        assert_eq!(err, ERROR_SUCCESS);
        RegKey(h)
    }

    fn set_qword(key: &RegKey, name: &str, value: u64) {
        let n = wide_z(name);
        let bytes = value.to_le_bytes();
        // SAFETY: `n` is NUL-terminated and `bytes` is 8 bytes for REG_QWORD.
        let err = unsafe { RegSetValueExW(key.0, PCWSTR(n.as_ptr()), None, REG_QWORD_TYPE, Some(&bytes)) };
        assert_eq!(err, ERROR_SUCCESS);
    }

    #[test]
    fn filetime_conversion_matches_unix_epoch() {
        let ft = (1_700_000_000_u64 + WINDOWS_EPOCH_SECS as u64) * 10_000_000 + 123_400;
        let st = filetime_to_system_time(ft);
        let d = st.duration_since(UNIX_EPOCH).unwrap();
        assert_eq!(d.as_secs(), 1_700_000_000);
        assert_eq!(d.subsec_nanos(), 12_340_000);
    }

    #[test]
    fn reads_packaged_and_non_packaged_active_microphones() {
        let guard = TempRegKey::new("active");
        let missing = format!(r"{}\missing", guard.subkey);
        assert!(active_microphones_at(HKEY_CURRENT_USER, &missing).unwrap().is_empty());

        let active_start = (1_700_000_000_u64 + WINDOWS_EPOCH_SECS as u64) * 10_000_000;
        let pkg = create_reg_key(&format!(r"{}\5319275A.WhatsAppDesktop_cv1g1gvanyjgm", guard.subkey));
        set_qword(&pkg, "LastUsedTimeStart", active_start);
        set_qword(&pkg, "LastUsedTimeStop", 0);

        let stopped = create_reg_key(&format!(r"{}\NonPackaged\C:#Apps#Old.exe", guard.subkey));
        set_qword(&stopped, "LastUsedTimeStart", active_start);
        set_qword(&stopped, "LastUsedTimeStop", active_start + 10_000_000);

        let nonpkg = create_reg_key(&format!(r"{}\NonPackaged\C:#Apps#Telegram.exe", guard.subkey));
        set_qword(&nonpkg, "LastUsedTimeStart", active_start);
        set_qword(&nonpkg, "LastUsedTimeStop", 0);

        let mut list = active_microphones_at(HKEY_CURRENT_USER, &guard.subkey).unwrap();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "5319275A.WhatsAppDesktop_cv1g1gvanyjgm");
        assert_eq!(list[0].app, "5319275A.WhatsAppDesktop_cv1g1gvanyjgm");
        assert_eq!(list[1].id, r"NonPackaged\C:#Apps#Telegram.exe");
        assert_eq!(list[1].app, "C:#Apps#Telegram.exe");
    }
}
