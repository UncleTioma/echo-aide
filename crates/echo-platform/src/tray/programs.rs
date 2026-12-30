//! What Echo's own small menu does for a tray program that does not answer its icon.

use std::collections::HashSet;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindow, GetWindowRect, IsWindowVisible, ShowWindowAsync, GW_OWNER, SW_SHOW,
};

use crate::windows::{actions, info};

/// Smaller windows are helpers, not the program's main one.
const MIN_WINDOW: i64 = 100;

fn pids_of(exe: &str) -> HashSet<u32> {
    let mut out = HashSet::new();
    if exe.is_empty() {
        return out;
    }
    // SAFETY: the snapshot is walked with a sized entry and closed once.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            let pid = entry.th32ProcessID;
            if info::process_image_path(pid).is_some_and(|p| p.eq_ignore_ascii_case(exe)) {
                out.insert(pid);
            }
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

/// The biggest titled window of these processes, hidden ones included.
fn main_window(pids: &HashSet<u32>) -> Option<u64> {
    info::enum_top_level()
        .into_iter()
        .filter(|&w| pids.contains(&info::window_pid(w)))
        .filter(|&w| {
            // SAFETY: plain query; an error means "no owner".
            unsafe { GetWindow(info::hwnd(w), GW_OWNER) }.map_or(true, |o| o.is_invalid())
        })
        .filter(|&w| !info::title(w).trim().is_empty())
        .filter_map(|w| {
            let mut r = Default::default();
            // SAFETY: valid out pointer.
            unsafe { GetWindowRect(info::hwnd(w), &mut r) }.ok()?;
            let (width, height) = (i64::from(r.right - r.left), i64::from(r.bottom - r.top));
            // A minimized window is parked off screen with a small size.
            let big = width >= MIN_WINDOW && height >= MIN_WINDOW;
            (big || info::is_minimized(w)).then_some((w, width * height))
        })
        .max_by_key(|&(_, area)| area)
        .map(|(w, _)| w)
}

/// Shows the program's window, hidden or not; starts the program when it has none.
pub fn open_program(exe: &str) -> Result<(), String> {
    if exe.is_empty() {
        return Err("the program is not known".into());
    }
    if crate::quiet::quiet() {
        crate::quiet::blocked("open tray program", exe, "");
        return Ok(());
    }
    if let Some(w) = main_window(&pids_of(exe)) {
        // SAFETY: asks for a window of another process to be shown, without waiting for it.
        unsafe {
            if !IsWindowVisible(info::hwnd(w)).as_bool() {
                let _ = ShowWindowAsync(info::hwnd(w), SW_SHOW);
            }
        }
        if actions::activate(w) {
            return Ok(());
        }
    }
    crate::launcher::open(exe, "", None, false).map_err(|e| e.to_string())
}

/// Ends every process of the program: those that live in the tray ignore a request to close.
/// Only on the user's explicit choice in the menu.
pub fn quit_program(exe: &str) -> Result<(), String> {
    let same = |path: Option<String>| path.is_some_and(|p| p.eq_ignore_ascii_case(exe));
    if same(info::process_image_path(std::process::id())) {
        // Echo itself leaves properly and puts the taskbar back.
        crate::msgwin::request_quit(0);
        return Ok(());
    }
    if same(info::process_image_path(crate::taskbar::explorer::explorer_pid())) {
        return Err("Explorer is the desktop itself".into());
    }
    if crate::quiet::quiet() {
        crate::quiet::blocked("quit tray program", exe, "");
        return Ok(());
    }
    end(&pids_of(exe))
}

fn end(pids: &HashSet<u32>) -> Result<(), String> {
    let mut failed = Ok(());
    for &pid in pids {
        // SAFETY: the handle is ours and closed once.
        let ended = unsafe {
            OpenProcess(PROCESS_TERMINATE, false, pid).and_then(|h| {
                let r = TerminateProcess(h, 0);
                let _ = CloseHandle(h);
                r
            })
        };
        if let Err(e) = ended {
            failed = Err(e.to_string());
        }
    }
    failed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quitting_ends_every_process_of_that_exe_and_no_other() {
        // `timeout` refuses a redirected input; `ping` just runs.
        let system = std::env::var("SystemRoot").unwrap() + r"\System32\PING.EXE";
        let dir = std::env::temp_dir().join(format!("echo-quit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("quit-me.exe");
        std::fs::copy(&system, &exe).unwrap();
        let run = |exe: &std::path::Path| {
            let mut c = std::process::Command::new(exe);
            c.args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        };
        let (mut a, mut b, mut other) = (run(&exe), run(&exe), run(std::path::Path::new(&system)));
        let pids = pids_of(&exe.to_string_lossy().to_uppercase());
        assert_eq!(pids, HashSet::from([a.id(), b.id()]));
        end(&pids).unwrap();
        a.wait().unwrap();
        b.wait().unwrap();
        assert!(other.try_wait().unwrap().is_none());
        other.kill().unwrap();
        let _ = other.wait();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(pids_of("").is_empty());
    }
}
