//! The programs pinned to the Windows taskbar: the `User Pinned\TaskBar` shortcuts, ordered by the
//! Explorer `Taskband` blob (read only). Call again when [`sources`] changes.

use super::info::{aumid_display_name, file_description};
use super::{pcwstr, wide};
use crate::icons::lnk;
use ::windows::Win32::Foundation::ERROR_SUCCESS;
use ::windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
use echo_core::app_menu::PinTarget;
use echo_core::apps::{order_pins, parse_pinned_order, Identity, PinSources, PinnedApp};
use echo_core::catalog::ext_lower;
use std::ffi::c_void;
use std::path::{Path, PathBuf};

fn pinned_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"))
}

fn taskband_value(name: &str) -> Option<Vec<u8>> {
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Taskband");
    let value = wide(name);
    let mut len = 0u32;
    // SAFETY: first call asks for the size, the second fills a buffer of that size.
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, pcwstr(&key), pcwstr(&value), RRF_RT_REG_BINARY, None, None, Some(&mut len))
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut data = vec![0u8; len as usize];
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            pcwstr(&key),
            pcwstr(&value),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr() as *mut c_void),
            Some(&mut len),
        );
        data.truncate(len as usize);
        (r == ERROR_SUCCESS).then_some(data)
    }
}

/// Cheap snapshot of everything the pinned list depends on.
pub fn sources() -> PinSources {
    let mut src = PinSources::default();
    for v in ["FavoritesResolve", "Favorites"] {
        if let Some(b) = taskband_value(v) {
            src.order.extend(b);
        }
    }
    let Some(entries) = pinned_dir().and_then(|d| std::fs::read_dir(d).ok()) else { return src };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.to_lowercase().ends_with(".lnk") {
            continue;
        }
        let modified = e
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos() as u64);
        src.links.insert(name, modified);
    }
    src
}

/// Builds the ordered pinned list from a snapshot.
pub fn load(src: &PinSources) -> Vec<PinnedApp> {
    let dir = pinned_dir().unwrap_or_default();
    let mut names: Vec<&String> = src.links.keys().collect();
    names.sort();
    let mut pins = Vec::with_capacity(names.len());
    for name in names {
        let path = dir.join(name);
        let info = lnk::read(&path).unwrap_or_default();
        let full = path.to_string_lossy().into_owned();
        // Unreadable shortcut: keep it clickable so that the launch error is visible.
        let exe = if info.target.is_empty() && info.aumid.is_empty() { full.clone() } else { info.target };
        pins.push(PinnedApp {
            identity: Identity { exe_path: exe, aumid: info.aumid, ..Default::default() },
            name: name[..name.len() - 4].to_string(),
            launch_target: full,
        });
    }
    let mut pins = order_pins(&pins, &parse_pinned_order(&src.order));
    for p in &mut pins {
        // Store pins created from the order blob have no name yet.
        if !p.identity.aumid.is_empty() && p.name == p.identity.aumid {
            let n = aumid_display_name(&p.identity.aumid);
            if !n.is_empty() {
                p.name = n;
            }
        }
    }
    pins
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Resolves an `.exe` or `.lnk` file on disk into a [`PinTarget`] matching running windows.
pub fn pin_from_file(path: &Path) -> Option<PinTarget> {
    if !path.is_file() {
        return None;
    }
    let full = path.to_string_lossy().into_owned();
    match ext_lower(&full).as_str() {
        ".lnk" => {
            let info = lnk::read(path).unwrap_or_default();
            let exe = if info.target.is_empty() && info.aumid.is_empty() { full.clone() } else { info.target };
            let mut name = stem(path);
            if name.is_empty() && !info.aumid.is_empty() {
                name = aumid_display_name(&info.aumid);
            }
            if name.is_empty() {
                name = full.clone();
            }
            Some(PinTarget {
                identity: Identity { exe_path: exe, aumid: info.aumid, ..Default::default() },
                name,
                launch_target: full,
            })
        }
        ".exe" => {
            let desc = file_description(&full);
            let name = if !desc.is_empty() { desc } else { stem(path) };
            Some(PinTarget {
                identity: Identity { exe_path: full.clone(), ..Default::default() },
                name,
                launch_target: full,
            })
        }
        _ => None,
    }
}

/// Resolves a Spotlight target (`.exe`, `.lnk`, or `shell:AppsFolder\<id>`) into a [`PinTarget`].
pub fn pin_from_target(target: &str, name_hint: &str) -> Option<PinTarget> {
    let trimmed = target.trim();
    if trimmed.get(..17).is_some_and(|p| p.eq_ignore_ascii_case(r"shell:AppsFolder\")) {
        let app_id = trimmed[17..].trim();
        if app_id.is_empty() {
            return None;
        }
        let identity = if app_id.contains('!') {
            Identity { aumid: app_id.to_string(), ..Default::default() }
        } else {
            let exe_path = crate::icons::shell::desktop_app(trimmed).unwrap_or_default();
            let aumid =
                if !app_id.contains('\\') && !app_id.starts_with('{') { app_id.to_string() } else { String::new() };
            Identity { exe_path, aumid, ..Default::default() }
        };
        if identity.key().is_empty() {
            return None;
        }
        let name = if !name_hint.trim().is_empty() {
            name_hint.trim().to_string()
        } else {
            let n = aumid_display_name(app_id);
            if n.is_empty() {
                app_id.to_string()
            } else {
                n
            }
        };
        return Some(PinTarget { identity, name, launch_target: format!(r"shell:AppsFolder\{app_id}") });
    }
    let mut pin = pin_from_file(Path::new(trimmed))?;
    if !name_hint.trim().is_empty() {
        pin.name = name_hint.trim().to_string();
    }
    Some(pin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_from_file_accepts_exe_and_rejects_other_files() {
        let dir = std::env::temp_dir().join(format!("echo-pins-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("app.exe");
        let txt = dir.join("note.txt");
        let sub = dir.join("folder.exe");
        std::fs::write(&exe, b"").unwrap();
        std::fs::write(&txt, b"").unwrap();
        std::fs::create_dir_all(&sub).unwrap();

        let pin = pin_from_file(&exe).expect("exe file");
        assert_eq!(pin.identity.exe_path, exe.to_string_lossy());
        assert_eq!(pin.launch_target, exe.to_string_lossy());
        assert_eq!(pin_from_file(&txt), None);
        assert_eq!(pin_from_file(&sub), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pin_from_target_supports_store_aumid() {
        let target = r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
        let pin = pin_from_target(target, "Calculator").expect("store app");
        assert_eq!(pin.identity.aumid, "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        assert_eq!(pin.name, "Calculator");
        assert_eq!(pin.launch_target, target);
    }
}
