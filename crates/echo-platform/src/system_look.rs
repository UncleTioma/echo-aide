//! Reads the Windows accessibility look settings.

use std::ffi::c_void;

use echo_core::appearance::{rgb_from_colorref, SystemColors, SystemLook};
use windows::core::BOOL;
use windows::Win32::Graphics::Gdi::{
    GetSysColor, COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
    COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_ACTION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// # Safety
/// `out` must be the structure that `action` fills, `size` as that action expects it.
unsafe fn query(action: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, out: *mut c_void) -> bool {
    // SAFETY: guaranteed by the caller.
    unsafe { SystemParametersInfoW(action, size, Some(out), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()
}

fn color(index: SYS_COLOR_INDEX) -> u32 {
    // SAFETY: plain call with a valid index.
    rgb_from_colorref(unsafe { GetSysColor(index) })
}

/// The settings as they are now; a failed query keeps the ordinary look.
pub fn read() -> SystemLook {
    let mut animations = BOOL(1);
    // SAFETY: this action fills a BOOL.
    let ok = unsafe { query(SPI_GETCLIENTAREAANIMATION, 0, (&mut animations as *mut BOOL).cast()) };
    let size = std::mem::size_of::<HIGHCONTRASTW>() as u32;
    let mut hc = HIGHCONTRASTW { cbSize: size, ..Default::default() };
    // SAFETY: this action fills a HIGHCONTRASTW that carries its size.
    let hc_ok = unsafe { query(SPI_GETHIGHCONTRAST, size, (&mut hc as *mut HIGHCONTRASTW).cast()) };
    let high_contrast = (hc_ok && hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0).then(|| SystemColors {
        window: color(COLOR_WINDOW),
        window_text: color(COLOR_WINDOWTEXT),
        highlight: color(COLOR_HIGHLIGHT),
        highlight_text: color(COLOR_HIGHLIGHTTEXT),
        button_face: color(COLOR_BTNFACE),
        button_text: color(COLOR_BTNTEXT),
        gray_text: color(COLOR_GRAYTEXT),
    });
    SystemLook { animations: !ok || animations.as_bool(), high_contrast }
}
