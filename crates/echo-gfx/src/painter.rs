//! Drawing primitives. One `Painter` wraps a D2D device context that is between
//! `BeginDraw` and `EndDraw`; the same API serves compositor surfaces and offscreen
//! PNG rendering. All coordinates are DIPs, the scale is already in the transform.
use std::cell::RefCell;
use std::mem::ManuallyDrop;

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_BEZIER_SEGMENT, D2D1_BORDER_MODE_HARD, D2D1_COLOR_F, D2D1_COMPOSITE_MODE_SOURCE_COPY,
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    D2D1_FILL_MODE_WINDING, D2D1_GRADIENT_STOP, D2D_RECT_F, D2D_RECT_U, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1GaussianBlur, ID2D1Bitmap1, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
    D2D1_GAUSSIANBLUR_PROP_BORDER_MODE, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_PROPERTY_TYPE_ENUM, D2D1_PROPERTY_TYPE_FLOAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Brush, ID2D1DeviceContext, ID2D1Geometry, ID2D1GradientStopCollection1, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BRUSH_PROPERTIES, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_CAP_STYLE_ROUND,
    D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED, D2D1_COLOR_SPACE_SRGB, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND,
    D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::IDWriteFactory;
use windows_numerics::{Matrix3x2, Vector2};

/// Straight (non-premultiplied) RGBA, 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
        Color { r, g, b, a }
    }

    /// From 0xRRGGBB and an alpha.
    pub fn hex(rgb: u32, a: f32) -> Color {
        Color {
            r: ((rgb >> 16) & 0xff) as f32 / 255.0,
            g: ((rgb >> 8) & 0xff) as f32 / 255.0,
            b: (rgb & 0xff) as f32 / 255.0,
            a,
        }
    }

    pub fn with_alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }

    pub(crate) fn d2d(self) -> D2D1_COLOR_F {
        D2D1_COLOR_F { r: self.r, g: self.g, b: self.b, a: self.a }
    }
}

/// Rectangle in DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn center(self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn inset(self, d: f32) -> Rect {
        Rect { x: self.x + d, y: self.y + d, w: (self.w - 2.0 * d).max(0.0), h: (self.h - 2.0 * d).max(0.0) }
    }

    pub(crate) fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    /// 0..1 along the gradient.
    pub pos: f32,
    pub color: Color,
}

impl GradientStop {
    pub const fn new(pos: f32, color: Color) -> GradientStop {
        GradientStop { pos, color }
    }
}

/// Fill source for shapes. `Color` converts into `Brush::Solid`.
#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    Solid(Color),
    Linear { from: (f32, f32), to: (f32, f32), stops: Vec<GradientStop> },
    Radial { center: (f32, f32), radius: (f32, f32), stops: Vec<GradientStop> },
}

impl From<Color> for Brush {
    fn from(c: Color) -> Brush {
        Brush::Solid(c)
    }
}

impl Brush {
    pub fn linear(from: (f32, f32), to: (f32, f32), stops: &[GradientStop]) -> Brush {
        Brush::Linear { from, to, stops: stops.to_vec() }
    }

    pub fn radial(center: (f32, f32), radius: (f32, f32), stops: &[GradientStop]) -> Brush {
        Brush::Radial { center, radius, stops: stops.to_vec() }
    }
}

/// Point on a circle; `deg` 0 is 12 o'clock and grows clockwise.
pub(crate) fn arc_point(cx: f32, cy: f32, r: f32, deg: f32) -> (f32, f32) {
    let a = deg.to_radians();
    (cx + r * a.sin(), cy - r * a.cos())
}

#[derive(Clone, Copy)]
enum Pushed {
    AxisClip,
    Layer,
}

/// Per-thread device objects reused between paints (brush, stroke style). Keyed by the
/// device/factory they belong to, so a device rebuild drops them on the next use.
#[derive(Default)]
struct Shared {
    brush: Option<(usize, ID2D1SolidColorBrush)>,
    round_stroke: Option<(usize, ID2D1StrokeStyle)>,
}

// `ManuallyDrop`: releasing COM objects from a TLS destructor (at thread/process exit, under
// the loader lock, after the devices' owner is gone) crashes or hangs. Only
// `release_thread_caches` drops them.
thread_local! {
    static SHARED: ManuallyDrop<RefCell<Shared>> = ManuallyDrop::new(RefCell::new(Shared::default()));
}

/// Drops the cached device objects, text layouts and the offscreen device of this thread.
/// Call it when devices are torn down, or before a short-lived thread that painted ends
/// (otherwise those objects stay allocated until the process exits).
pub fn release_thread_caches() {
    SHARED.with(|s| *s.borrow_mut() = Shared::default());
    crate::text::release_thread_caches();
    crate::render::release_thread_device();
}

/// Drawing calls valid between `BeginDraw` and `EndDraw`. All coordinates are DIPs;
/// the scale and the surface's update offset are already in the device transform.
pub struct Painter<'a> {
    pub(crate) dc: &'a ID2D1DeviceContext,
    pub(crate) dwrite: &'a IDWriteFactory,
    stack: RefCell<Vec<Pushed>>,
}

impl<'a> Painter<'a> {
    pub fn new(dc: &'a ID2D1DeviceContext, dwrite: &'a IDWriteFactory) -> Painter<'a> {
        // Grayscale AA: surfaces have alpha, ClearType is not allowed there, and it makes
        // on-screen and offscreen text identical.
        // SAFETY: simple setter on the live context.
        unsafe { dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        Painter { dc, dwrite, stack: RefCell::new(Vec::new()) }
    }

    /// The raw device context, for effects and anything this API does not cover.
    pub fn dc(&self) -> &ID2D1DeviceContext {
        self.dc
    }

    pub fn dwrite(&self) -> &IDWriteFactory {
        self.dwrite
    }

    fn device_key(&self) -> Result<usize> {
        // SAFETY: simple getter on the live context.
        Ok(unsafe { self.dc.GetDevice()? }.as_raw() as usize)
    }

    /// Sets the pixels of the whole drawable area to transparent.
    pub fn clear(&self) {
        // SAFETY: valid colour pointer for the call; clip set by the surface limits it.
        unsafe { self.dc.Clear(Some(&Color::TRANSPARENT.d2d())) };
    }

    /// The shared solid brush, recoloured. One brush per device, never one per call.
    pub(crate) fn solid(&self, color: Color) -> Result<ID2D1SolidColorBrush> {
        let key = self.device_key()?;
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if let Some((k, b)) = &s.brush {
                if *k == key {
                    // SAFETY: valid brush and colour pointer.
                    unsafe { b.SetColor(&color.d2d()) };
                    return Ok(b.clone());
                }
            }
            // SAFETY: valid colour pointer; the brush belongs to this device.
            let b = unsafe { self.dc.CreateSolidColorBrush(&color.d2d(), None)? };
            s.brush = Some((key, b.clone()));
            Ok(b)
        })
    }

    fn stops(&self, stops: &[GradientStop]) -> Result<ID2D1GradientStopCollection1> {
        let raw: Vec<D2D1_GRADIENT_STOP> =
            stops.iter().map(|s| D2D1_GRADIENT_STOP { position: s.pos, color: s.color.d2d() }).collect();
        // SAFETY: slice valid for the call.
        unsafe {
            self.dc.CreateGradientStopCollection(
                &raw,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_COLOR_SPACE_SRGB,
                D2D1_BUFFER_PRECISION_8BPC_UNORM,
                D2D1_EXTEND_MODE_CLAMP,
                D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
            )
        }
    }

    pub(crate) fn brush(&self, b: &Brush) -> Result<ID2D1Brush> {
        match b {
            Brush::Solid(c) => self.solid(*c)?.cast(),
            Brush::Linear { from, to, stops } => {
                let coll = self.stops(stops)?;
                let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: from.0, Y: from.1 },
                    endPoint: Vector2 { X: to.0, Y: to.1 },
                };
                let common = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
                // SAFETY: pointers valid for the call.
                unsafe { self.dc.CreateLinearGradientBrush(&props, Some(&common), &coll)?.cast() }
            }
            Brush::Radial { center, radius, stops } => {
                let coll = self.stops(stops)?;
                let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: Vector2 { X: center.0, Y: center.1 },
                    gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                    radiusX: radius.0,
                    radiusY: radius.1,
                };
                let common = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::identity() };
                // SAFETY: pointers valid for the call.
                unsafe { self.dc.CreateRadialGradientBrush(&props, Some(&common), &coll)?.cast() }
            }
        }
    }

    fn round_stroke(&self) -> Result<ID2D1StrokeStyle> {
        // SAFETY: simple getter.
        let factory = unsafe { self.dc.GetFactory()? };
        let key = factory.as_raw() as usize;
        SHARED.with(|s| {
            let mut s = s.borrow_mut();
            if let Some((k, st)) = &s.round_stroke {
                if *k == key {
                    return Ok(st.clone());
                }
            }
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                ..Default::default()
            };
            // SAFETY: props pointer valid for the call.
            let st = unsafe { factory.CreateStrokeStyle(&props, None)? };
            s.round_stroke = Some((key, st.clone()));
            Ok(st)
        })
    }

    // ---- shapes ----------------------------------------------------------------

    pub fn fill_rect(&self, rect: Rect, brush: impl Into<Brush>) -> Result<()> {
        let b = self.brush(&brush.into())?;
        // SAFETY: valid pointers for the call.
        unsafe { self.dc.FillRectangle(&rect.d2d(), &b) };
        Ok(())
    }

    pub fn fill_rounded_rect(&self, rect: Rect, radius: f32, brush: impl Into<Brush>) -> Result<()> {
        let rr = D2D1_ROUNDED_RECT { rect: rect.d2d(), radiusX: radius, radiusY: radius };
        let b = self.brush(&brush.into())?;
        // SAFETY: pointers valid for the call.
        unsafe { self.dc.FillRoundedRectangle(&rr, &b) };
        Ok(())
    }

    pub fn stroke_rounded_rect(&self, rect: Rect, radius: f32, width: f32, brush: impl Into<Brush>) -> Result<()> {
        // Inset by half the stroke so it stays inside `rect`.
        let h = width / 2.0;
        let inner = rect.inset(h);
        let rr =
            D2D1_ROUNDED_RECT { rect: inner.d2d(), radiusX: (radius - h).max(0.0), radiusY: (radius - h).max(0.0) };
        let b = self.brush(&brush.into())?;
        // SAFETY: as above.
        unsafe { self.dc.DrawRoundedRectangle(&rr, &b, width, None) };
        Ok(())
    }

    pub fn draw_line(
        &self,
        a: (f32, f32),
        b: (f32, f32),
        width: f32,
        brush: impl Into<Brush>,
        round_caps: bool,
    ) -> Result<()> {
        let br = self.brush(&brush.into())?;
        let style = if round_caps { Some(self.round_stroke()?) } else { None };
        // SAFETY: pointers valid for the call.
        unsafe {
            self.dc.DrawLine(Vector2 { X: a.0, Y: a.1 }, Vector2 { X: b.0, Y: b.1 }, &br, width, style.as_ref());
        }
        Ok(())
    }

    pub fn fill_circle(&self, center: (f32, f32), radius: f32, brush: impl Into<Brush>) -> Result<()> {
        let e = D2D1_ELLIPSE { point: Vector2 { X: center.0, Y: center.1 }, radiusX: radius, radiusY: radius };
        let b = self.brush(&brush.into())?;
        // SAFETY: valid pointers.
        unsafe { self.dc.FillEllipse(&e, &b) };
        Ok(())
    }

    /// Circle outline centred on `radius` (the stroke straddles it).
    pub fn stroke_circle(&self, center: (f32, f32), radius: f32, width: f32, brush: impl Into<Brush>) -> Result<()> {
        let e = D2D1_ELLIPSE { point: Vector2 { X: center.0, Y: center.1 }, radiusX: radius, radiusY: radius };
        let b = self.brush(&brush.into())?;
        // SAFETY: valid pointers.
        unsafe { self.dc.DrawEllipse(&e, &b, width, None) };
        Ok(())
    }

    /// Fills SVG path data drawn in a `view`-sized square, stretched into `rect`.
    pub fn fill_svg_path(&self, d: &str, view: f32, rect: Rect, brush: impl Into<Brush>) -> Result<()> {
        use crate::svg_path::Segment;
        let (kx, ky) = (rect.w / view, rect.h / view);
        let at = |p: (f32, f32)| Vector2 { X: rect.x + p.0 * kx, Y: rect.y + p.1 * ky };
        // SAFETY: factory/geometry/sink calls on live objects; every figure is ended and the
        // sink is closed before use.
        let geom: ID2D1Geometry = unsafe {
            let factory = self.dc.GetFactory()?;
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            // SVG's default rule; the default of D2D is alternate.
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            let (mut open, mut start) = (false, (0.0, 0.0));
            for segment in crate::svg_path::parse(d) {
                if let Segment::Move(p) = segment {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(at(p), D2D1_FIGURE_BEGIN_FILLED);
                    (open, start) = (true, p);
                    continue;
                }
                if segment == Segment::Close {
                    if open {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    continue;
                }
                // Drawing after a close continues from where that figure started.
                if !open {
                    sink.BeginFigure(at(start), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                match segment {
                    Segment::Line(p) => sink.AddLine(at(p)),
                    Segment::Cubic(a, b, p) => {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: at(a), point2: at(b), point3: at(p) })
                    }
                    Segment::Quad(c, p) => {
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: at(c), point2: at(p) })
                    }
                    Segment::Arc { radius, rotation, large, sweep, to } => sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: at(to),
                        size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F {
                            width: radius.0 * kx,
                            height: radius.1 * ky,
                        },
                        rotationAngle: rotation,
                        sweepDirection: if sweep {
                            D2D1_SWEEP_DIRECTION_CLOCKWISE
                        } else {
                            D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                        },
                        arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    }),
                    Segment::Move(_) | Segment::Close => {}
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            path.cast()?
        };
        let b = self.brush(&brush.into())?;
        // SAFETY: valid pointers.
        unsafe { self.dc.FillGeometry(&geom, &b, None) };
        Ok(())
    }

    /// Arc of a circle: `start_deg` 0 is 12 o'clock, positive `sweep_deg` goes clockwise.
    /// Round caps by default, which is what progress rings want.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_arc(
        &self,
        center: (f32, f32),
        radius: f32,
        start_deg: f32,
        sweep_deg: f32,
        width: f32,
        brush: impl Into<Brush>,
        round_caps: bool,
    ) -> Result<()> {
        let brush = brush.into();
        if sweep_deg.abs() >= 359.99 {
            return self.stroke_circle(center, radius, width, brush);
        }
        if sweep_deg.abs() < 0.01 {
            return Ok(());
        }
        // A negative sweep is the same arc drawn from its other end.
        let (start, sweep) = if sweep_deg < 0.0 { (start_deg + sweep_deg, -sweep_deg) } else { (start_deg, sweep_deg) };
        let p0 = arc_point(center.0, center.1, radius, start);
        let p1 = arc_point(center.0, center.1, radius, start + sweep);
        // SAFETY: factory/geometry/sink calls on live objects; the sink is closed before use.
        let geom: ID2D1Geometry = unsafe {
            let factory = self.dc.GetFactory()?;
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(Vector2 { X: p0.0, Y: p0.1 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { X: p1.0, Y: p1.1 },
                size: windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: radius, height: radius },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if sweep > 180.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            path.cast()?
        };
        let b = self.brush(&brush)?;
        let style = if round_caps { Some(self.round_stroke()?) } else { None };
        // SAFETY: valid pointers.
        unsafe { self.dc.DrawGeometry(&geom, &b, width, style.as_ref()) };
        Ok(())
    }

    /// Progress ring: a full track circle plus a round-capped arc from 12 o'clock.
    pub fn progress_ring(
        &self,
        center: (f32, f32),
        radius: f32,
        width: f32,
        progress: f32,
        track: impl Into<Brush>,
        fill: impl Into<Brush>,
    ) -> Result<()> {
        self.stroke_circle(center, radius, width, track)?;
        let p = progress.clamp(0.0, 1.0);
        if p > 0.0 {
            self.stroke_arc(center, radius, 0.0, 360.0 * p, width, fill, true)?;
        }
        Ok(())
    }

    // ---- clip and layers -------------------------------------------------------

    /// Axis-aligned clip. Pair with `pop_clip`.
    pub fn push_clip(&self, rect: Rect) {
        // SAFETY: valid rect pointer.
        unsafe { self.dc.PushAxisAlignedClip(&rect.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        self.stack.borrow_mut().push(Pushed::AxisClip);
    }

    /// Rounded clip (a layer with a geometry mask; costs an intermediate surface the size
    /// of `rect`, so keep it small and short-lived). Pair with `pop_clip`.
    pub fn push_rounded_clip(&self, rect: Rect, radius: f32) -> Result<()> {
        if radius <= 0.0 {
            self.push_clip(rect);
            return Ok(());
        }
        // SAFETY: factory call on a live context.
        let geom: ID2D1Geometry = unsafe {
            let factory = self.dc.GetFactory()?;
            factory
                .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                    rect: rect.d2d(),
                    radiusX: radius,
                    radiusY: radius,
                })?
                .cast()?
        };
        self.push_layer(rect, 1.0, Some(geom))
    }

    /// Everything drawn until `pop_clip` is composed with `opacity` (0..1).
    pub fn push_opacity(&self, bounds: Rect, opacity: f32) -> Result<()> {
        self.push_layer(bounds, opacity, None)
    }

    fn push_layer(&self, bounds: Rect, opacity: f32, mask: Option<ID2D1Geometry>) -> Result<()> {
        let params = D2D1_LAYER_PARAMETERS1 {
            contentBounds: bounds.d2d(),
            geometricMask: std::mem::ManuallyDrop::new(mask),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        // SAFETY: params valid for the call; D2D 1.1 allocates the layer itself when none is given.
        unsafe { self.dc.PushLayer(&params, None) };
        // PushLayer does not take ownership of the mask; release our reference.
        drop(std::mem::ManuallyDrop::into_inner(params.geometricMask));
        self.stack.borrow_mut().push(Pushed::Layer);
        Ok(())
    }

    /// Blurs what is already painted inside `rect` (CSS `backdrop-filter`). `sigma` is the
    /// standard deviation in DIPs. Call it outside opacity layers: their content is not read.
    pub fn blur_behind(&self, rect: Rect, sigma: f32) -> Result<()> {
        // SAFETY: calls on a live context between BeginDraw and EndDraw; out pointers are
        // valid locals; the transform is restored before returning.
        unsafe {
            let mut t = Matrix3x2::identity();
            self.dc.GetTransform(&mut t);
            // Surfaces sit at an offset inside a shared atlas, so work in target pixels.
            let left = (rect.x * t.M11 + t.M31).round().max(0.0) as u32;
            let top = (rect.y * t.M22 + t.M32).round().max(0.0) as u32;
            let width = (rect.w * t.M11).round() as u32;
            let height = (rect.h * t.M22).round() as u32;
            if width == 0 || height == 0 {
                return Ok(());
            }
            self.dc.Flush(None, None)?;
            let target: ID2D1Bitmap1 = self.dc.GetTarget()?.cast()?;
            let size = target.GetPixelSize();
            let width = width.min(size.width.saturating_sub(left));
            let height = height.min(size.height.saturating_sub(top));
            if width == 0 || height == 0 {
                return Ok(());
            }
            let (mut dpi_x, mut dpi_y) = (96.0, 96.0);
            self.dc.GetDpi(&mut dpi_x, &mut dpi_y);
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: target.GetPixelFormat(),
                dpiX: dpi_x,
                dpiY: dpi_y,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: ManuallyDrop::new(None),
            };
            let copy = self.dc.CreateBitmap(D2D_SIZE_U { width, height }, None, 0, &props)?;
            let source = D2D_RECT_U { left, top, right: left + width, bottom: top + height };
            copy.CopyFromBitmap(None, &target, Some(&source))?;
            let blur = self.dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            blur.SetInput(0, &copy, true);
            let deviation = (sigma * t.M11).to_le_bytes();
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &deviation)?;
            let border = D2D1_BORDER_MODE_HARD.0.to_le_bytes();
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &border)?;
            let image = blur.GetOutput()?;
            let unit = 96.0 / dpi_x;
            let at = Vector2 { X: left as f32 * unit, Y: top as f32 * unit };
            self.dc.SetTransform(&Matrix3x2::identity());
            self.dc.DrawImage(&image, Some(&at), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_COPY);
            self.dc.SetTransform(&t);
        }
        Ok(())
    }

    /// Pops the most recent clip / opacity layer.
    pub fn pop_clip(&self) {
        let top = self.stack.borrow_mut().pop();
        // SAFETY: pops exactly what was pushed.
        unsafe {
            match top {
                Some(Pushed::AxisClip) => self.dc.PopAxisAlignedClip(),
                Some(Pushed::Layer) => self.dc.PopLayer(),
                None => {}
            }
        }
    }

    /// Runs `f` inside a clip.
    pub fn with_clip<T>(&self, rect: Rect, radius: f32, f: impl FnOnce(&Painter<'_>) -> Result<T>) -> Result<T> {
        self.push_rounded_clip(rect, radius)?;
        let r = f(self);
        self.pop_clip();
        r
    }

    /// Runs `f` inside an opacity layer.
    pub fn with_opacity<T>(&self, bounds: Rect, opacity: f32, f: impl FnOnce(&Painter<'_>) -> Result<T>) -> Result<T> {
        self.push_opacity(bounds, opacity)?;
        let r = f(self);
        self.pop_clip();
        r
    }
}

impl Drop for Painter<'_> {
    fn drop(&mut self) {
        // Unbalanced pushes would make EndDraw fail; pop what the caller left open.
        while !self.stack.borrow().is_empty() {
            self.pop_clip();
        }
    }
}

pub(crate) fn push_clip(dc: &ID2D1DeviceContext, clip: [f32; 4]) {
    let r = D2D_RECT_F { left: clip[0], top: clip[1], right: clip[2], bottom: clip[3] };
    // SAFETY: valid rect pointer; transform is still identity here.
    unsafe { dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_points_start_at_top_and_go_clockwise() {
        let (x, y) = arc_point(10.0, 10.0, 5.0, 0.0);
        assert!((x - 10.0).abs() < 1e-4 && (y - 5.0).abs() < 1e-4);
        let (x, y) = arc_point(10.0, 10.0, 5.0, 90.0);
        assert!((x - 15.0).abs() < 1e-4 && (y - 10.0).abs() < 1e-4);
        let (x, y) = arc_point(10.0, 10.0, 5.0, 180.0);
        assert!((x - 10.0).abs() < 1e-4 && (y - 15.0).abs() < 1e-4);
    }

    #[test]
    fn color_hex_and_alpha() {
        let c = Color::hex(0xff8000, 0.5);
        assert!((c.r - 1.0).abs() < 1e-6 && (c.g - 128.0 / 255.0).abs() < 1e-6 && c.b == 0.0 && c.a == 0.5);
        assert_eq!(c.with_alpha(1.0).a, 1.0);
    }
}
