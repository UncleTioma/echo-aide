//! Text output for a binary built with `windows_subsystem = "windows"`.

use std::fs::OpenOptions;
use std::io::Write;
use windows::Win32::System::Console::{
    AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
};

/// Prints `text` where the user started us: a redirected/piped handle if there is one,
/// else the console of the parent process (cmd, PowerShell, Windows Terminal).
pub fn print(text: &str, to_stderr: bool) {
    let which = if to_stderr { STD_ERROR_HANDLE } else { STD_OUTPUT_HANDLE };
    // SAFETY: GetStdHandle only reads the process's standard handle table.
    let handle = unsafe { GetStdHandle(which) };
    let usable = matches!(handle, Ok(h) if !h.is_invalid() && !h.0.is_null());
    if usable {
        let _ = if to_stderr {
            std::io::stderr().write_all(text.as_bytes())
        } else {
            std::io::stdout().write_all(text.as_bytes())
        };
        return;
    }
    // SAFETY: no pointers involved; fails harmlessly when there is no parent console.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return;
    }
    if let Ok(mut con) = OpenOptions::new().write(true).open("CONOUT$") {
        let _ = con.write_all(text.as_bytes());
    }
}
