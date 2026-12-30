//! Shell actions for app context menu items: launch jump item, run as admin, open file location, close windows.

use crate::icons::lnk::expand_env;
use crate::windows::{actions, pcwstr, wide};
use ::windows::core::{w, PCWSTR};
use ::windows::Win32::UI::Shell::ShellExecuteW;
use ::windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use echo_core::app_menu::JumpListItem;
use echo_core::apps::WindowId;
use std::path::Path;

fn shell_execute(verb: PCWSTR, file: &str, args: Option<&str>, dir: Option<&str>) -> bool {
    let file = expand_env(file.trim());
    if file.is_empty() {
        return false;
    }
    if crate::quiet::quiet() {
        // SAFETY: both callers pass a static NUL-terminated verb.
        let verb = unsafe { verb.to_string() }.unwrap_or_default();
        crate::quiet::blocked(&verb, &file, args.unwrap_or_default());
        return true;
    }
    let file_w = wide(&file);
    let args_w = args.map(str::trim).filter(|s| !s.is_empty()).map(expand_env).map(|s| wide(&s));
    let dir_w = dir.map(str::trim).filter(|s| !s.is_empty()).map(expand_env).map(|s| wide(&s));
    let args_ptr = args_w.as_deref().map_or(PCWSTR::null(), pcwstr);
    let dir_ptr = dir_w.as_deref().map_or(PCWSTR::null(), pcwstr);
    // SAFETY: every non-null PCWSTR points to a NUL-terminated Vec<u16> alive during the call.
    let res = unsafe { ShellExecuteW(None, verb, pcwstr(&file_w), args_ptr, dir_ptr, SW_SHOWNORMAL) };
    res.0 as isize > 32
}

/// Launches a jump list entry (task, pinned item, or recent file).
pub fn launch_jump_item(item: &JumpListItem) -> bool {
    shell_execute(w!("open"), &item.target, Some(item.args.as_str()), Some(item.work_dir.as_str()))
}

/// Starts a program or shortcut elevated via UAC (`ShellExecuteW` `"runas"`).
pub fn run_as_admin(target: &str, args: Option<&str>, work_dir: Option<&str>) -> bool {
    shell_execute(w!("runas"), target, args, work_dir)
}

/// Resolves `.lnk` shortcuts when possible and formats `/select,"<path>"` for Explorer.
pub(crate) fn select_args_for_location(path: &str, lnk_target: Option<&str>) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.contains('"') {
        return None;
    }
    let chosen = match lnk_target {
        Some(t) if !t.trim().is_empty() && !t.trim().contains('"') => t.trim(),
        _ => trimmed,
    };
    Some(format!("/select,\"{chosen}\""))
}

/// Opens Windows Explorer with the executable or shortcut file selected.
pub fn open_file_location(path: &str) -> bool {
    let expanded = expand_env(path.trim());
    if expanded.is_empty() {
        return false;
    }
    let lnk_target = if expanded.to_ascii_lowercase().ends_with(".lnk") {
        crate::icons::lnk::read(Path::new(&expanded))
            .map(|info| info.target)
            .filter(|t| !t.is_empty() && Path::new(t).exists())
    } else {
        None
    };
    let Some(args) = select_args_for_location(&expanded, lnk_target.as_deref()) else {
        return false;
    };
    let target = lnk_target.as_deref().unwrap_or(&expanded);
    if !Path::new(target).exists() {
        return false;
    }
    shell_execute(w!("open"), "explorer.exe", Some(&args), None)
}

/// Requests each window in `windows` to close (`WM_SYSCOMMAND` `SC_CLOSE`); returns how many posts succeeded.
pub fn close_windows(windows: &[WindowId]) -> usize {
    windows.iter().filter(|&&id| actions::close(id)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_args_prefers_resolved_lnk_target_and_rejects_quotes() {
        assert_eq!(
            select_args_for_location(r"C:\Users\A\App.lnk", Some(r"C:\Program Files\App\app.exe")),
            Some("/select,\"C:\\Program Files\\App\\app.exe\"".into())
        );
        assert_eq!(select_args_for_location(r"C:\Apps\tool.exe", None), Some("/select,\"C:\\Apps\\tool.exe\"".into()));
        assert_eq!(select_args_for_location("", None), None);
        assert_eq!(select_args_for_location("C:\\bad\"path.exe", None), None);
    }
}
