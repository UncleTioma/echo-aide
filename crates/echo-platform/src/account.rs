//! The account's friendly display name; never persisted by the hub.
use windows::core::PWSTR;
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};

pub fn display_name() -> String {
    if crate::quiet::quiet() {
        return String::new();
    }
    let mut buffer = vec![0u16; 256];
    let mut size = buffer.len() as u32;
    // SAFETY: writable UTF-16 buffer and its capacity remain valid for this call.
    let first = unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buffer.as_mut_ptr())), &mut size) };
    if !first {
        if size <= buffer.len() as u32 || size > 32768 {
            return String::new();
        }
        buffer.resize(size as usize, 0);
        // SAFETY: resized buffer has the requested capacity, and size points to a live u32.
        if !unsafe { GetUserNameExW(NameDisplay, Some(PWSTR(buffer.as_mut_ptr())), &mut size) } {
            return String::new();
        }
    }
    let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}
