use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT};

use crate::screen::types::{pixel_byte_len, CapturedImage, ScreenData, ScreenError};

const DIB_HEADER_MIN_LEN: usize = 40;
const DROPFILES_MIN_LEN: usize = 20;
const BI_BITFIELDS: u32 = 3;
const MAX_DIB_BYTES: usize = 256 * 1024 * 1024;

pub(crate) struct ClipboardGuard;

impl ClipboardGuard {
    pub(crate) fn open() -> Result<Self, ScreenError> {
        for attempt in 0..5 {
            // SAFETY: `None` associates the open clipboard with the current task.
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        Err(ScreenError::Clipboard("failed to open clipboard".into()))
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: only constructed after a successful `OpenClipboard`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct GlobalLockGuard(HGLOBAL);

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        // SAFETY: only constructed after a successful `GlobalLock` on `self.0`.
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}

pub(crate) struct OwnedHGlobal(pub(crate) HGLOBAL);

impl OwnedHGlobal {
    pub(crate) fn from_bytes(bytes: &[u8]) -> Result<Self, ScreenError> {
        // SAFETY: `bytes.len()` is the requested allocation size.
        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }
            .map_err(|e| ScreenError::Clipboard(format!("GlobalAlloc failed: {e}")))?;
        if handle.0.is_null() {
            return Err(ScreenError::Clipboard("GlobalAlloc returned null".into()));
        }
        let guard = Self(handle);
        // SAFETY: `handle` is a valid moveable global memory block.
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            return Err(ScreenError::Clipboard("GlobalLock failed".into()));
        }
        {
            let _lock = GlobalLockGuard(handle);
            // SAFETY: `ptr` points to `bytes.len()` writable bytes, disjoint from `bytes`.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len()) };
        }
        Ok(guard)
    }

    fn as_handle(&self) -> HANDLE {
        HANDLE(self.0 .0)
    }

    pub(crate) fn disarm(self) {
        std::mem::forget(self);
    }
}

impl Drop for OwnedHGlobal {
    fn drop(&mut self) {
        if !self.0 .0.is_null() {
            // SAFETY: `self.0` came from `GlobalAlloc` and was not transferred to the clipboard.
            unsafe {
                let _ = GlobalFree(Some(self.0));
            }
        }
    }
}

pub(crate) fn read_hglobal_bytes(h_data: HGLOBAL, min_size: usize) -> Result<Vec<u8>, ScreenError> {
    if h_data.0.is_null() {
        return Err(ScreenError::Clipboard("null clipboard memory handle".into()));
    }
    // SAFETY: `h_data` is non-null; `GlobalLockGuard` unlocks it on scope exit.
    let ptr = unsafe { GlobalLock(h_data) };
    if ptr.is_null() {
        return Err(ScreenError::Clipboard("failed to lock clipboard memory".into()));
    }
    let _lock = GlobalLockGuard(h_data);
    // SAFETY: `h_data` is locked and owned by the caller/clipboard for this call.
    let size = unsafe { GlobalSize(h_data) };
    if size < min_size || size > isize::MAX as usize {
        return Err(ScreenError::Clipboard(format!("invalid clipboard data size: {size}")));
    }
    // SAFETY: `ptr` is valid for `size` readable bytes while locked.
    Ok(unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec())
}

pub(crate) fn read_clipboard_dib(h_data: HGLOBAL) -> Result<Vec<u8>, ScreenError> {
    read_hglobal_bytes(h_data, DIB_HEADER_MIN_LEN)
}

pub fn has_clipboard_text() -> bool {
    // SAFETY: plain query.
    unsafe { IsClipboardFormatAvailable(u32::from(CF_UNICODETEXT.0)) }.is_ok()
}

pub fn get_clipboard_text() -> Result<Option<String>, ScreenError> {
    if !has_clipboard_text() {
        return Ok(None);
    }
    let _clip = ClipboardGuard::open()?;
    // SAFETY: clipboard is open.
    let Ok(handle) = (unsafe { GetClipboardData(u32::from(CF_UNICODETEXT.0)) }) else {
        return Ok(None);
    };
    let raw = read_hglobal_bytes(HGLOBAL(handle.0), 0)?;
    Ok(Some(decode_utf16_z(&raw)))
}

pub fn set_clipboard_text(text: &str) -> Result<(), ScreenError> {
    if crate::quiet::quiet() {
        crate::quiet::blocked("clipboard", "text", "");
        return Ok(());
    }
    let bytes = encode_utf16_z(text);
    let mem = OwnedHGlobal::from_bytes(&bytes)?;
    let _clip = ClipboardGuard::open()?;
    // SAFETY: clipboard is open.
    unsafe { EmptyClipboard() }.map_err(|e| ScreenError::Clipboard(format!("EmptyClipboard failed: {e}")))?;
    // SAFETY: `mem` holds unlocked `GMEM_MOVEABLE` memory; Windows owns it only if `SetClipboardData` succeeds.
    unsafe { SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(mem.as_handle())) }
        .map_err(|e| ScreenError::Clipboard(format!("SetClipboardData failed: {e}")))?;
    mem.disarm();
    Ok(())
}

/// Copies a secret: the marks keep it out of Windows' clipboard history, its cloud copy, Echo's
/// own history and other programs that respect them.
pub fn set_private_text(text: &str) -> Result<(), ScreenError> {
    use crate::clip::formats::{private_marks, Format};
    let mut formats = vec![(Format::Text.id(), encode_utf16_z(text))];
    formats.extend(private_marks());
    set_formats(&formats)
}

/// Replaces the clipboard with these formats: all of them or, when memory runs out, none.
pub(crate) fn set_formats(formats: &[(u16, Vec<u8>)]) -> Result<(), ScreenError> {
    if crate::quiet::quiet() {
        crate::quiet::blocked("clipboard", "formats", &formats.len().to_string());
        return Ok(());
    }
    let mut memory = Vec::with_capacity(formats.len());
    for (id, bytes) in formats {
        memory.push((*id, OwnedHGlobal::from_bytes(bytes)?));
    }
    let _clip = ClipboardGuard::open()?;
    // SAFETY: clipboard is open.
    unsafe { EmptyClipboard() }.map_err(|e| ScreenError::Clipboard(format!("EmptyClipboard failed: {e}")))?;
    for (id, mem) in memory {
        // SAFETY: `mem` holds unlocked `GMEM_MOVEABLE` memory; Windows owns it only if this succeeds.
        unsafe { SetClipboardData(u32::from(id), Some(mem.as_handle())) }
            .map_err(|e| ScreenError::Clipboard(format!("SetClipboardData failed: {e}")))?;
        mem.disarm();
    }
    Ok(())
}

pub fn has_clipboard_files() -> bool {
    // SAFETY: plain query.
    unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_ok()
}

pub fn get_clipboard_files() -> Result<Vec<String>, ScreenError> {
    if !has_clipboard_files() {
        return Ok(Vec::new());
    }
    let _clip = ClipboardGuard::open()?;
    // SAFETY: clipboard is open.
    let handle = unsafe { GetClipboardData(u32::from(CF_HDROP.0)) }
        .map_err(|e| ScreenError::Clipboard(format!("failed to get clipboard HDROP data: {e}")))?;
    let raw = read_hglobal_bytes(HGLOBAL(handle.0), DROPFILES_MIN_LEN)?;
    parse_dropfiles(&raw)
}

pub fn has_clipboard_image() -> bool {
    // SAFETY: plain queries.
    unsafe { IsClipboardFormatAvailable(u32::from(CF_DIB.0)) }.is_ok()
        || unsafe { IsClipboardFormatAvailable(u32::from(CF_DIBV5.0)) }.is_ok()
}

pub fn get_clipboard_captured_image() -> Result<Option<CapturedImage>, ScreenError> {
    if !has_clipboard_image() {
        return Ok(None);
    }
    let raw = {
        let _clip = ClipboardGuard::open()?;
        // SAFETY: clipboard is open.
        let handle = unsafe { GetClipboardData(u32::from(CF_DIB.0)) }
            .or_else(|_| unsafe { GetClipboardData(u32::from(CF_DIBV5.0)) });
        let Ok(handle) = handle else {
            return Ok(None);
        };
        read_clipboard_dib(HGLOBAL(handle.0))?
    };

    let (w, h, bgra) = match parse_dib(&raw) {
        Ok(img) => img,
        Err(ScreenError::InvalidData(_)) => decode_dib_via_wic(&raw)?,
        Err(err) => return Err(err),
    };
    Ok(Some(CapturedImage::new(w, h, bgra, "clipboard")?))
}

pub fn get_clipboard_image() -> Result<Option<ScreenData>, ScreenError> {
    get_clipboard_captured_image()?.map(CapturedImage::into_screen_data).transpose()
}

pub fn set_clipboard_image(width: u32, height: u32, bgra: &[u8]) -> Result<(), ScreenError> {
    let dib = build_dib(width, height, bgra)?;
    if crate::quiet::quiet() {
        crate::quiet::blocked("clipboard", "image", "");
        return Ok(());
    }
    let mem = OwnedHGlobal::from_bytes(&dib)?;
    let _clip = ClipboardGuard::open()?;
    // SAFETY: clipboard is open.
    unsafe { EmptyClipboard() }.map_err(|e| ScreenError::Clipboard(format!("EmptyClipboard failed: {e}")))?;
    // SAFETY: `mem` holds unlocked `GMEM_MOVEABLE` memory; Windows owns it only if `SetClipboardData` succeeds.
    unsafe { SetClipboardData(u32::from(CF_DIB.0), Some(mem.as_handle())) }
        .map_err(|e| ScreenError::Clipboard(format!("SetClipboardData failed: {e}")))?;
    mem.disarm();
    Ok(())
}

pub(crate) fn encode_utf16_z(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16().chain(std::iter::once(0)) {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

pub(crate) fn decode_utf16_z(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for &pair in bytes.as_chunks::<2>().0 {
        let u = u16::from_le_bytes(pair);
        if u == 0 {
            break;
        }
        units.push(u);
    }
    String::from_utf16_lossy(&units)
}

pub(crate) fn parse_dropfiles(data: &[u8]) -> Result<Vec<String>, ScreenError> {
    if data.len() < DROPFILES_MIN_LEN {
        return Err(ScreenError::InvalidData("DROPFILES header too short".into()));
    }
    let offset = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let is_wide = u32::from_le_bytes([data[16], data[17], data[18], data[19]]) != 0;
    if offset > data.len() {
        return Err(ScreenError::InvalidData("invalid DROPFILES offset".into()));
    }
    let payload = &data[offset..];
    let mut files = Vec::new();
    if is_wide {
        let mut current = Vec::new();
        for &pair in payload.as_chunks::<2>().0 {
            let u = u16::from_le_bytes(pair);
            if u == 0 {
                if current.is_empty() {
                    break;
                }
                files.push(String::from_utf16_lossy(&current));
                current.clear();
            } else {
                current.push(u);
            }
        }
    } else {
        let mut start = 0usize;
        for (idx, &b) in payload.iter().enumerate() {
            if b == 0 {
                if idx == start {
                    break;
                }
                files.push(String::from_utf8_lossy(&payload[start..idx]).into_owned());
                start = idx + 1;
            }
        }
    }
    Ok(files)
}

pub(crate) fn parse_dib(data: &[u8]) -> Result<(u32, u32, Vec<u8>), ScreenError> {
    if data.len() < DIB_HEADER_MIN_LEN {
        return Err(ScreenError::InvalidDimensions("DIB header too short".into()));
    }
    let bi_size = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if bi_size < DIB_HEADER_MIN_LEN || bi_size > data.len() {
        return Err(ScreenError::InvalidDimensions("invalid biSize in DIB".into()));
    }
    let width = i32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let height_raw = i32::from_le_bytes([data[8], data[9], data[10], data[11]]);
    let bit_count = u16::from_le_bytes([data[14], data[15]]);
    let compression = u32::from_le_bytes([data[16], data[17], data[18], data[19]]);

    if width <= 0 || height_raw == 0 {
        return Err(ScreenError::InvalidDimensions("invalid image dimensions in DIB".into()));
    }
    let w = width as u32;
    let h = height_raw.unsigned_abs();
    let byte_len = pixel_byte_len(w, h)?;
    if byte_len > MAX_DIB_BYTES {
        return Err(ScreenError::InvalidDimensions("DIB exceeds size limit".into()));
    }

    if bit_count != 24 && bit_count != 32 {
        return Err(ScreenError::InvalidData(format!("unsupported DIB bit depth: {bit_count}")));
    }

    let is_top_down = height_raw < 0;
    let mask_bytes = if bi_size == DIB_HEADER_MIN_LEN && compression == BI_BITFIELDS { 12 } else { 0 };
    let offset = (bi_size + mask_bytes).min(data.len());
    let row_size = (w as usize * usize::from(bit_count)).div_ceil(32) * 4;
    let bytes_per_px = usize::from(bit_count) / 8;

    let mut out = vec![0u8; byte_len];
    for row in 0..h as usize {
        let src_row = if is_top_down { row } else { h as usize - 1 - row };
        let Some(row_start) = offset.checked_add(src_row.saturating_mul(row_size)) else {
            continue;
        };
        if row_start.saturating_add(w as usize * bytes_per_px) > data.len() {
            continue;
        }
        let dst_row_start = row * w as usize * 4;
        for col in 0..w as usize {
            let src_idx = row_start + col * bytes_per_px;
            let dst_idx = dst_row_start + col * 4;
            let b = data[src_idx];
            let g = data[src_idx + 1];
            let r = data[src_idx + 2];
            if bit_count == 32 {
                let raw_a = data[src_idx + 3];
                let a = if raw_a == 0 { 255 } else { raw_a };
                if a == 255 {
                    out[dst_idx] = b;
                    out[dst_idx + 1] = g;
                    out[dst_idx + 2] = r;
                    out[dst_idx + 3] = 255;
                } else {
                    let alpha = u16::from(a);
                    out[dst_idx] = ((u16::from(b) * alpha + 127) / 255) as u8;
                    out[dst_idx + 1] = ((u16::from(g) * alpha + 127) / 255) as u8;
                    out[dst_idx + 2] = ((u16::from(r) * alpha + 127) / 255) as u8;
                    out[dst_idx + 3] = a;
                }
            } else {
                out[dst_idx] = b;
                out[dst_idx + 1] = g;
                out[dst_idx + 2] = r;
                out[dst_idx + 3] = 255;
            }
        }
    }
    Ok((w, h, out))
}

pub(crate) fn build_dib(width: u32, height: u32, bgra: &[u8]) -> Result<Vec<u8>, ScreenError> {
    let byte_len = pixel_byte_len(width, height)?;
    if bgra.len() != byte_len {
        return Err(ScreenError::InvalidData(format!(
            "expected {byte_len} pixel bytes for {width}x{height}, got {}",
            bgra.len()
        )));
    }
    let w_i32 = i32::try_from(width).map_err(|_| ScreenError::InvalidDimensions("width exceeds i32::MAX".into()))?;
    let h_i32 = i32::try_from(height).map_err(|_| ScreenError::InvalidDimensions("height exceeds i32::MAX".into()))?;
    let size_image =
        u32::try_from(byte_len).map_err(|_| ScreenError::InvalidDimensions("image size exceeds u32::MAX".into()))?;

    let mut out = Vec::with_capacity(DIB_HEADER_MIN_LEN + byte_len);
    out.extend_from_slice(&(DIB_HEADER_MIN_LEN as u32).to_le_bytes());
    out.extend_from_slice(&w_i32.to_le_bytes());
    out.extend_from_slice(&h_i32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&size_image.to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);

    let row_bytes = width as usize * 4;
    for row in (0..height as usize).rev() {
        let src = &bgra[row * row_bytes..(row + 1) * row_bytes];
        for &px in src.as_chunks::<4>().0 {
            let a = px[3];
            if a == 0 || a == 255 {
                out.extend_from_slice(&px);
            } else {
                let alpha = u32::from(a);
                let b = ((u32::from(px[0]) * 255 + alpha / 2) / alpha).min(255) as u8;
                let g = ((u32::from(px[1]) * 255 + alpha / 2) / alpha).min(255) as u8;
                let r = ((u32::from(px[2]) * 255 + alpha / 2) / alpha).min(255) as u8;
                out.extend_from_slice(&[b, g, r, a]);
            }
        }
    }
    Ok(out)
}

pub(crate) fn build_bmp_file_from_dib(dib: &[u8]) -> Result<Vec<u8>, ScreenError> {
    if dib.len() < DIB_HEADER_MIN_LEN {
        return Err(ScreenError::InvalidDimensions("DIB header too short".into()));
    }
    let bi_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]) as usize;

    let palette_bytes = if clr_used > 0 {
        clr_used.saturating_mul(4)
    } else if bit_count <= 8 {
        (1usize << bit_count) * 4
    } else if bi_size == DIB_HEADER_MIN_LEN && compression == BI_BITFIELDS {
        12
    } else {
        0
    };
    let data_offset = 14usize.saturating_add(bi_size).saturating_add(palette_bytes).min(14 + dib.len());
    let file_size = u32::try_from(14 + dib.len())
        .map_err(|_| ScreenError::InvalidDimensions("BMP exceeds 4 GiB".into()))?;

    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&(data_offset as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    Ok(bmp)
}

pub(crate) fn decode_dib_via_wic(dib: &[u8]) -> Result<(u32, u32, Vec<u8>), ScreenError> {
    let bmp_bytes = build_bmp_file_from_dib(dib)?;
    crate::windows::ensure_com();
    // SAFETY: COM is initialized on this thread; `bmp_bytes` outlives `CreateDecoderFromStream`.
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(&bmp_bytes)?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let conv = factory.CreateFormatConverter()?;
        conv.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h)?;
        let len = pixel_byte_len(w, h)?;
        let mut out = vec![0u8; len];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut out)?;
        Ok((w, h, out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestGlobalMem(HGLOBAL);

    impl TestGlobalMem {
        fn alloc(size: usize) -> Self {
            // SAFETY: allocates `size` moveable bytes for tests.
            let h = unsafe { GlobalAlloc(GMEM_MOVEABLE, size) }.unwrap();
            assert!(!h.0.is_null());
            Self(h)
        }

        fn write(&self, data: &[u8]) {
            // SAFETY: `self.0` was allocated with at least `data.len()` bytes.
            let ptr = unsafe { GlobalLock(self.0) };
            assert!(!ptr.is_null());
            let _lock = GlobalLockGuard(self.0);
            // SAFETY: `ptr` points to writable memory of at least `data.len()` bytes.
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len()) };
        }
    }

    impl Drop for TestGlobalMem {
        fn drop(&mut self) {
            if !self.0 .0.is_null() {
                // SAFETY: `self.0` was allocated by `TestGlobalMem::alloc`.
                unsafe {
                    let _ = GlobalFree(Some(self.0));
                }
            }
        }
    }

    #[test]
    fn read_clipboard_dib_copies_native_memory() {
        // 2x1 24-bit bottom-up DIB with red and green pixels and row padding.
        let mut dib = vec![0u8; 48];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib[40..46].copy_from_slice(&[0, 0, 255, 0, 255, 0]);

        let mem = TestGlobalMem::alloc(dib.len());
        mem.write(&dib);

        let raw = read_clipboard_dib(mem.0).unwrap();
        let zeros = vec![0u8; dib.len()];
        mem.write(&zeros);
        assert_eq!(&raw[..dib.len()], dib.as_slice());

        let (w, h, bgra) = parse_dib(&raw).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(&bgra[0..4], &[0, 0, 255, 255]);
        assert_eq!(&bgra[4..8], &[0, 255, 0, 255]);
    }

    #[test]
    fn read_clipboard_dib_rejects_invalid_memory() {
        assert!(read_clipboard_dib(HGLOBAL::default()).is_err());
        let short = TestGlobalMem::alloc(1);
        assert!(read_clipboard_dib(short.0).is_err());
    }

    #[test]
    fn dib_roundtrip_top_down_and_bottom_up() {
        // 2x2 image: top row red, green; bottom row blue, semi-transparent white.
        let bgra = vec![
            0, 0, 255, 255, // (0,0) red
            0, 255, 0, 255, // (1,0) green
            255, 0, 0, 255, // (0,1) blue
            255, 255, 255, 255, // (1,1) white
        ];
        let dib = build_dib(2, 2, &bgra).unwrap();
        let (w, h, parsed) = parse_dib(&dib).unwrap();
        assert_eq!((w, h), (2, 2));
        assert_eq!(parsed, bgra);

        // Top-down 32bpp DIB with BI_BITFIELDS offset.
        let mut td = vec![0u8; 40 + 12 + 8];
        td[0..4].copy_from_slice(&40u32.to_le_bytes());
        td[4..8].copy_from_slice(&2i32.to_le_bytes());
        td[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        td[12..14].copy_from_slice(&1u16.to_le_bytes());
        td[14..16].copy_from_slice(&32u16.to_le_bytes());
        td[16..20].copy_from_slice(&BI_BITFIELDS.to_le_bytes());
        td[52..60].copy_from_slice(&[10, 20, 30, 0, 40, 50, 60, 255]);
        let (w, h, parsed_td) = parse_dib(&td).unwrap();
        assert_eq!((w, h), (2, 1));
        assert_eq!(parsed_td, vec![10, 20, 30, 255, 40, 50, 60, 255]);
    }

    #[test]
    fn utf16_and_dropfiles_parsers() {
        let encoded = encode_utf16_z("Привіт, Echo!");
        assert_eq!(decode_utf16_z(&encoded), "Привіт, Echo!");
        assert_eq!(decode_utf16_z(&[b'A', 0]), "A");

        let mut drop_wide = vec![0u8; 20];
        drop_wide[0..4].copy_from_slice(&20u32.to_le_bytes());
        drop_wide[16..20].copy_from_slice(&1u32.to_le_bytes());
        for u in "C:\\a.png\0D:\\тест.txt\0\0".encode_utf16() {
            drop_wide.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(parse_dropfiles(&drop_wide).unwrap(), vec!["C:\\a.png", "D:\\тест.txt"]);

        let mut drop_ansi = vec![0u8; 20];
        drop_ansi[0..4].copy_from_slice(&20u32.to_le_bytes());
        drop_ansi.extend_from_slice(b"C:\\one.txt\0C:\\two.txt\0\0");
        assert_eq!(parse_dropfiles(&drop_ansi).unwrap(), vec!["C:\\one.txt", "C:\\two.txt"]);
    }
}
