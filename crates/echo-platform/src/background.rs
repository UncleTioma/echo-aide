//! Work that must not be felt.

use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};

/// Gives the calling thread low CPU, disk and memory priority until it ends.
pub fn this_thread() {
    // SAFETY: changes the priority of the current thread only.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}
