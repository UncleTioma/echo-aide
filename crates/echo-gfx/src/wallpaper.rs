//! Wallpaper backdrop: the desktop picture, scaled down to cover one monitor, blurred once
//! with Direct2D and kept in a small drawing surface. Glass shows it through a
//! surface brush that is moved so the picture lines up with the screen.

use windows::core::{Interface, Result, GUID, PCWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COMPOSITE_MODE_SOURCE_OVER;
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, ID2D1Image, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_PROPERTY_TYPE_UNKNOWN,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::UI::Composition::CompositionSurfaceBrush;
use windows_numerics::Vector2;

use crate::{Color, Gfx, Painter, Rect, Surface};

/// Picture is drawn at 1/`DOWNSCALE` of the monitor; the brush scales it back up.
pub const DOWNSCALE: f32 = 4.0;

/// Size of the small surface for a monitor of `monitor_px`.
pub fn small_size(monitor_px: (u32, u32)) -> (u32, u32) {
    ((monitor_px.0 as f32 / DOWNSCALE).ceil().max(1.0) as u32, (monitor_px.1 as f32 / DOWNSCALE).ceil().max(1.0) as u32)
}

/// Size the decoded picture is scaled to so it covers `target` (aspect kept), and where the
/// centred crop starts. `(scaled_w, scaled_h, crop_x, crop_y)`.
pub fn cover_fit(src: (u32, u32), target: (u32, u32)) -> (u32, u32, u32, u32) {
    let (sw, sh) = (src.0.max(1) as f64, src.1.max(1) as f64);
    let k = (target.0 as f64 / sw).max(target.1 as f64 / sh);
    let w = ((sw * k).ceil() as u32).max(target.0);
    let h = ((sh * k).ceil() as u32).max(target.1);
    (w, h, (w - target.0) / 2, (h - target.1) / 2)
}

fn wallpaper_path() -> Option<Vec<u16>> {
    let mut buf = [0u16; 520];
    // SAFETY: the buffer is MAX_PATH*2 wide chars and the size says so.
    unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32 / 2,
            Some(buf.as_mut_ptr().cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
    }
    let n = buf.iter().position(|&c| c == 0)?;
    if n == 0 {
        return None;
    }
    let mut v = buf[..n].to_vec();
    v.push(0);
    Some(v)
}

fn paint_picture(p: &Painter<'_>, file: Option<&[u16]>, target: (u32, u32), sigma: f32) -> Result<()> {
    let Some(path) = file.map(<[u16]>::to_vec).or_else(wallpaper_path) else {
        p.clear();
        return p.fill_rounded_rect(
            Rect::new(0.0, 0.0, target.0 as f32, target.1 as f32),
            0.0,
            Color::hex(0x202430, 1.0),
        );
    };
    // SAFETY: COM calls on this thread with valid arguments; every object is released at scope end.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let dec =
            wic.CreateDecoderFromFilename(PCWSTR(path.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut iw, mut ih) = (0u32, 0u32);
        frame.GetSize(&mut iw, &mut ih)?;
        let (sw, sh, cx, cy) = cover_fit((iw, ih), target);
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant)?;
        let clipper = wic.CreateBitmapClipper()?;
        clipper.Initialize(
            &scaler,
            &WICRect { X: cx as i32, Y: cy as i32, Width: target.0 as i32, Height: target.1 as i32 },
        )?;
        let conv = wic.CreateFormatConverter()?;
        let fmt: GUID = GUID_WICPixelFormat32bppPBGRA;
        conv.Initialize(&clipper, &fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;

        let dc = p.dc;
        let bitmap = dc.CreateBitmapFromWicBitmap(&conv, None)?;
        let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        blur.SetInput(0, &bitmap, true);
        blur.SetValue(0, D2D1_PROPERTY_TYPE_UNKNOWN, &sigma.to_le_bytes())?;
        // Border mode HARD (1): the edges do not fade to transparent.
        blur.SetValue(2, D2D1_PROPERTY_TYPE_UNKNOWN, &1u32.to_le_bytes())?;
        p.clear();
        let image: ID2D1Image = blur.cast()?;
        dc.DrawImage(&image, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
    }
    Ok(())
}

/// A blurred, downscaled copy of the wallpaper for one monitor.
pub struct Wallpaper {
    surface: Surface,
}

impl Wallpaper {
    /// `monitor_px`: size of the monitor in pixels. `blur_px`: blur in monitor pixels.
    pub fn load(gfx: &Gfx, monitor_px: (u32, u32), blur_px: f32) -> Result<Wallpaper> {
        Self::create(gfx, None, monitor_px, blur_px)
    }

    /// Like [`load`](Self::load) with a picture of our own instead of the desktop's.
    pub fn from_file(gfx: &Gfx, path: &str, monitor_px: (u32, u32), blur_px: f32) -> Result<Wallpaper> {
        let wide = path.encode_utf16().chain(Some(0)).collect();
        Self::create(gfx, Some(wide), monitor_px, blur_px)
    }

    fn create(gfx: &Gfx, file: Option<Vec<u16>>, monitor_px: (u32, u32), blur_px: f32) -> Result<Wallpaper> {
        let small = small_size(monitor_px);
        let sigma = (blur_px / DOWNSCALE).max(0.5);
        let mut surface = Surface::new(gfx, small.0 as f32, small.1 as f32, 1.0)?;
        surface.paint(gfx, move |p| paint_picture(p, file.as_deref(), small, sigma))?;
        Ok(Wallpaper { surface })
    }

    /// A new brush over the shared surface, already scaled to monitor pixels. Each glass
    /// gets its own because each moves its brush.
    pub fn brush(&self, gfx: &Gfx) -> Result<CompositionSurfaceBrush> {
        let b = self.surface.brush(gfx)?;
        b.SetScale(Vector2 { X: DOWNSCALE, Y: DOWNSCALE })?;
        b.SetHorizontalAlignmentRatio(0.0)?;
        b.SetVerticalAlignmentRatio(0.0)?;
        Ok(b)
    }

    pub fn is_stale(&self, gfx: &Gfx) -> bool {
        self.surface.is_stale(gfx)
    }

    /// Paints again (after a device loss, or when the wallpaper changed).
    pub fn repaint(&mut self, gfx: &Gfx) -> Result<()> {
        self.surface.repaint(gfx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_surface_is_quarter() {
        assert_eq!(small_size((1920, 1080)), (480, 270));
        assert_eq!(small_size((2561, 1441)), (641, 361));
    }

    #[test]
    fn cover_fit_covers_and_centres() {
        // Wide picture on a 16:9 target: height decides, width is cropped.
        let (w, h, cx, cy) = cover_fit((4000, 2000), (480, 270));
        assert_eq!((h, cy), (270, 0));
        assert!(w >= 480 && cx == (w - 480) / 2);
        // Tall picture: width decides.
        let (w, h, cx, cy) = cover_fit((1000, 3000), (480, 270));
        assert_eq!((w, cx), (480, 0));
        assert!(h >= 270 && cy == (h - 270) / 2);
        // Exact fit.
        assert_eq!(cover_fit((480, 270), (480, 270)), (480, 270, 0, 0));
    }
}
