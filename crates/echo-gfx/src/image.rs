//! WIC decoding (PNG / ICO / JPEG …) into premultiplied BGRA, a bounded image cache,
//! drawing through D2D bitmaps, and PNG encoding.
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::{Error, Interface, Result, GUID};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, HGLOBAL};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA,
    GUID_WICPixelFormat32bppRGBA, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STATFLAG_NONAME, STATSTG,
    STREAM_SEEK_SET,
};

use windows_numerics::Matrix3x2;

use crate::painter::{Painter, Rect};

/// Makes sure COM is initialised on this thread (needed by WIC outside a `Gfx` thread).
/// A thread that is already initialised, in any apartment, is fine: the result is ignored.
pub fn ensure_com() {
    // SAFETY: plain call.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
}

fn wic() -> Result<IWICImagingFactory> {
    ensure_com();
    // SAFETY: standard in-proc COM creation.
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

struct Pixels {
    w: u32,
    h: u32,
    /// Premultiplied BGRA, tightly packed.
    data: Vec<u8>,
    d2d: RefCell<Option<(usize, ID2D1Bitmap)>>,
}

/// A decoded image. Cheap to clone; the D2D bitmap is created on first draw per device.
#[derive(Clone)]
pub struct Image(Rc<Pixels>);

fn convert(factory: &IWICImagingFactory, src: &IWICBitmapSource, fmt: &GUID) -> Result<(u32, u32, Vec<u8>)> {
    // SAFETY: WIC calls on live objects; the buffer is sized w*h*4.
    unsafe {
        let conv = factory.CreateFormatConverter()?;
        conv.Initialize(src, fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h)?;
        let mut data = vec![0u8; (w as usize) * (h as usize) * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut data)?;
        Ok((w, h, data))
    }
}

fn decode(bytes: &[u8], want_px: Option<u32>, fmt: &GUID) -> Result<(u32, u32, Vec<u8>)> {
    let factory = wic()?;
    // SAFETY: the stream borrows `bytes`, and every pixel is copied out before returning.
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let count = decoder.GetFrameCount()?;
        // ICO holds several sizes: the smallest one that is at least `want_px`, else the largest.
        let mut best: Option<(u32, u32)> = None;
        for i in 0..count {
            let f = decoder.GetFrame(i)?;
            let (mut w, mut h) = (0u32, 0u32);
            f.GetSize(&mut w, &mut h)?;
            let better = match (best, want_px) {
                (None, _) => true,
                (Some((_, bw)), Some(want)) => {
                    if bw >= want {
                        w >= want && w < bw
                    } else {
                        w > bw
                    }
                }
                (Some((_, bw)), None) => w > bw,
            };
            if better {
                best = Some((i, w));
            }
        }
        let frame = decoder.GetFrame(best.map_or(0, |b| b.0))?;
        convert(&factory, &frame.cast()?, fmt)
    }
}

impl Image {
    /// The same decoded pixels, not merely equal ones.
    pub fn same(&self, other: &Image) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Decodes PNG/ICO/JPEG/… bytes. `want_px` picks the best ICO frame for that size.
    pub fn decode(bytes: &[u8], want_px: Option<u32>) -> Result<Image> {
        let (w, h, data) = decode(bytes, want_px, &GUID_WICPixelFormat32bppPBGRA)?;
        Ok(Image::from_pbgra(w, h, data))
    }

    /// From premultiplied BGRA pixels.
    pub fn from_pbgra(w: u32, h: u32, data: Vec<u8>) -> Image {
        Image(Rc::new(Pixels { w, h, data, d2d: RefCell::new(None) }))
    }

    pub fn size(&self) -> (u32, u32) {
        (self.0.w, self.0.h)
    }

    pub fn bytes(&self) -> usize {
        self.0.data.len()
    }

    /// The premultiplied BGRA pixels.
    pub fn pbgra(&self) -> &[u8] {
        &self.0.data
    }

    fn bitmap(&self, p: &Painter<'_>) -> Result<ID2D1Bitmap> {
        // SAFETY: simple getter.
        let key = unsafe { p.dc.GetDevice()? }.as_raw() as usize;
        if let Some((k, b)) = &*self.0.d2d.borrow() {
            if *k == key {
                return Ok(b.clone());
            }
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        // SAFETY: the data pointer is valid for h*pitch bytes; D2D copies it.
        let bmp: ID2D1Bitmap = unsafe {
            p.dc.CreateBitmap(
                D2D_SIZE_U { width: self.0.w, height: self.0.h },
                Some(self.0.data.as_ptr().cast()),
                self.0.w * 4,
                &props,
            )?
            .cast()?
        };
        *self.0.d2d.borrow_mut() = Some((key, bmp.clone()));
        Ok(bmp)
    }
}

impl Painter<'_> {
    /// Draws `img` scaled into `dest` with high-quality interpolation. One that already has the
    /// right size is put on whole pixels: between two it would blur.
    pub fn draw_image(&self, img: &Image, dest: Rect, opacity: f32) -> Result<()> {
        let bmp = img.bitmap(self)?;
        let mut t = Matrix3x2::default();
        // SAFETY: valid pointers for the calls.
        unsafe {
            self.dc.GetTransform(&mut t);
            let (dest, mode) = match whole_pixels(img.size(), dest, &t) {
                Some(exact) => (exact, D2D1_INTERPOLATION_MODE_LINEAR),
                None => (dest, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC),
            };
            self.dc.DrawBitmap(&bmp, Some(&dest.d2d()), opacity, mode, None, None)
        };
        Ok(())
    }
}

/// `dest` moved to whole pixels, if the picture is drawn there pixel for pixel.
fn whole_pixels((w, h): (u32, u32), dest: Rect, t: &Matrix3x2) -> Option<Rect> {
    let (sx, sy) = (t.M11, t.M22);
    let straight = t.M12 == 0.0 && t.M21 == 0.0 && sx > 0.0 && sy > 0.0;
    let same = |px: u32, len: f32| (len - px as f32).abs() < 0.05;
    if !straight || !same(w, dest.w * sx) || !same(h, dest.h * sy) {
        return None;
    }
    let snap = |v: f32, s: f32, offset: f32| ((v * s + offset).round() - offset) / s;
    Some(Rect::new(snap(dest.x, sx, t.M31), snap(dest.y, sy, t.M32), w as f32 / sx, h as f32 / sy))
}

/// Decoded images by key, bounded by total pixel bytes (least recently used go first).
pub struct ImageCache {
    max_bytes: usize,
    tick: u64,
    bytes: usize,
    map: HashMap<String, (u64, Image)>,
}

impl ImageCache {
    pub fn new(max_bytes: usize) -> ImageCache {
        ImageCache { max_bytes, tick: 0, bytes: 0, map: HashMap::new() }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Returns the cached image, or decodes what `load` returns and caches the result.
    pub fn get_or_decode(
        &mut self,
        key: &str,
        want_px: Option<u32>,
        load: impl FnOnce() -> Result<Vec<u8>>,
    ) -> Result<Image> {
        self.tick += 1;
        if let Some(e) = self.map.get_mut(key) {
            e.0 = self.tick;
            return Ok(e.1.clone());
        }
        let img = Image::decode(&load()?, want_px)?;
        self.bytes += img.bytes();
        self.map.insert(key.to_string(), (self.tick, img.clone()));
        // Evict the oldest until under budget, but never the one just added.
        while self.bytes > self.max_bytes && self.map.len() > 1 {
            let oldest =
                self.map.iter().filter(|(k, _)| k.as_str() != key).min_by_key(|(_, e)| e.0).map(|(k, _)| k.clone());
            let Some(old) = oldest else { break };
            if let Some((_, e)) = self.map.remove(&old) {
                self.bytes -= e.bytes();
            }
        }
        Ok(img)
    }
}

/// Straight-alpha RGBA of a PNG or other image (used to compare golden files).
pub(crate) fn decode_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    decode(bytes, None, &GUID_WICPixelFormat32bppRGBA)
}

/// Encodes premultiplied BGRA pixels as PNG (straight alpha on disk).
pub fn encode_png(w: u32, h: u32, pbgra: &[u8]) -> Result<Vec<u8>> {
    if pbgra.len() != (w as usize) * (h as usize) * 4 {
        return Err(Error::from(E_INVALIDARG));
    }
    let mut straight = pbgra.to_vec();
    for px in straight.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let factory = wic()?;
    // SAFETY: WIC calls on live objects; the stream is a memory stream owned here.
    unsafe {
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| Error::from(E_FAIL))?;
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WritePixels(h, w * 4, &straight)?;
        frame.Commit()?;
        encoder.Commit()?;
        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME)?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut out = vec![0u8; stat.cbSize as usize];
        let mut read = 0u32;
        stream.Read(out.as_mut_ptr().cast(), out.len() as u32, Some(&mut read)).ok()?;
        out.truncate(read as usize);
        Ok(out)
    }
}

#[cfg(test)]
mod pixel_tests {
    use super::*;

    #[test]
    fn a_picture_of_the_right_size_lands_on_whole_pixels_and_others_are_scaled() {
        let t = Matrix3x2 { M11: 1.25, M22: 1.25, M31: 3.0, ..Default::default() };
        let dest = Rect::new(28.0, 14.6, 24.0, 24.0);
        let exact = whole_pixels((30, 30), dest, &t).expect("same size");
        assert_eq!(((exact.x * 1.25).round(), exact.y * 1.25, exact.w * 1.25), (35.0, 18.0, 30.0));
        assert!(whole_pixels((48, 48), dest, &t).is_none());
        let turned = Matrix3x2 { M12: 0.5, ..t };
        assert!(whole_pixels((30, 30), dest, &turned).is_none());
    }
}
