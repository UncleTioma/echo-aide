use std::cell::RefCell;

use windows::core::{Interface, Result};
use windows::Foundation::Size;
use windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionSurfaceBrush};
use windows_numerics::Matrix3x2;

use crate::metrics;
use crate::paint::{push_clip, Painter};
use crate::{Gfx, Rect};

type PaintFn = Box<dyn FnMut(&Painter<'_>) -> Result<()>>;

/// A premultiplied B8G8R8A8 drawing surface plus the closure that paints it, so it
/// can be painted again after a device loss or a DPI change.
pub struct Surface {
    surface: CompositionDrawingSurface,
    size_px: (u32, u32),
    scale: f32,
    painted_generation: u64,
    painter: RefCell<Option<PaintFn>>,
}

impl Surface {
    /// Size is in DIPs; the surface gets `ceil(size * scale)` pixels.
    pub fn new(gfx: &Gfx, w_dips: f32, h_dips: f32, scale: f32) -> Result<Surface> {
        let size_px = metrics::surface_px(w_dips, h_dips, scale);
        let surface = gfx.graphics_device().CreateDrawingSurface(
            Size { Width: size_px.0 as f32, Height: size_px.1 as f32 },
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            DirectXAlphaMode::Premultiplied,
        )?;
        Ok(Surface { surface, size_px, scale, painted_generation: gfx.generation(), painter: RefCell::new(None) })
    }

    /// For `WM_DPICHANGED`: resizes the surface to `size * dpi / 96` pixels and runs the
    /// stored closure again (it draws in DIPs, so the result is sharp). Visuals showing
    /// the surface must be resized to `size_px()` by the caller.
    pub fn set_dpi(&mut self, gfx: &Gfx, w_dips: f32, h_dips: f32, dpi: u32) -> Result<()> {
        let scale = metrics::dpi_scale(dpi);
        let size_px = metrics::surface_px(w_dips, h_dips, scale);
        if size_px != self.size_px {
            self.surface.Resize(SizeInt32 { Width: size_px.0 as i32, Height: size_px.1 as i32 })?;
        }
        self.size_px = size_px;
        self.scale = scale;
        self.repaint(gfx)
    }

    pub fn size_px(&self) -> (u32, u32) {
        self.size_px
    }

    pub fn raw(&self) -> &CompositionDrawingSurface {
        &self.surface
    }

    /// A brush showing this surface 1:1 (no stretching).
    pub fn brush(&self, gfx: &Gfx) -> Result<CompositionSurfaceBrush> {
        let brush = gfx.compositor().CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(windows::UI::Composition::CompositionStretch::None)?;
        Ok(brush)
    }

    /// Repaints only `area` (DIPs) with `f`, which draws in the surface's coordinates.
    /// Nothing is remembered: after a device loss (`is_stale`) the caller paints it all.
    pub fn paint_area(&mut self, gfx: &Gfx, area: Rect, f: impl FnOnce(&Painter<'_>) -> Result<()>) -> Result<()> {
        *self.painter.borrow_mut() = None;
        let px = |v: f32, max: u32| (v.max(0.0) as u32).min(max) as i32;
        let update = RECT {
            left: px((area.x * self.scale).floor(), self.size_px.0),
            top: px((area.y * self.scale).floor(), self.size_px.1),
            right: px(((area.x + area.w) * self.scale).ceil(), self.size_px.0),
            bottom: px(((area.y + area.h) * self.scale).ceil(), self.size_px.1),
        };
        if update.right <= update.left || update.bottom <= update.top {
            return Ok(());
        }
        let size = ((update.right - update.left) as u32, (update.bottom - update.top) as u32);
        let interop: ICompositionDrawingSurfaceInterop = self.surface.cast()?;
        let mut offset = POINT::default();
        // SAFETY: BeginDraw/EndDraw are paired below, also on error; both pointers are valid.
        let dc: ID2D1DeviceContext = unsafe { interop.BeginDraw(Some(&update), &mut offset)? };
        push_clip(&dc, metrics::draw_clip(size, (offset.x, offset.y)));
        let t = metrics::draw_transform(self.scale, (offset.x - update.left, offset.y - update.top));
        // SAFETY: valid dc between BeginDraw/EndDraw.
        unsafe {
            dc.SetTransform(&Matrix3x2 { M11: t[0], M12: t[1], M21: t[2], M22: t[3], M31: t[4], M32: t[5] });
        }
        let result = f(&Painter::new(&dc, gfx.dwrite()));
        // SAFETY: pops the clip pushed above, then ends the draw we began.
        unsafe {
            dc.SetTransform(&Matrix3x2::identity());
            dc.PopAxisAlignedClip();
            interop.EndDraw()?;
        }
        if result.is_ok() {
            self.painted_generation = gfx.generation();
        }
        result
    }

    /// Paints the whole surface with `f` and remembers `f` for `repaint`.
    pub fn paint(&mut self, gfx: &Gfx, f: impl FnMut(&Painter<'_>) -> Result<()> + 'static) -> Result<()> {
        *self.painter.borrow_mut() = Some(Box::new(f));
        self.repaint(gfx)
    }

    /// True when devices were rebuilt since the last paint.
    pub fn is_stale(&self, gfx: &Gfx) -> bool {
        self.painted_generation != gfx.generation()
    }

    /// Runs the stored closure again.
    pub fn repaint(&mut self, gfx: &Gfx) -> Result<()> {
        let mut slot = self.painter.borrow_mut();
        let Some(f) = slot.as_mut() else { return Ok(()) };
        let interop: ICompositionDrawingSurfaceInterop = self.surface.cast()?;
        let mut offset = POINT::default();
        // SAFETY: BeginDraw/EndDraw are paired below, also on error; `offset` is a valid out pointer.
        let dc: ID2D1DeviceContext = unsafe { interop.BeginDraw(None, &mut offset)? };
        let off = (offset.x, offset.y);
        push_clip(&dc, metrics::draw_clip(self.size_px, off));
        let t = metrics::draw_transform(self.scale, off);
        // SAFETY: valid dc between BeginDraw/EndDraw.
        unsafe {
            dc.SetTransform(&Matrix3x2 { M11: t[0], M12: t[1], M21: t[2], M22: t[3], M31: t[4], M32: t[5] });
        }
        let result = f(&Painter::new(&dc, gfx.dwrite()));
        // SAFETY: pops the clip pushed above, then ends the draw we began.
        unsafe {
            dc.SetTransform(&Matrix3x2::identity());
            dc.PopAxisAlignedClip();
            interop.EndDraw()?;
        }
        if result.is_ok() {
            self.painted_generation = gfx.generation();
        }
        result
    }
}
