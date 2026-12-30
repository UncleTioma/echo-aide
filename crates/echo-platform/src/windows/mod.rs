//! Top-level windows for the app buttons: enumerate, describe, watch, act. Draws nothing.
//!
//! Inside this module `::windows` is always the Windows API crate (this module shadows the name).

pub mod actions;
pub mod fullscreen;
pub mod info;
pub mod pins;
pub mod watcher;

use ::windows::core::PCWSTR;
use ::windows::Win32::Foundation::{CloseHandle, HANDLE};
use ::windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use ::windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use std::cell::Cell;

/// NUL-terminated UTF-16.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn pcwstr(v: &[u16]) -> PCWSTR {
    PCWSTR(v.as_ptr())
}

/// Text of a UTF-16 buffer up to the first NUL.
pub(crate) fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

thread_local! {
    static COM_READY: Cell<bool> = const { Cell::new(false) };
}

/// Initialises COM (apartment) once for the calling thread. Never uninitialised: the threads that
/// call this live as long as the process or end together with their COM objects.
pub fn ensure_com() {
    COM_READY.with(|c| {
        if !c.get() {
            // SAFETY: plain call; a repeated or mismatched mode result is harmless here.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            c.set(true);
        }
    });
}

/// A process handle closed on drop.
pub(crate) struct Process(pub HANDLE);

impl Process {
    /// Opens with the least access that still answers path and package questions.
    pub fn open(pid: u32) -> Option<Process> {
        // SAFETY: plain call; the handle is owned by the returned value.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().map(Process)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Milliseconds since 1601 (FILETIME scale); the same scale as process start times.
pub fn now_ms() -> u64 {
    // SAFETY: no arguments, returns by value.
    let ft = unsafe { ::windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    filetime_ms(ft.dwLowDateTime, ft.dwHighDateTime)
}

pub(crate) fn filetime_ms(lo: u32, hi: u32) -> u64 {
    ((u64::from(hi) << 32) | u64::from(lo)) / 10_000
}
