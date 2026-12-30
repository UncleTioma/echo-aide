//! Offscreen rendering: the same `Painter` API, but into a D2D bitmap with no window,
//! no compositor and no swap chain, then read back and encoded as PNG.
use std::cell::RefCell;
use std::mem::ManuallyDrop;

use windows::core::{Error, Interface, Result};
use windows::Win32::Foundation::{E_FAIL, HMODULE};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1Factory1, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_MAP_OPTIONS_READ,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::{D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION};
use windows::Win32::Graphics::DirectWrite::{DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows_numerics::Matrix3x2;

use crate::image::{encode_png, ensure_com};
use crate::metrics;
use crate::painter::{Color, Painter};

/// Premultiplied BGRA pixels, tightly packed.
pub struct Raster {
    pub w: u32,
    pub h: u32,
    pub pbgra: Vec<u8>,
}

struct Offscreen {
    dc: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
    // Kept alive for the context.
    _factory: ID2D1Factory1,
}

// Never dropped by the TLS destructor, see `painter::SHARED`.
thread_local! {
    static DEVICE: ManuallyDrop<RefCell<Option<Offscreen>>> = const { ManuallyDrop::new(RefCell::new(None)) };
}

pub(crate) fn release_thread_device() {
    DEVICE.with(|d| {
        // Skipped when called from inside a paint closure (the device is in use).
        if let Ok(mut d) = d.try_borrow_mut() {
            *d = None;
        }
    });
}

fn create_offscreen() -> Result<Offscreen> {
    ensure_com();
    // SAFETY: plain factory/device creation; out pointers are valid locals.
    unsafe {
        let mut d3d = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut d3d),
            None,
            None,
        )?;
        let d3d = d3d.ok_or_else(|| Error::from(E_FAIL))?;
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dxgi: IDXGIDevice = d3d.cast()?;
        let device = factory.CreateDevice(&dxgi)?;
        let dc = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        Ok(Offscreen { dc, dwrite, _factory: factory })
    }
}

fn bitmap_props(options: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        colorContext: std::mem::ManuallyDrop::new(None),
    }
}

/// Paints `f` into a `w_dips` x `h_dips` surface at `scale` (1.5 = 150 % DPI) and returns the
/// pixels. `bg` None keeps it transparent. Same `Painter` API as on-screen surfaces.
pub fn render_raster(
    w_dips: f32,
    h_dips: f32,
    scale: f32,
    bg: Option<Color>,
    f: impl FnOnce(&Painter<'_>) -> Result<()>,
) -> Result<Raster> {
    DEVICE.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = Some(create_offscreen()?);
        }
        let off = slot.as_ref().expect("just created");
        let (w, h) = metrics::surface_px(w_dips, h_dips, scale);
        let dc = &off.dc;
        // SAFETY: bitmap and context calls on live objects; BeginDraw/EndDraw are paired
        // below (EndDraw also runs when `f` failed); the mapped memory is read before Unmap.
        unsafe {
            let size = D2D_SIZE_U { width: w, height: h };
            let target: ID2D1Bitmap1 = dc.CreateBitmap(size, None, 0, &bitmap_props(D2D1_BITMAP_OPTIONS_TARGET))?;
            dc.SetTarget(&target);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.BeginDraw();
            dc.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: 0.0, M32: 0.0 });
            let result = {
                let p = Painter::new(dc, &off.dwrite);
                p.clear();
                if let Some(c) = bg {
                    p.fill_rect(crate::Rect::new(0.0, 0.0, w_dips, h_dips), c)?;
                }
                f(&p)
            };
            dc.SetTransform(&Matrix3x2::identity());
            let end = dc.EndDraw(None, None);
            dc.SetTarget(None);
            result?;
            end?;

            let cpu: ID2D1Bitmap1 = dc.CreateBitmap(
                size,
                None,
                0,
                &bitmap_props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
            )?;
            cpu.CopyFromBitmap(None, &target, None)?;
            let mapped = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut pbgra = vec![0u8; (w as usize) * (h as usize) * 4];
            for y in 0..h as usize {
                let src = std::slice::from_raw_parts(mapped.bits.add(y * mapped.pitch as usize), w as usize * 4);
                pbgra[y * w as usize * 4..(y + 1) * w as usize * 4].copy_from_slice(src);
            }
            cpu.Unmap()?;
            Ok(Raster { w, h, pbgra })
        }
    })
}

/// Like `render_raster`, encoded as a PNG.
pub fn render_png(
    w_dips: f32,
    h_dips: f32,
    scale: f32,
    bg: Option<Color>,
    f: impl FnOnce(&Painter<'_>) -> Result<()>,
) -> Result<Vec<u8>> {
    let r = render_raster(w_dips, h_dips, scale, bg, f)?;
    encode_png(r.w, r.h, &r.pbgra)
}
