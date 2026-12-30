//! Calls into Explorer. Never run these on the UI thread: `SHAppBarMessage` has no timeout of its
//! own, so a hung Explorer blocks the caller. Windows are probed with `SendMessageTimeoutW` first.

use super::{Api, Res};
use echo_core::taskbar_state::{is_shell_experience, Snapshot, ABS_AUTOHIDE};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetShellWindow, GetWindowThreadProcessId, IsWindowVisible, SendMessageTimeoutW, ShowWindow,
    SMTO_ABORTIFHUNG, SW_HIDE, SW_SHOWNA, WM_NULL,
};

const PROBE_TIMEOUT_MS: u32 = 1500;

pub struct RealApi;

/// Explorer's taskbars (never a `Shell_TrayWnd` of a tray widget, ours or another Echo process's).
struct Taskbars {
    main: Option<HWND>,
    secondary: Vec<HWND>,
}

fn find_all(class: PCWSTR) -> Vec<HWND> {
    // SAFETY: plain query calls; `class` points to a static literal.
    let me = unsafe { GetCurrentProcessId() };
    let shell = explorer_pid();
    let mut out = Vec::new();
    let mut prev: Option<HWND> = None;
    // A real desktop has a handful at most; the cap protects against a broken enumeration.
    for _ in 0..64 {
        // SAFETY: see above.
        let Ok(h) = (unsafe { FindWindowExW(None, prev, class, PCWSTR::null()) }) else { break };
        prev = Some(h);
        let mut pid = 0u32;
        // SAFETY: `pid` is a valid out pointer for the call.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        // The guard and `--restore` run beside a live Echo, so "not ours" alone is not enough.
        if pid != me && (shell == 0 || pid == shell) {
            out.push(h);
        }
    }
    out
}

/// The process that owns the desktop (Explorer), or 0 when there is none.
pub(crate) fn explorer_pid() -> u32 {
    let mut pid = 0u32;
    // SAFETY: query calls; `pid` is a valid out pointer.
    unsafe {
        let shell = GetShellWindow();
        if !shell.is_invalid() {
            GetWindowThreadProcessId(shell, Some(&mut pid));
        }
    }
    pid
}

fn taskbars() -> Taskbars {
    Taskbars { main: find_all(w!("Shell_TrayWnd")).first().copied(), secondary: find_all(w!("Shell_SecondaryTrayWnd")) }
}

/// Explorer's taskbar window, or 0: another one means another Explorer.
pub(crate) fn main_tray() -> isize {
    taskbars().main.map_or(0, |h| h.0 as isize)
}

fn responsive(h: HWND) -> bool {
    // SAFETY: WM_NULL carries no pointers; the call times out by itself.
    let r = unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, PROBE_TIMEOUT_MS, None) };
    r.0 != 0
}

fn visible(h: HWND) -> bool {
    // SAFETY: query only.
    unsafe { IsWindowVisible(h) }.as_bool()
}

fn set_visible(h: HWND, show: bool) {
    // SAFETY: ShowWindow on a window of another process is allowed; the result is the old state.
    unsafe {
        let _ = ShowWindow(h, if show { SW_SHOWNA } else { SW_HIDE });
    }
}

fn appbar(msg: u32, main: HWND, lparam: isize) -> usize {
    let mut d = APPBARDATA {
        cbSize: std::mem::size_of::<APPBARDATA>() as u32,
        hWnd: main,
        lParam: LPARAM(lparam),
        ..Default::default()
    };
    // The call goes to the first `Shell_TrayWnd`; if that is our tray widget's, it hands it on.
    // SAFETY: `d` is a valid APPBARDATA for the duration of the call.
    unsafe { SHAppBarMessage(msg, &mut d) }
}

fn main_alive() -> Res<HWND> {
    let main = taskbars().main.ok_or_else(|| "Shell_TrayWnd not found (Explorer is down?)".to_string())?;
    if !responsive(main) {
        return Err("Shell_TrayWnd does not answer".into());
    }
    Ok(main)
}

impl Api for RealApi {
    fn capture(&self) -> Res<Snapshot> {
        let main = main_alive()?;
        let tb = taskbars();
        Ok(Snapshot {
            abm_state: appbar(ABM_GETSTATE, main, 0) as u32,
            main_visible: visible(main),
            secondary_visible: tb.secondary.iter().map(|h| visible(*h)).collect(),
        })
    }

    fn hide(&self, snap: &Snapshot) -> Res<()> {
        let main = main_alive()?;
        appbar(ABM_SETSTATE, main, snap.hidden_state() as isize);
        hide_windows();
        Ok(())
    }

    fn rehide(&self) -> Res<()> {
        let main = main_alive()?;
        let now = appbar(ABM_GETSTATE, main, 0) as u32;
        if now & ABS_AUTOHIDE == 0 {
            appbar(ABM_SETSTATE, main, (now | ABS_AUTOHIDE) as isize);
        }
        hide_windows();
        Ok(())
    }

    fn shown(&self) -> bool {
        let tb = taskbars();
        tb.main.into_iter().chain(tb.secondary).any(visible)
    }

    fn flyout_in_front(&self) -> bool {
        let front = crate::windows::info::foreground();
        if front == 0 {
            return false;
        }
        use crate::windows::info::{process_image_path, window_pid};
        process_image_path(window_pid(front)).is_some_and(|exe| is_shell_experience(&exe))
    }

    fn restore(&self, snap: &Snapshot) -> Res<()> {
        let main = main_alive()?;
        appbar(ABM_SETSTATE, main, snap.abm_state as isize);
        set_visible(main, snap.main_visible);
        let tb = taskbars();
        for (h, show) in tb.secondary.iter().zip(snap.secondary_plan(tb.secondary.len())) {
            if responsive(*h) {
                set_visible(*h, show);
            }
        }
        Ok(())
    }
}

fn hide_windows() {
    let tb = taskbars();
    for h in tb.main.into_iter().chain(tb.secondary) {
        if visible(h) && responsive(h) {
            set_visible(h, false);
        }
    }
}

/// Logs what it would do and keeps a fake taskbar in memory; the journal and the guard are real.
pub struct DryRunApi;

impl Api for DryRunApi {
    fn capture(&self) -> Res<Snapshot> {
        echo_log("dry-run: capture (pretending: state 0, main visible, one secondary visible)");
        Ok(Snapshot { abm_state: 0, main_visible: true, secondary_visible: vec![true] })
    }
    fn hide(&self, snap: &Snapshot) -> Res<()> {
        echo_log(&format!("dry-run: would set state {} and hide taskbar windows", snap.hidden_state()));
        Ok(())
    }
    fn rehide(&self) -> Res<()> {
        echo_log("dry-run: would hide taskbar windows again");
        Ok(())
    }
    fn restore(&self, snap: &Snapshot) -> Res<()> {
        echo_log(&format!("dry-run: would restore {}", snap.to_text().replace('\n', " | ")));
        Ok(())
    }
}

/// Plain `info!`; the guard has no logger, so it goes through `guard::glog` when one is installed there.
fn echo_log(msg: &str) {
    crate::info!("{msg}");
    super::guard::guard_note(msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read-only: needs a running Explorer, so it is not part of the default run.
    #[test]
    #[ignore = "reads the real taskbar; run with --ignored on a desktop"]
    fn real_capture_reads_the_taskbar() {
        let s = RealApi.capture().expect("Explorer taskbar");
        println!("captured: {s:?}");
        assert!(echo_core::taskbar_state::Snapshot::parse(&s.to_text()).is_some());
    }
}
