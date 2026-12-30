//! Small Win32 helpers shared by capture, devices and playback.

use windows::core::{Result, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};

/// Initialises COM (MTA) for the current thread; no-op if the thread already has another mode.
pub struct ComGuard {
    owned: bool,
}

impl ComGuard {
    pub fn init() -> Result<Self> {
        // SAFETY: plain COM init on the calling thread, balanced by `CoUninitialize` in Drop.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Self { owned: false });
        }
        hr.ok()?;
        Ok(Self { owned: true })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: matches the successful CoInitializeEx in `init`.
            unsafe { CoUninitialize() };
        }
    }
}

/// Auto-reset event. Handles are process-wide kernel objects, so sharing across threads is fine.
pub struct Event(HANDLE);

// SAFETY: a kernel event handle may be used from any thread.
unsafe impl Send for Event {}
// SAFETY: SetEvent/ResetEvent are thread-safe.
unsafe impl Sync for Event {}

impl Event {
    pub fn new(manual_reset: bool) -> Result<Self> {
        // SAFETY: anonymous event, no security attributes.
        let h = unsafe { CreateEventW(None, manual_reset, false, None)? };
        Ok(Self(h))
    }

    pub fn handle(&self) -> HANDLE {
        self.0
    }

    pub fn set(&self) {
        // SAFETY: the handle is valid for the lifetime of `self`.
        let _ = unsafe { SetEvent(self.0) };
    }

    pub fn reset(&self) {
        // SAFETY: as above.
        let _ = unsafe { ResetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// QPC in 100 ns ticks: the unit WASAPI uses for packet timestamps.
pub fn qpc_now() -> u64 {
    let (mut c, mut f) = (0_i64, 0_i64);
    // SAFETY: out-pointers to locals.
    unsafe {
        let _ = QueryPerformanceCounter(&mut c);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    if f <= 0 {
        return 0;
    }
    (c as u128 * 10_000_000 / f as u128) as u64
}

/// Reads and frees a CoTaskMem wide string.
pub fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: `p` came from a COM call that allocates with CoTaskMemAlloc and NUL-terminates.
    let s = unsafe { p.to_string() }.unwrap_or_default();
    // SAFETY: freeing the buffer we just copied.
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s
}

/// Free bytes available to the caller on the volume containing `path`.
pub fn free_disk_bytes(path: &std::path::Path) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free = 0_u64;
    // SAFETY: `wide` is NUL-terminated and outlives the call; `free` is a valid out-pointer.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free), None, None) }
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(free)
}
