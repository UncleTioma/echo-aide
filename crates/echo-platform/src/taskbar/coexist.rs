//! Is the old Go Echo hiding the taskbar? Two Echoes must never do it at once.

use super::{Api, Res};
use echo_core::taskbar_state::{is_old_echo_path, parse_old_journal, OldEchoFacts, Snapshot};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    SYNCHRONIZATION_SYNCHRONIZE,
};

const OLD_BAR_MUTEX: &str = "Local\\EchoAssistant-BarActive\0";
/// Held by its main process for life (the name comes from the Wails framework).
const OLD_MAIN_MUTEX: &str = "wails-app-e9c1a5b0-8f32-4d76-9c4e-1b8a7f2e0391sim\0";
const OLD_RUN_ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";
const OLD_RUN_ONCE_VALUE: &str = "EchoAssistantTaskbarRestore";
const OLD_JOURNAL: &str = "taskbar_state.json";

/// Where the old Echo keeps its taskbar journal.
fn old_shell_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("EchoAssistant").join("shell"))
}

fn old_journal() -> Option<PathBuf> {
    old_shell_dir().map(|d| d.join(OLD_JOURNAL))
}

fn mutex_exists(name: &str) -> bool {
    let name: Vec<u16> = name.encode_utf16().collect();
    // SAFETY: NUL-terminated name; the handle is closed at once.
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(name.as_ptr())) } {
        Ok(h) => {
            // SAFETY: closing the handle we just opened.
            unsafe {
                let _ = CloseHandle(h);
            }
            true
        }
        Err(_) => false,
    }
}

fn old_echo_process_running() -> bool {
    // SAFETY: snapshot handle is closed below; entry is initialised with its size as the API requires.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok && !found {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case("echo.exe") {
                if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                    let mut buf = [0u16; 520];
                    let mut n = buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        p,
                        PROCESS_NAME_FORMAT(0),
                        windows::core::PWSTR(buf.as_mut_ptr()),
                        &mut n,
                    )
                    .is_ok()
                    {
                        found = is_old_echo_path(&String::from_utf16_lossy(&buf[..n as usize]));
                    }
                    let _ = CloseHandle(p);
                }
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

pub fn facts() -> OldEchoFacts {
    OldEchoFacts {
        bar_active: mutex_exists(OLD_BAR_MUTEX),
        journal_exists: old_journal().is_some_and(|p| p.exists()),
        process_running: old_echo_process_running(),
    }
}

/// Is the old Echo (its main process or its bar) alive in this session?
pub fn old_running() -> bool {
    mutex_exists(OLD_MAIN_MUTEX) || mutex_exists(OLD_BAR_MUTEX)
}

/// After its own update the old Echo is still leaving while we start. Waits until it is gone and its
/// guard has put the taskbar back; false when it is still there after `limit`.
pub fn wait_until_old_left(limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while old_running() {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Its guard outlives it by less than a second. A journal that stays is ours to act on.
    let end = Instant::now() + Duration::from_secs(2);
    while old_journal().is_some_and(|p| p.exists()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// The old Echo died with the taskbar hidden: give it back, nobody else will. True if there was
/// something to do. A dry run looks at nothing: the journal is the user's real one.
pub fn restore_after_old() -> Res<bool> {
    let Some(dir) = old_shell_dir().filter(|_| !super::dry_run() && !crate::quiet::quiet()) else {
        return Ok(false);
    };
    if old_running() || !restore_old(&dir, super::api_from_env().as_ref())? {
        return Ok(false);
    }
    // Its way back at the next sign-in; the program it names is gone.
    let _ = crate::install::reg_delete_value_hkcu(OLD_RUN_ONCE, OLD_RUN_ONCE_VALUE);
    Ok(true)
}

fn restore_old(dir: &Path, api: &dyn Api) -> Res<bool> {
    let journal = dir.join(OLD_JOURNAL);
    let text = match std::fs::read_to_string(&journal) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(format!("read the old journal: {e}")),
    };
    let window = dir.join("appbar.hwnd");
    if let Some(id) = std::fs::read_to_string(&window).ok().and_then(|t| t.trim().parse::<isize>().ok()) {
        if !crate::quiet::quiet() {
            crate::appbar::forget(id);
        }
    }
    // Better a visible default taskbar than a hidden one.
    let snap = parse_old_journal(&text)
        .unwrap_or(Snapshot { abm_state: 0, main_visible: true, secondary_visible: vec![] });
    api.restore(&snap)?;
    let _ = std::fs::remove_file(window);
    std::fs::remove_file(&journal).map_err(|e| format!("delete the old journal: {e}"))?;
    Ok(true)
}

/// The old Echo's "bar is active" mutex, held while we hide the taskbar: the old bar fails to start
/// while it exists and then touches nothing, which covers the order "new first, old second".
pub struct BarClaim(HANDLE);

impl Drop for BarClaim {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// `None` when another bar already holds it (or it cannot be created).
pub fn claim() -> Option<BarClaim> {
    let name: Vec<u16> = OLD_BAR_MUTEX.encode_utf16().collect();
    // SAFETY: NUL-terminated name that outlives the call.
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.ok()?;
    // SAFETY: read right after the call above on the same thread.
    let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let claim = BarClaim(handle);
    (!taken).then_some(claim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Fake(Arc<Mutex<Vec<Snapshot>>>, bool);

    impl Api for Fake {
        fn capture(&self) -> Res<Snapshot> {
            unreachable!()
        }
        fn hide(&self, _: &Snapshot) -> Res<()> {
            unreachable!()
        }
        fn rehide(&self) -> Res<()> {
            unreachable!()
        }
        fn restore(&self, s: &Snapshot) -> Res<()> {
            self.0.lock().unwrap().push(s.clone());
            self.1.then_some(()).ok_or_else(|| "explorer is down".into())
        }
    }

    #[test]
    fn a_taskbar_the_old_echo_left_hidden_comes_back() {
        let dir = std::env::temp_dir().join(format!("echo-old-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let journal = dir.join(OLD_JOURNAL);
        let calls = Arc::new(Mutex::new(Vec::new()));
        assert_eq!(restore_old(&dir, &Fake(calls.clone(), true)), Ok(false));

        std::fs::write(&journal, r#"{"version":1,"orig_state":2,"orig_visible":true,"appbar_hwnd":7}"#).unwrap();
        std::fs::write(dir.join("appbar.hwnd"), "7").unwrap();
        assert!(restore_old(&dir, &Fake(calls.clone(), false)).is_err());
        assert!(journal.exists(), "kept for another try");
        assert_eq!(restore_old(&dir, &Fake(calls.clone(), true)), Ok(true));
        assert_eq!(calls.lock().unwrap()[1], Snapshot { abm_state: 2, main_visible: true, secondary_visible: vec![] });
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);

        std::fs::write(&journal, "{").unwrap();
        assert_eq!(restore_old(&dir, &Fake(calls.clone(), true)), Ok(true));
        assert!(calls.lock().unwrap()[2].main_visible);
        let _ = std::fs::remove_dir_all(dir);
    }
}
