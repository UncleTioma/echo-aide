//! Start-menu / Desktop shortcuts and `%LOCALAPPDATA%\Programs` executables.

use std::path::{Path, PathBuf};

use echo_core::catalog::{base_name, ext_lower, parse_lnk_with, ProgramRaw, ShortcutRaw};

use super::sys::{decode_ansi, env_path, expand_env, sorted_dir};

fn shortcut_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let tail = r"Microsoft\Windows\Start Menu\Programs";
    if let Some(p) = env_path("ProgramData") {
        dirs.push(p.join(tail));
    }
    if let Some(p) = env_path("APPDATA") {
        dirs.push(p.join(tail));
    }
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    dirs.push(PathBuf::from(format!("{sys_drive}\\Users\\Public\\Desktop")));
    if let Some(p) = env_path("USERPROFILE") {
        let desktop = p.join("Desktop");
        if desktop.is_dir() {
            dirs.push(desktop);
        } else if let Some(k) = super::sys::known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop) {
            dirs.push(k); // Desktop moved to OneDrive
        }
    }
    dirs
}

fn walk(dir: &Path, out: &mut Vec<ShortcutRaw>) {
    for (name, is_dir) in sorted_dir(dir) {
        let path = dir.join(&name);
        if is_dir {
            walk(&path, out);
            continue;
        }
        let ext = ext_lower(&name);
        if ext == ".lnk" || ext == ".url" {
            let p = path.to_string_lossy().into_owned();
            let (target, icon) = if ext == ".lnk" { resolve(&path) } else { (None, None) };
            out.push(ShortcutRaw { path: p, target, icon });
        }
    }
}

/// Target exe (only when it exists) and the icon source of a `.lnk`.
fn resolve(path: &Path) -> (Option<String>, Option<String>) {
    let Ok(bytes) = std::fs::read(path) else { return (None, None) };
    let Some(info) = parse_lnk_with(&bytes, &decode_ansi) else { return (None, None) };
    let target = info
        .target
        // `%var%` targets come from the environment block, which the Go resolver never matched;
        // using them would drop shortcuts (Command Prompt) as duplicates of others.
        .filter(|t| !t.contains('%'))
        .map(|t| expand_env(&t))
        .filter(|t| ext_lower(t) == ".exe" && Path::new(t).is_file());
    let icon = info.icon_location.map(|i| expand_env(&i)).and_then(|i| {
        let file = i.rsplit_once(',').map_or(i.as_str(), |(a, _)| a).trim_matches('"').to_string();
        (!file.is_empty()).then_some(file)
    });
    (target, icon)
}

pub fn shortcuts() -> Vec<ShortcutRaw> {
    let mut out = Vec::new();
    for d in shortcut_dirs() {
        walk(&d, &mut out);
    }
    out
}

/// Executables directly in `Programs\<app>\` or `Programs\` (Go: depth 1 and 2 only).
pub fn programs() -> Vec<ProgramRaw> {
    let Some(base) = env_path("LOCALAPPDATA") else { return Vec::new() };
    let programs = base.join("Programs");
    let mut out = Vec::new();
    let is_exe = |n: &str| ext_lower(n) == ".exe";
    for (name, is_dir) in sorted_dir(&programs) {
        if is_dir {
            let sub = programs.join(&name);
            for (n, d) in sorted_dir(&sub) {
                if !d && is_exe(&n) {
                    out.push(ProgramRaw {
                        path: sub.join(&n).to_string_lossy().into_owned(),
                        file_name: base_name(&n).to_string(),
                    });
                }
            }
        } else if is_exe(&name) {
            out.push(ProgramRaw { path: programs.join(&name).to_string_lossy().into_owned(), file_name: name });
        }
    }
    out
}
