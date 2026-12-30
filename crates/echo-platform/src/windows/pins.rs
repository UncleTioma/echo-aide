//! The programs pinned to the Windows taskbar: the `User Pinned\TaskBar` shortcuts, ordered by the
//! Explorer `Taskband` blob (read only). Call again when [`sources`] changes.

use super::info::aumid_display_name;
use super::{pcwstr, wide};
use crate::icons::lnk;
use ::windows::Win32::Foundation::ERROR_SUCCESS;
use ::windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
use echo_core::apps::{order_pins, parse_pinned_order, Identity, PinSources, PinnedApp};
use std::ffi::c_void;
use std::path::PathBuf;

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
