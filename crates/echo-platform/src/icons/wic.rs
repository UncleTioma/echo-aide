//! WIC: decode PNG/ICO/etc. files to premultiplied BGRA and encode PNG (used by tools and tests).

use super::IconBitmap;
use crate::windows::{ensure_com, pcwstr, wide};
use ::windows::core::{Interface, GUID};
use ::windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
use ::windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA,
    IWICBitmapDecoder, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapInterpolationModeHighQualityCubic, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use ::windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use std::path::Path;

fn factory() -> ::windows::core::Result<IWICImagingFactory> {
    ensure_com();
    // SAFETY: standard COM activation.
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// Decodes the first frame; a source larger than `max_px` on its long side is scaled down
/// (high-quality cubic), a smaller one is kept at native size.
pub fn decode_file(path: &Path, max_px: u32) -> ::windows::core::Result<IconBitmap> {
    let f = factory()?;
    let p = wide(&path.to_string_lossy());
    // SAFETY: COM calls on interfaces we own.
    unsafe {
        let dec = f.CreateDecoderFromFilename(pcwstr(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        first_frame(&f, &dec, max_px)
    }
}

/// [`decode_file`] for a picture in memory.
pub fn decode_bytes(bytes: &[u8], max_px: u32) -> ::windows::core::Result<IconBitmap> {
    let f = factory()?;
    // SAFETY: the stream borrows `bytes`; the pixels are copied out before returning.
    unsafe {
        let stream = f.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let dec = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        first_frame(&f, &dec, max_px)
    }
}

/// Width and height without decoding the pixels.
pub fn size_of_bytes(bytes: &[u8]) -> ::windows::core::Result<(u32, u32)> {
    let f = factory()?;
    // SAFETY: as in `decode_bytes`.
    unsafe {
        let stream = f.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let dec = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let (mut w, mut h) = (0u32, 0u32);
        dec.GetFrame(0)?.GetSize(&mut w, &mut h)?;
        Ok((w, h))
    }
}

fn first_frame(f: &IWICImagingFactory, dec: &IWICBitmapDecoder, max_px: u32) -> ::windows::core::Result<IconBitmap> {
    // SAFETY: COM calls on interfaces we own; buffers are sized from the reported dimensions.
    unsafe {
        let frame = dec.GetFrame(0)?;
        let conv = f.CreateFormatConverter()?;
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
        let src: IWICBitmapSource = conv.cast()?;
        let (tw, th) = if max_px > 0 && w.max(h) > max_px {
            let s = f64::from(max_px) / f64::from(w.max(h));
            (((f64::from(w) * s).round() as u32).max(1), ((f64::from(h) * s).round() as u32).max(1))
        } else {
            (w, h)
        };
        let src = if (tw, th) != (w, h) {
            let sc = f.CreateBitmapScaler()?;
            sc.Initialize(&src, tw, th, WICBitmapInterpolationModeHighQualityCubic)?;
            sc.cast::<IWICBitmapSource>()?
        } else {
            src
        };
        let mut bgra = vec![0u8; (tw * th * 4) as usize];
        src.CopyPixels(std::ptr::null(), tw * 4, &mut bgra)?;
        Ok(IconBitmap { width: tw, height: th, bgra })
    }
}

/// Writes `bmp` as a PNG (straight alpha, as PNG wants).
pub fn save_png(path: &Path, bmp: &IconBitmap) -> ::windows::core::Result<()> {
    let f = factory()?;
    let p = wide(&path.to_string_lossy());
    let mut straight = bmp.bgra.clone();
    for px in straight.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    // SAFETY: COM calls on interfaces we own; `straight` outlives WritePixels.
    unsafe {
        let stream = f.CreateStream()?;
        stream.InitializeFromFilename(pcwstr(&p), GENERIC_WRITE.0)?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(::windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(bmp.width, bmp.height)?;
        let mut fmt: GUID = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WritePixels(bmp.height, bmp.width * 4, &straight)?;
        frame.Commit()?;
        enc.Commit()?;
    }
    Ok(())
}
