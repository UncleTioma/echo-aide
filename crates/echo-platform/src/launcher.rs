//! Shell result actions, executed by the Spotlight worker rather than the UI thread.
use crate::windows::{info, watcher::Change};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use windows::{
    core::{Result, PCWSTR},
    Win32::UI::{
        Shell::{
            SHOpenWithDialog, ShellExecuteExW, ShellExecuteW, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO,
            SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};
struct Pending {
    until: Instant,
    keys: u64,
    foreground: u64,
    old: Vec<u64>,
    pointer: windows::Win32::Foundation::POINT,
    input: u32,
}
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
fn last_input() -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
    // SAFETY: valid, sized output structure; no input is consumed.
    let _ = unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

/// Arm before handing the request to the shell. No poll or timer survives the launch.
pub fn begin_handoff() {
    if crate::quiet::quiet() {
        return;
    }
    let mut pointer = Default::default();
    // SAFETY: valid out pointer; no input or focus is changed.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pointer) };
    if let Ok(mut pending) = PENDING.lock() {
        *pending = Some(Pending {
            until: Instant::now() + Duration::from_secs(4),
            keys: crate::keys::epoch(),
            foreground: info::foreground(),
            old: info::enum_top_level(),
            pointer,
            input: last_input(),
        });
    }
}
/// Runs on the existing window metadata worker, never inside the hook callback.
pub fn window_changed(change: Change) {
    let Ok(mut pending) = PENDING.lock() else {
        return;
    };
    let Some(p) = pending.as_ref() else {
        return;
    };
    let mut pointer = Default::default();
    // SAFETY: plain cursor query into a valid buffer.
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pointer) };
    if Instant::now() > p.until
        || crate::keys::epoch() != p.keys
        || pointer != p.pointer
        || (!crate::keys::active() && last_input() != p.input)
    {
        *pending = None;
        return;
    }
    let candidate = match change {
        Change::Window { event: echo_core::apps::WindowEvent::Shown, hwnd } if !p.old.contains(&hwnd) => Some(hwnd),
        Change::Flash { hwnd, on: true } => Some(hwnd),
        _ => None,
    };
    let foreground = info::foreground();
    if let Some(hwnd) = candidate {
        if foreground != p.foreground && foreground != hwnd {
            *pending = None;
            return;
        }
        if info::facts(hwnd).is_some_and(|f| f.visible && !f.tool_window)
            && info::window_pid(hwnd) != std::process::id()
        {
            crate::windows::actions::activate(hwnd);
            *pending = None;
        }
    } else if foreground != p.foreground {
        *pending = None;
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn open(target: &str, args: &str, cwd: Option<&str>, admin: bool) -> Result<()> {
    if crate::quiet::quiet() {
        crate::quiet::blocked(if admin { "runas" } else { "open" }, target, args);
        return Ok(());
    }
    crate::windows::ensure_com();
    let shortcut = if admin && target.to_ascii_lowercase().ends_with(".lnk") {
        crate::icons::lnk::read(std::path::Path::new(target)).filter(|link| !link.target.is_empty())
    } else {
        None
    };
    let target = shortcut.as_ref().map_or(target, |link| link.target.as_str());
    let combined = shortcut.as_ref().map(|link| format!("{} {}", link.arguments, args));
    let args = combined.as_deref().unwrap_or(args).trim();
    begin_handoff();
    let (target, args, verb) = (wide(target), wide(args), wide(if admin { "runas" } else { "open" }));
    let cwd = cwd.map(wide);
    // SAFETY: all strings are terminated and live through the synchronous shell call.
    let r = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR(args.as_ptr()),
            cwd.as_ref().map_or(PCWSTR::null(), |w| PCWSTR(w.as_ptr())),
            SW_SHOWNORMAL,
        )
    };
    if r.0 as isize <= 32 {
        Err(windows::core::Error::from_thread())
    } else {
        Ok(())
    }
}
/// Opens a picture in the program Windows edits pictures with.
pub fn edit(path: &str) -> Result<()> {
    if crate::quiet::quiet() {
        crate::quiet::blocked("edit", path, "");
        return Ok(());
    }
    crate::windows::ensure_com();
    begin_handoff();
    let target = wide(path);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // Without the verb Windows would show a message of its own.
        fMask: SEE_MASK_FLAG_NO_UI,
        lpVerb: windows::core::w!("edit"),
        lpFile: PCWSTR(target.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: a sized structure whose strings live through the synchronous call.
    unsafe { ShellExecuteExW(&mut info) }.or_else(|_| open("mspaint.exe", &format!("\"{path}\""), None, false))
}
pub fn reveal(path: &str) -> Result<()> {
    open("explorer.exe", &format!("/select,\"{path}\""), None, false)
}
pub fn open_with(path: &str) -> Result<()> {
    if crate::quiet::quiet() {
        crate::quiet::blocked("openas", path, "");
        return Ok(());
    }
    crate::windows::ensure_com();
    let path = wide(path);
    // SAFETY: OPENASINFO borrows the terminated path for this call only.
    unsafe {
        SHOpenWithDialog(
            None,
            &OPENASINFO {
                pcszFile: PCWSTR(path.as_ptr()),
                pcszClass: PCWSTR::null(),
                oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shell would fail on a missing file, so success shows it was never asked.
    #[test]
    fn a_test_binary_never_reaches_the_shell() {
        assert!(open(r"Z:\echo-test-missing\nothing.exe", "", None, false).is_ok());
        assert!(reveal(r"Z:\echo-test-missing\nothing.txt").is_ok());
        assert!(open_with(r"Z:\echo-test-missing\nothing.txt").is_ok());
    }
}
