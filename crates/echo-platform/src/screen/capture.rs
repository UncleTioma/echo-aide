use std::ffi::c_void;

use echo_core::screen_side::Rect;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_HWNDNEXT, SM_CXSCREEN, SM_CXVIRTUALSCREEN,
    SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WS_EX_TOOLWINDOW,
};

use crate::monitors::{self, Monitor};
use crate::screen::rect;
use crate::screen::types::{pixel_byte_len, CaptureOptions, CapturedImage, ScreenData, ScreenError};

const MAX_CAPTURE_DIM: i32 = 32_768;

struct ScreenDc(HDC);

impl ScreenDc {
    fn acquire() -> Result<Self, ScreenError> {
        // SAFETY: `None` requests the virtual screen device context.
        let dc = unsafe { GetDC(None) };
        if dc.is_invalid() {
            return Err(ScreenError::Capture("failed to get screen DC".into()));
        }
        Ok(Self(dc))
    }
}

impl Drop for ScreenDc {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `GetDC(None)` and is released once.
        unsafe {
            let _ = ReleaseDC(None, self.0);
        }
    }
}

struct MemDc(HDC);

impl MemDc {
    fn compatible(screen: &ScreenDc) -> Result<Self, ScreenError> {
        // SAFETY: `screen.0` is a live screen DC.
        let dc = unsafe { CreateCompatibleDC(Some(screen.0)) };
        if dc.is_invalid() {
            return Err(ScreenError::Capture("failed to create compatible DC".into()));
        }
        Ok(Self(dc))
    }
}

impl Drop for MemDc {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from `CreateCompatibleDC` and has no selected custom bitmap.
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

struct OwnedBitmap(HBITMAP);

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is deselected before `OwnedBitmap` drops.
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0 .0));
            }
        }
    }
}

struct SelectGuard {
    dc: HDC,
    old: HGDIOBJ,
}

impl Drop for SelectGuard {
    fn drop(&mut self) {
        // SAFETY: restores the original GDI object so `OwnedBitmap` can be deleted cleanly.
        unsafe {
            let _ = SelectObject(self.dc, self.old);
        }
    }
}

pub fn virtual_screen_bounds() -> Rect {
    let list = monitors::enumerate();
    let rects: Vec<Rect> = list.iter().map(|m| m.rect).collect();
    if let Some(bounds) = rect::virtual_bounds(&rects) {
        return bounds;
    }
    // SAFETY: `GetSystemMetrics` reads plain integer metrics.
    unsafe {
        let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if w > 0 && h > 0 {
            if let Some(r) = rect::rect_from_xywh(x, y, w, h) {
                return r;
            }
        }
    }
    primary_monitor_bounds()
}

pub fn primary_monitor_bounds() -> Rect {
    let list = monitors::enumerate();
    if let Some(primary) = list.iter().find(|m| m.primary).or_else(|| list.first()) {
        if !primary.rect.is_empty() {
            return primary.rect;
        }
    }
    // SAFETY: `GetSystemMetrics` reads plain integer metrics.
    unsafe {
        let w = GetSystemMetrics(SM_CXSCREEN);
        let h = GetSystemMetrics(SM_CYSCREEN);
        if w > 0 && h > 0 {
            return Rect::new(0, 0, w, h);
        }
    }
    Rect::new(0, 0, 1920, 1080)
}

pub fn capture_virtual_screen() -> Result<CapturedImage, ScreenError> {
    capture_region(virtual_screen_bounds())
}

pub fn capture_primary_monitor() -> Result<CapturedImage, ScreenError> {
    capture_region(primary_monitor_bounds())
}

pub fn capture_monitor(monitor: &Monitor) -> Result<CapturedImage, ScreenError> {
    capture_region(monitor.rect)
}

pub fn capture_logical_region(monitor: &Monitor, logical_rect: Rect) -> Result<CapturedImage, ScreenError> {
    let region = rect::logical_to_physical(logical_rect, monitor)
        .ok_or_else(|| ScreenError::InvalidDimensions("logical region maps to empty monitor area".into()))?;
    capture_region(region)
}

pub fn capture_region_clamped(region: Rect) -> Result<CapturedImage, ScreenError> {
    let clamped = rect::clamp_region(region, virtual_screen_bounds())
        .ok_or_else(|| ScreenError::InvalidDimensions("region lies outside virtual screen".into()))?;
    capture_region(clamped)
}

pub fn capture_region(region: Rect) -> Result<CapturedImage, ScreenError> {
    let w = region.width();
    let h = region.height();
    if w <= 0 || h <= 0 || w > MAX_CAPTURE_DIM || h > MAX_CAPTURE_DIM {
        return Err(ScreenError::InvalidDimensions(format!("invalid capture dimensions {w}x{h}")));
    }
    let bgra = capture_gdi_bgra(region.left, region.top, w, h)?;
    CapturedImage::new(w as u32, h as u32, bgra, "screen_capture")
}

pub fn capture_region_xywh(x: i32, y: i32, width: i32, height: i32) -> Result<ScreenData, ScreenError> {
    let region = rect::rect_from_xywh(x, y, width, height)
        .ok_or_else(|| ScreenError::InvalidDimensions(format!("invalid capture dimensions {width}x{height}")))?;
    capture_region(region)?.into_screen_data()
}

pub fn capture_screen(full_screen: bool) -> Result<ScreenData, ScreenError> {
    if full_screen {
        capture_virtual_screen()?.into_screen_data()
    } else {
        capture_primary_monitor()?.into_screen_data()
    }
}

pub fn capture_active_window() -> Result<ScreenData, ScreenError> {
    // SAFETY: `GetForegroundWindow` takes no arguments and returns a handle (possibly null).
    let hwnd: HWND = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return capture_screen(false);
    }
    let mut r = RECT::default();
    // SAFETY: `r` is a valid out-pointer; `GetWindowRect` fails cleanly on invalid handles.
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() {
        return capture_screen(false);
    }
    let win_rect = Rect::new(r.left, r.top, r.right, r.bottom);
    let Some(clamped) = rect::clamp_region(win_rect, virtual_screen_bounds()) else {
        return capture_screen(false);
    };
    capture_region(clamped)?.into_screen_data()
}

/// The topmost ordinary window of another program under `window` in the Z order: what the user
/// was looking at before they turned to `window`.
pub fn window_rect_below(window: isize) -> Option<Rect> {
    let mut hwnd = HWND(window as *mut _);
    loop {
        // SAFETY: walks the Z order; a window that is gone only ends the walk.
        hwnd = unsafe { GetWindow(hwnd, GW_HWNDNEXT) }.ok()?;
        let (mut pid, mut cloaked, mut r) = (0u32, 0u32, RECT::default());
        // SAFETY: valid out pointers of the sizes passed; stale handles only make calls fail.
        let usable = unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
            IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize == 0
                && GetWindowTextLengthW(hwnd) > 0
                && GetWindowRect(hwnd, &mut r).is_ok()
        };
        if usable && cloaked == 0 && pid != std::process::id() && r.right > r.left && r.bottom > r.top {
            return rect::clamp_region(Rect::new(r.left, r.top, r.right, r.bottom), virtual_screen_bounds());
        }
    }
}

pub fn capture_with_options(opts: &CaptureOptions) -> Result<ScreenData, ScreenError> {
    if opts.full_screen {
        return capture_screen(true);
    }
    if opts.width > 0 && opts.height > 0 {
        return capture_region_xywh(opts.x, opts.y, opts.width, opts.height);
    }
    capture_screen(false)
}

pub fn encode_png(width: u32, height: u32, bgra: &[u8]) -> Result<Vec<u8>, ScreenError> {
    let expected = pixel_byte_len(width, height)?;
    if bgra.len() != expected {
        return Err(ScreenError::InvalidData(format!(
            "expected {expected} pixel bytes for {width}x{height}, got {}",
            bgra.len()
        )));
    }
    echo_gfx::encode_png(width, height, bgra).map_err(|e| ScreenError::Encode(e.to_string()))
}

fn capture_gdi_bgra(x: i32, y: i32, w: i32, h: i32) -> Result<Vec<u8>, ScreenError> {
    let byte_len = pixel_byte_len(w as u32, h as u32)?;
    let screen_dc = ScreenDc::acquire()?;
    let mem_dc = MemDc::compatible(&screen_dc)?;

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: `mem_dc.0` and `bmi` are valid; `bits` receives the DIB pixel buffer owned by `bmp`.
    let bmp = unsafe { CreateDIBSection(Some(mem_dc.0), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
        .map_err(|e| ScreenError::Capture(format!("CreateDIBSection failed: {e}")))?;
    let bmp = OwnedBitmap(bmp);
    if bits.is_null() {
        return Err(ScreenError::Capture("CreateDIBSection returned null pixel buffer".into()));
    }

    // SAFETY: `mem_dc.0` and `bmp.0` are valid; `SelectGuard` restores `old` before `bmp` drops.
    let old = unsafe { SelectObject(mem_dc.0, HGDIOBJ(bmp.0 .0)) };
    let _select = SelectGuard { dc: mem_dc.0, old };

    // SAFETY: `mem_dc.0` has a `w x h` 32bpp DIB selected; `screen_dc.0` covers the virtual screen.
    let blt = unsafe { BitBlt(mem_dc.0, 0, 0, w, h, Some(screen_dc.0), x, y, SRCCOPY | CAPTUREBLT) };
    if blt.is_err() {
        // SAFETY: fallback without CAPTUREBLT if layered capture is rejected.
        unsafe { BitBlt(mem_dc.0, 0, 0, w, h, Some(screen_dc.0), x, y, SRCCOPY) }
            .map_err(|e| ScreenError::Capture(format!("BitBlt failed: {e}")))?;
    }

    // SAFETY: ensures GDI finishes writing into the DIB section before reading `bits`.
    unsafe {
        let _ = GdiFlush();
    }

    // SAFETY: `bits` points to `byte_len` initialized bytes for the lifetime of `bmp`.
    let mut bgra = unsafe { std::slice::from_raw_parts(bits as *const u8, byte_len) }.to_vec();
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    Ok(bgra)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::base64;

    #[test]
    fn encode_image_to_png_matches_go_test() {
        let mut bgra = vec![0u8; 10 * 10 * 4];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        let idx = (5 * 10 + 5) * 4;
        bgra[idx] = 0;
        bgra[idx + 1] = 0;
        bgra[idx + 2] = 255;
        bgra[idx + 3] = 255;

        let captured = CapturedImage::new(10, 10, bgra, "screen_capture").unwrap();
        let data = captured.into_screen_data().unwrap();
        assert!(!data.png.is_empty());
        assert!(data.png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(!data.base64.is_empty());
        assert_eq!(data.data_uri, format!("data:image/png;base64,{}", data.base64));
        assert_eq!(base64::decode(&data.base64).unwrap(), data.png);
    }

    #[test]
    fn capture_region_rejects_invalid_dimensions() {
        assert!(matches!(capture_region(Rect::new(0, 0, 0, 10)), Err(ScreenError::InvalidDimensions(_))));
        assert!(matches!(capture_region(Rect::new(0, 0, 10, -1)), Err(ScreenError::InvalidDimensions(_))));
        assert!(matches!(capture_region_xywh(0, 0, 0, 0), Err(ScreenError::InvalidDimensions(_))));
    }
}
