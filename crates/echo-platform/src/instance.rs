//! One Echo per user session (and per data dir), decided by a named mutex.

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};

/// Holds the mutex; dropping it lets the next copy become the first.
pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub enum Acquired {
    First(InstanceGuard),
    /// Another copy owns the mutex.
    Existing,
}

/// Whether some copy holds `key`; does not take it.
pub fn exists(key: &str) -> bool {
    let name: Vec<u16> = format!("Local\\Echo.Instance.{key}\0").encode_utf16().collect();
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

pub fn acquire(key: &str) -> windows::core::Result<Acquired> {
    let name: Vec<u16> = format!("Local\\Echo.Instance.{key}\0").encode_utf16().collect();
    // SAFETY: `name` is NUL-terminated and outlives the call.
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }?;
    // SAFETY: read right after the call above on the same thread.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: closing the handle we just got.
        unsafe {
            let _ = CloseHandle(handle);
        }
        return Ok(Acquired::Existing);
    }
    Ok(Acquired::First(InstanceGuard(handle)))
}
