//! HICON → premultiplied BGRA pixels, without GDI leaks.

use super::IconBitmap;
use ::windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use ::windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetObjectW, SelectObject, BITMAP,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, GetClassLongPtrW, GetIconInfo, SendMessageTimeoutW, DI_NORMAL, GCLP_HICON, GCLP_HICONSM,
    HICON, ICONINFO, SMTO_ABORTIFHUNG, WM_GETICON,
};
use std::ffi::c_void;

/// Frees a GDI bitmap on drop.
struct Bmp(HBITMAP);
impl Drop for Bmp {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the bitmap is ours and not selected into a DC any more (see `Surface`).
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0 .0));
            }
        }
    }
}

/// A memory DC with a top-down 32-bit DIB selected in.
struct Surface {
    dc: HDC,
    old: HGDIOBJ,
    bmp: Bmp,
    bits: *mut u8,
    len: usize,
}

impl Surface {
    fn new(w: i32, h: i32) -> Option<Surface> {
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
        // SAFETY: standard DIB section creation; everything created here is released in Drop.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let mut bits: *mut c_void = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            if bits.is_null() {
                let _ = DeleteObject(HGDIOBJ(bmp.0));
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, HGDIOBJ(bmp.0));
            Some(Surface { dc, old, bmp: Bmp(bmp), bits: bits as *mut u8, len: (w * h * 4) as usize })
        }
    }

    fn fill(&mut self, byte: u8) {
        // SAFETY: `bits` points at `len` bytes owned by the DIB section.
        unsafe { std::ptr::write_bytes(self.bits, byte, self.len) };
    }

    fn pixels(&self) -> &[u8] {
        // SAFETY: as above; the DIB lives as long as `self`.
        unsafe { std::slice::from_raw_parts(self.bits, self.len) }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: deselect before deleting the bitmap, then delete the DC.
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteDC(self.dc);
        }
        // `bmp` drops after this body runs.
        let _ = &self.bmp;
    }
}

/// Native size of an icon (the size of its colour bitmap).
fn icon_size(icon: HICON) -> Option<(i32, i32)> {
    let mut info = ICONINFO::default();
    // SAFETY: info is a valid out-struct; both bitmaps it returns are ours to delete.
    unsafe {
        GetIconInfo(icon, &mut info).ok()?;
        let color = Bmp(info.hbmColor);
        let mask = Bmp(info.hbmMask);
        let (src, halve) = if !color.0.is_invalid() { (color.0, false) } else { (mask.0, true) };
        let mut bm = BITMAP::default();
        let got = GetObjectW(
            HGDIOBJ(src.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        );
        if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
            return None;
        }
        Some((bm.bmWidth, if halve { bm.bmHeight / 2 } else { bm.bmHeight }))
    }
}

/// Drawn size of an icon that does not tell its own.
const UNKNOWN_SIZE: i32 = 48;

/// Renders an icon at its native size onto black and onto white; the difference gives exact
/// alpha for 32-bit and masked icons alike, and the black render is the premultiplied colour.
pub fn from_hicon(icon: HICON) -> Option<IconBitmap> {
    // Some icons draw although their bitmaps cannot be read; a dead handle fails to draw below.
    let (w, h) = icon_size(icon).unwrap_or((UNKNOWN_SIZE, UNKNOWN_SIZE));
    if w > 1024 || h > 1024 {
        return None;
    }
    let mut s = Surface::new(w, h)?;
    let draw = |s: &Surface| -> bool {
        // SAFETY: the DC and icon are valid for the call.
        let ok = unsafe { DrawIconEx(s.dc, 0, 0, icon, w, h, 0, None, DI_NORMAL) }.is_ok();
        // SAFETY: flush our own GDI batch before reading the DIB.
        unsafe {
            let _ = GdiFlush();
        }
        ok
    };
    s.fill(0x00);
    if !draw(&s) {
        return None;
    }
    let black = s.pixels().to_vec();
    s.fill(0xFF);
    if !draw(&s) {
        return None;
    }
    let white = s.pixels();
    let mut out = black;
    for (o, wh) in out.as_chunks_mut::<4>().0.iter_mut().zip(white.as_chunks::<4>().0) {
        let d = (u32::from(wh[0].saturating_sub(o[0]))
            + u32::from(wh[1].saturating_sub(o[1]))
            + u32::from(wh[2].saturating_sub(o[2])))
            / 3;
        let a = 255 - d.min(255) as u8;
        o[0] = o[0].min(a);
        o[1] = o[1].min(a);
        o[2] = o[2].min(a);
        o[3] = a;
    }
    Some(IconBitmap { width: w as u32, height: h as u32, bgra: out })
}

/// Converts and destroys an icon we own (from `PrivateExtractIconsW`).
pub fn take_hicon(icon: HICON) -> Option<IconBitmap> {
    let r = from_hicon(icon);
    // SAFETY: the caller handed over ownership of this icon.
    unsafe {
        let _ = DestroyIcon(icon);
    }
    r
}

/// The icon a window shows: `WM_GETICON` with a short timeout (never waits on a hung app), then the
/// class icon. The icons belong to the window and are not destroyed. Call from a worker thread.
pub fn window_icon(hwnd: HWND) -> Option<IconBitmap> {
    for kind in [1usize, 2, 0] {
        // ICON_BIG, ICON_SMALL2, ICON_SMALL
        let mut res = 0usize;
        // SAFETY: SMTO_ABORTIFHUNG with a timeout bounds the wait; res outlives the call.
        let ok = unsafe {
            SendMessageTimeoutW(hwnd, WM_GETICON, WPARAM(kind), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut res))
        };
        if ok.0 != 0 && res != 0 {
            if let Some(b) = from_hicon(HICON(res as *mut c_void)) {
                return Some(b);
            }
        }
    }
    for idx in [GCLP_HICON, GCLP_HICONSM] {
        // SAFETY: plain class query.
        let v = unsafe { GetClassLongPtrW(hwnd, idx) };
        if v != 0 {
            if let Some(b) = from_hicon(HICON(v as *mut c_void)) {
                return Some(b);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::windows::Win32::UI::WindowsAndMessaging::CreateIcon;

    #[test]
    fn a_monochrome_icon_and_one_without_alpha_are_drawn() {
        // Left half opaque, right half see-through; the opaque part white.
        let and: Vec<u8> = [0x00, 0xFF].repeat(16);
        let xor: Vec<u8> = [0xFF, 0x00].repeat(16);
        // 32 bits a pixel with every alpha byte zero: only the mask tells the shape.
        let colour: Vec<u8> = (0..256).flat_map(|i| if i % 16 < 8 { [255, 255, 255, 0] } else { [0; 4] }).collect();
        for (bits, picture) in [(1, xor.as_ptr()), (32, colour.as_ptr())] {
            // SAFETY: both arrays hold a 16x16 picture of the given depth.
            let icon = unsafe { CreateIcon(None, 16, 16, 1, bits, and.as_ptr(), picture) }.unwrap();
            let bmp = take_hicon(icon).unwrap();
            assert_eq!((bmp.width, bmp.height), (16, 16));
            assert_eq!(bmp.bgra[..4], [255; 4], "{bits} bits");
            assert_eq!(bmp.bgra[15 * 4..16 * 4], [0; 4], "{bits} bits");
        }
        assert!(from_hicon(HICON(std::ptr::without_provenance_mut(0x10))).is_none());
    }
}
