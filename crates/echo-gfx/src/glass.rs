//! Glass surfaces: card, island, panel.
//!
//! One `Glass` = shadow + clipped host (backdrop, tint, rim, content), every part bound by
//! `ExpressionAnimation`s to ONE property set with scalars `x y w h r` (pixels, window
//! coordinates) plus `s` (show/hide scale) and `wx wy` (window origin on its monitor, for
//! the wallpaper backdrop). Springs move the scalars; the parts cannot drift apart.

use echo_motion::Spring;
use windows::core::{Interface, Result, BOOL, HSTRING};
use windows::Foundation::TimeSpan;
use windows::Foundation::TypedEventHandler;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::{D2D1_PRIMITIVE_BLEND_COPY, D2D1_PRIMITIVE_BLEND_SOURCE_OVER};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::UI::Composition::{
    CompositionBrush, CompositionColorBrush, CompositionEffectBrush, CompositionGeometricClip, CompositionObject,
    CompositionRoundedRectangleGeometry, CompositionStretch, CompositionSurfaceBrush, ContainerVisual, ShapeVisual,
    SpriteVisual, Visual,
};
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_numerics::Vector2;

use crate::anim::{motion_prefs, Scalars};
use crate::effects::{BlurOptimization, BorderMode, CompositeMode, Effect};
use crate::wallpaper::Wallpaper;
use crate::{Color, Gfx, Painter, Rect, Surface};

const X: usize = 0;
const Y: usize = 1;
const W: usize = 2;
const H: usize = 3;
const R: usize = 4;
const S: usize = 5;
const WX: usize = 6;
const WY: usize = 7;

/// What is drawn behind the glass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// Blurred windows behind our window (`HostBackdropBrush`) plus our blur/saturation/tint.
    Live,
    /// The wallpaper blurred once, positioned in screen coordinates.
    Wallpaper,
    /// Flat colour. Also used whenever Windows transparency is off or high contrast is on.
    Solid,
}

/// Colours and sizes of a glass surface. Lengths are DIPs, multiplied by the scale at creation.
#[derive(Clone, Debug)]
pub struct GlassStyle {
    pub tint: Color,
    pub solid: Color,
    /// Extra blur of the backdrop, standard deviation in DIPs.
    pub blur: f32,
    pub saturation: f32,
    pub rim_top: Color,
    pub rim_bottom: Color,
    pub shadow: Color,
    pub shadow_pad: f32,
    pub shadow_dy: f32,
}

impl Default for GlassStyle {
    fn default() -> Self {
        GlassStyle {
            tint: Color::hex(0x14161e, 0.55),
            solid: Color::hex(0x1c1f2a, 1.0),
            blur: 12.0,
            saturation: 1.25,
            rim_top: Color::hex(0xffffff, 0.34),
            rim_bottom: Color::hex(0xffffff, 0.06),
            shadow: Color::hex(0x000000, 0.45),
            shadow_pad: 28.0,
            shadow_dy: 10.0,
        }
    }
}

/// Whether Windows allows transparency effects, and a change notification.
///
/// `on_change` is called on a pool thread when "Transparency effects" is toggled: post a
/// message to the UI thread there. High contrast has no event a Win32 app can subscribe to
/// (`AccessibilitySettings` fails with "Element not found" without a CoreWindow), so also
/// call `transparency_enabled` again on `WM_SETTINGCHANGE`.
pub struct Appearance {
    ui: UISettings,
    token: i64,
}

impl Appearance {
    pub fn new(on_change: impl Fn() + Send + Sync + 'static) -> Result<Appearance> {
        let ui = UISettings::new()?;
        let token = ui.AdvancedEffectsEnabledChanged(&TypedEventHandler::new(move |_, _| {
            on_change();
            Ok(())
        }))?;
        Ok(Appearance { ui, token })
    }

    /// False when glass must fall back to a solid colour.
    pub fn transparency_enabled(&self) -> bool {
        decide_transparency(self.ui.AdvancedEffectsEnabled().unwrap_or(true), high_contrast())
    }
}

impl Drop for Appearance {
    fn drop(&mut self) {
        let _ = self.ui.RemoveAdvancedEffectsEnabledChanged(self.token);
    }
}

fn high_contrast() -> bool {
    let size = std::mem::size_of::<HIGHCONTRASTW>() as u32;
    let mut hc = HIGHCONTRASTW { cbSize: size, ..Default::default() };
    // SAFETY: the structure carries its size and lives through the call.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size,
            Some((&mut hc as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && (hc.dwFlags.0 & HCF_HIGHCONTRASTON.0) != 0
}

/// True when Windows is set to dark: its background colour is dark.
pub fn system_dark() -> bool {
    UISettings::new()
        .and_then(|ui| ui.GetColorValue(UIColorType::Background))
        .map_or(true, |c| u32::from(c.R) + u32::from(c.G) + u32::from(c.B) < 384)
}

/// A Win32 window must opt in before `HostBackdropBrush` shows anything (Windows 11).
pub fn enable_host_backdrop(hwnd: HWND) -> Result<()> {
    let on = BOOL(1);
    // SAFETY: the attribute takes a BOOL, passed by pointer with its size.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&on as *const BOOL).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
    }
}

/// Transparency is on only with Windows effects on and high contrast off.
pub fn decide_transparency(effects_enabled: bool, high_contrast: bool) -> bool {
    effects_enabled && !high_contrast
}

/// The backdrop that is really shown for a request.
pub fn effective_backdrop(requested: Backdrop, transparency: bool, wallpaper_ready: bool) -> Backdrop {
    match requested {
        _ if !transparency => Backdrop::Solid,
        Backdrop::Wallpaper if !wallpaper_ready => Backdrop::Solid,
        other => other,
    }
}

/// Layers `(expand, alpha)` that, drawn largest first with source-over, build a soft shadow:
/// the cumulative opacity at distance `d` outside the edge follows `max_alpha * Phi(-d/sigma)`.
pub fn shadow_layers(pad: f32, sigma: f32, max_alpha: f32, n: usize) -> Vec<(f32, f32)> {
    let phi = |x: f32| 1.0 / (1.0 + (-1.702 * x).exp());
    let mut out = Vec::with_capacity(n);
    let mut prev = 0.0f32;
    for i in 0..n {
        let e = pad - (2.0 * pad) * (i as f32 / (n.max(2) - 1) as f32);
        let target = (max_alpha * phi(-e / sigma)).clamp(0.0, 0.999);
        let a = ((target - prev) / (1.0 - prev)).clamp(0.0, 1.0);
        prev = prev + a * (1.0 - prev);
        out.push((e, a));
    }
    out
}

/// Makes the pixels inside a rounded rectangle transparent.
fn erase_rounded_rect(p: &Painter<'_>, rect: Rect, radius: f32) -> Result<()> {
    // SAFETY: the primitive blend is switched and restored within one paint.
    unsafe { p.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY) };
    let result = p.fill_rounded_rect(rect, radius, Color::TRANSPARENT);
    // SAFETY: as above.
    unsafe { p.dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER) };
    result
}

fn expr(
    c: &windows::UI::Composition::Compositor,
    set: &windows::UI::Composition::CompositionPropertySet,
    text: &str,
) -> Result<windows::UI::Composition::ExpressionAnimation> {
    let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(text))?;
    e.SetReferenceParameter(&HSTRING::from("p"), set)?;
    Ok(e)
}

fn bind<T: Interface>(
    c: &windows::UI::Composition::Compositor,
    set: &windows::UI::Composition::CompositionPropertySet,
    obj: &T,
    prop: &str,
    text: &str,
) -> Result<()> {
    let o: CompositionObject = obj.cast()?;
    o.StartAnimation(&HSTRING::from(prop), &expr(c, set, text)?)
}

/// Backdrop → saturation → blur → tint, as one effect brush. Input parameter is "backdrop".
fn backdrop_brush(
    gfx: &Gfx,
    source: &CompositionBrush,
    style: &GlassStyle,
    scale: f32,
) -> Result<CompositionEffectBrush> {
    let src = Effect::source_parameter("backdrop")?;
    let sat = Effect::saturation("Sat", &src, style.saturation)?;
    let blur = Effect::gaussian_blur(
        "Blur",
        &sat.as_source()?,
        style.blur * scale,
        BlurOptimization::Balanced,
        BorderMode::Hard,
    )?;
    let tint = Effect::flood("Tint", style.tint)?;
    let mix = Effect::composite("Mix", CompositeMode::SourceOver, &[blur.as_source()?, tint.as_source()?])?;
    let brush = mix.create_brush(gfx.compositor(), &["Blur.BlurAmount", "Sat.Saturation"])?;
    brush.SetSourceParameter(&HSTRING::from("backdrop"), source)?;
    Ok(brush)
}

/// A glass card / island / panel.
pub struct Glass {
    compositor: windows::UI::Composition::Compositor,
    scalars: Scalars,
    root: ContainerVisual,
    host: ContainerVisual,
    body: SpriteVisual,
    tint: SpriteVisual,
    content: ContainerVisual,
    _rim: ShapeVisual,
    _shadow: SpriteVisual,
    shadow_surface: Surface,
    _clip: CompositionGeometricClip,
    _geometry: CompositionRoundedRectangleGeometry,
    style: GlassStyle,
    scale: f32,
    live: CompositionEffectBrush,
    solid: CompositionColorBrush,
    wallpaper_brush: Option<CompositionSurfaceBrush>,
    requested: Backdrop,
    transparency: bool,
    shown: Backdrop,
    over: bool,
}

impl Glass {
    /// Glass over the windows behind the window (`HostBackdropBrush`).
    /// `rect` and `radius` are in pixels of the window; `scale` is the monitor DPI scale.
    pub fn new(
        gfx: &Gfx,
        parent: &ContainerVisual,
        style: GlassStyle,
        rect: Rect,
        radius: f32,
        scale: f32,
    ) -> Result<Glass> {
        let host = gfx.compositor().CreateHostBackdropBrush()?;
        Self::build(gfx, parent, style, rect, radius, scale, host.cast()?, false)
    }

    /// Glass for a menu that opens over other visuals of the same window: its backdrop is
    /// what is drawn below it in the tree (`CreateBackdropBrush`), blurred again.
    pub fn over(
        gfx: &Gfx,
        parent: &ContainerVisual,
        style: GlassStyle,
        rect: Rect,
        radius: f32,
        scale: f32,
    ) -> Result<Glass> {
        let b = gfx.compositor().CreateBackdropBrush()?;
        Self::build(gfx, parent, style, rect, radius, scale, b.cast()?, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        gfx: &Gfx,
        parent: &ContainerVisual,
        style: GlassStyle,
        rect: Rect,
        radius: f32,
        scale: f32,
        source: CompositionBrush,
        over: bool,
    ) -> Result<Glass> {
        let c = gfx.compositor().clone();
        let scalars = Scalars::new(
            &c,
            &[
                ("x", rect.x),
                ("y", rect.y),
                ("w", rect.w),
                ("h", rect.h),
                ("r", radius),
                ("s", 1.0),
                ("wx", 0.0),
                ("wy", 0.0),
            ],
        )?;
        let set = scalars.set().clone();
        let pad = (style.shadow_pad * scale).round();
        let dy = (style.shadow_dy * scale).round().min(pad);

        // Shadow: nine-grid over a small bitmap painted once.
        // Insets must not exceed the sprite (w + 2 pad): shapes down to 2 × 20 DIP stay undistorted.
        let corner = (20.0 * scale).round();
        let size = 2.0 * (pad + corner) + (8.0 * scale).round();
        let mut shadow_surface = Surface::new(gfx, size, size, 1.0)?;
        let sc = style.shadow;
        shadow_surface.paint(gfx, move |p| {
            p.clear();
            for (e, a) in shadow_layers(pad, pad / 2.5, sc.a, 28) {
                let r = Rect::new(pad - e, pad - e, size - 2.0 * (pad - e), size - 2.0 * (pad - e));
                p.fill_rounded_rect(r, (corner + e).max(0.0), Color::rgba(sc.r, sc.g, sc.b, a))?;
            }
            // Cut out what lies under the body (the sprite sits `dy` lower than the glass), so
            // translucent bodies and a menu's backdrop brush never pick up their own shadow.
            erase_rounded_rect(p, Rect::new(pad, pad - dy, size - 2.0 * pad, size - 2.0 * pad), corner)
        })?;
        let grid = c.CreateNineGridBrush()?;
        // The nine-grid stretches its source, so the 1:1 brush must be set to fill.
        let source_brush = shadow_surface.brush(gfx)?;
        source_brush.SetStretch(CompositionStretch::Fill)?;
        grid.SetSource(&source_brush)?;
        // Nothing under the body: a menu's backdrop brush would pick up its own shadow.
        grid.SetIsCenterHollow(true)?;
        let inset = pad + corner;
        grid.SetLeftInset(inset)?;
        grid.SetRightInset(inset)?;
        grid.SetTopInset(inset - dy)?;
        grid.SetBottomInset(inset + dy)?;
        let shadow = c.CreateSpriteVisual()?;
        shadow.SetBrush(&grid)?;
        bind(&c, &set, &shadow, "Offset", &format!("Vector3(p.x - {pad}, p.y - {pad} + {dy}, 0)"))?;
        bind(&c, &set, &shadow, "Size", &format!("Vector2(Max(p.w + {}, 0), Max(p.h + {}, 0))", 2.0 * pad, 2.0 * pad))?;

        // Clipped host with everything inside.
        let host = c.CreateContainerVisual()?;
        bind(&c, &set, &host, "Offset", "Vector3(p.x, p.y, 0)")?;
        bind(&c, &set, &host, "Size", "Vector2(Max(p.w, 0), Max(p.h, 0))")?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        bind(&c, &set, &geometry, "Size", "Vector2(Max(p.w, 0), Max(p.h, 0))")?;
        bind(
            &c,
            &set,
            &geometry,
            "CornerRadius",
            "Vector2(Clamp(p.r, 0, Min(p.w, p.h) * 0.5), Clamp(p.r, 0, Min(p.w, p.h) * 0.5))",
        )?;
        let clip = c.CreateGeometricClipWithGeometry(&geometry)?;
        host.SetClip(&clip)?;

        let body = c.CreateSpriteVisual()?;
        bind(&c, &set, &body, "Size", "Vector2(Max(p.w, 0), Max(p.h, 0))")?;
        let live = backdrop_brush(gfx, &source, &style, scale)?;
        let solid = c.CreateColorBrushWithColor(to_ui_color(style.solid))?;
        body.SetBrush(&live)?;

        let tint = c.CreateSpriteVisual()?;
        bind(&c, &set, &tint, "Size", "Vector2(Max(p.w, 0), Max(p.h, 0))")?;
        tint.SetBrush(&c.CreateColorBrushWithColor(to_ui_color(style.tint))?)?;
        tint.SetIsVisible(false)?;

        // Rim: 1 px inner stroke with a vertical gradient (light edge on top).
        let rim = c.CreateShapeVisual()?;
        bind(&c, &set, &rim, "Size", "Vector2(Max(p.w, 0), Max(p.h, 0))")?;
        let rim_geometry = c.CreateRoundedRectangleGeometry()?;
        rim_geometry.SetOffset(Vector2 { X: 0.5, Y: 0.5 })?;
        bind(&c, &set, &rim_geometry, "Size", "Vector2(Max(p.w - 1, 0), Max(p.h - 1, 0))")?;
        bind(
            &c,
            &set,
            &rim_geometry,
            "CornerRadius",
            "Vector2(Clamp(p.r - 0.5, 0, Min(p.w, p.h) * 0.5), Clamp(p.r - 0.5, 0, Min(p.w, p.h) * 0.5))",
        )?;
        let shape = c.CreateSpriteShapeWithGeometry(&rim_geometry)?;
        let gradient = c.CreateLinearGradientBrush()?;
        gradient.SetMappingMode(windows::UI::Composition::CompositionMappingMode::Relative)?;
        gradient.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        gradient.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
        gradient
            .ColorStops()?
            .Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, to_ui_color(style.rim_top))?)?;
        gradient
            .ColorStops()?
            .Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, to_ui_color(style.rim_bottom))?)?;
        shape.SetStrokeBrush(&gradient)?;
        shape.SetStrokeThickness(1.0)?;
        rim.Shapes()?.Append(&shape)?;

        let content = c.CreateContainerVisual()?;

        let kids = host.Children()?;
        kids.InsertAtTop(&body)?;
        kids.InsertAtTop(&tint)?;
        kids.InsertAtTop(&content)?;
        kids.InsertAtTop(&rim)?;

        // Root carries show/hide scale about the glass centre.
        let root = c.CreateContainerVisual()?;
        bind(&c, &set, &root, "CenterPoint", "Vector3(p.x + p.w * 0.5, p.y + p.h * 0.5, 0)")?;
        bind(&c, &set, &root, "Scale", "Vector3(p.s, p.s, 1)")?;
        root.Children()?.InsertAtTop(&shadow)?;
        root.Children()?.InsertAtTop(&host)?;
        parent.Children()?.InsertAtTop(&root)?;

        let mut g = Glass {
            compositor: c,
            scalars,
            root,
            host,
            body,
            tint,
            content,
            _rim: rim,
            _shadow: shadow,
            shadow_surface,
            _clip: clip,
            _geometry: geometry,
            style,
            scale,
            live,
            solid,
            wallpaper_brush: None,
            requested: Backdrop::Live,
            transparency: true,
            shown: Backdrop::Live,
            over,
        };
        g.apply_backdrop()?;
        Ok(g)
    }

    /// Everything inside the glass; add visuals relative to the glass's top-left corner.
    /// Clipped to the rounded shape.
    pub fn content(&self) -> &ContainerVisual {
        &self.content
    }

    /// The top visual (scale and opacity of the whole glass live here).
    pub fn visual(&self) -> &ContainerVisual {
        &self.root
    }

    /// The clipped host; useful to reorder against other visuals.
    pub fn host(&self) -> &ContainerVisual {
        &self.host
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Where the glass is heading, in window pixels.
    pub fn target_rect(&self) -> (Rect, f32) {
        let s = &self.scalars;
        (Rect::new(s.target(X), s.target(Y), s.target(W), s.target(H)), s.target(R))
    }

    /// True while a spring is still running.
    pub fn is_moving(&self) -> bool {
        self.scalars.is_moving()
    }

    /// Springs to `rect` and `radius`. Scalars already at their target are left alone
    /// (a spring from a value to the same value must never be started).
    pub fn animate_to(&mut self, rect: Rect, radius: f32, spring: Spring) -> Result<()> {
        for (i, v) in [(X, rect.x), (Y, rect.y), (W, rect.w), (H, rect.h), (R, radius)] {
            self.scalars.animate(i, v, spring)?;
        }
        Ok(())
    }

    /// Sets `rect` and `radius` at once (1 ms animations).
    pub fn put(&mut self, rect: Rect, radius: f32) -> Result<()> {
        for (i, v) in [(X, rect.x), (Y, rect.y), (W, rect.w), (H, rect.h), (R, radius)] {
            self.scalars.put(i, v)?;
        }
        Ok(())
    }

    pub fn bounce(&mut self, from_scale: f32, spring: Spring) -> Result<()> {
        self.scalars.animate_from(S, from_scale, 1.0, spring)
    }

    pub fn fade(&self, from: Option<f32>, to: f32, secs: f64) -> Result<()> {
        let a = self.compositor.CreateScalarKeyFrameAnimation()?;
        if let Some(from) = from {
            a.InsertKeyFrame(0.0, from)?;
        }
        a.InsertKeyFrame(1.0, to)?;
        let secs = if secs <= 0.0 { 0.001 } else { secs };
        a.SetDuration(TimeSpan { Duration: (secs * 1e7).round().max(1.0) as i64 })?;
        self.root.StartAnimation(&HSTRING::from("Opacity"), &a)
    }

    pub fn reset_scale(&mut self) -> Result<()> {
        self.scalars.put(S, 1.0)
    }

    /// Window origin on its monitor in pixels; keeps the wallpaper lined up with the screen.
    pub fn set_screen_origin(&mut self, window_on_monitor: (f32, f32)) -> Result<()> {
        self.scalars.put(WX, window_on_monitor.0)?;
        self.scalars.put(WY, window_on_monitor.1)
    }

    /// Show or hide with opacity and a small scale. `spring` drives the scale; opacity is a
    /// 140 ms fade (`instant` jumps).
    pub fn set_visible(&mut self, visible: bool, instant: bool, spring: Spring) -> Result<()> {
        let (to_s, to_o) = if visible { (1.0, 1.0) } else { (0.94, 0.0) };
        let fade = self.compositor.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(1.0, to_o)?;
        let secs = if instant { 0.001 } else { motion_prefs().fade_secs(0.14) };
        fade.SetDuration(TimeSpan { Duration: (secs * 1e7).round() as i64 })?;
        self.root.StartAnimation(&HSTRING::from("Opacity"), &fade)?;
        if instant {
            self.scalars.put(S, to_s)
        } else {
            self.scalars.animate(S, to_s, spring)
        }
    }

    /// Asks for a backdrop; Solid is used instead when transparency is off.
    pub fn set_backdrop(&mut self, backdrop: Backdrop, wallpaper: Option<&Wallpaper>, gfx: &Gfx) -> Result<()> {
        if let Some(w) = wallpaper {
            if self.wallpaper_brush.is_none() {
                let b = w.brush(gfx)?;
                bind(&self.compositor, self.scalars.set(), &b, "Offset", "Vector2(-(p.x + p.wx), -(p.y + p.wy))")?;
                self.wallpaper_brush = Some(b);
            }
        }
        self.requested = backdrop;
        self.apply_backdrop()
    }

    /// Call when `Appearance::transparency_enabled` may have changed.
    pub fn set_transparency(&mut self, enabled: bool) -> Result<()> {
        if self.transparency == enabled {
            return Ok(());
        }
        self.transparency = enabled;
        self.apply_backdrop()
    }

    /// The backdrop on screen now (after the transparency fallback).
    pub fn shown_backdrop(&self) -> Backdrop {
        self.shown
    }

    fn apply_backdrop(&mut self) -> Result<()> {
        let shown = effective_backdrop(self.requested, self.transparency, self.wallpaper_brush.is_some());
        match shown {
            Backdrop::Live => {
                self.body.SetBrush(&self.live)?;
                self.tint.SetIsVisible(false)?;
            }
            Backdrop::Wallpaper => {
                if let Some(b) = &self.wallpaper_brush {
                    self.body.SetBrush(b)?;
                }
                self.tint.SetIsVisible(true)?;
            }
            Backdrop::Solid => {
                self.body.SetBrush(&self.solid)?;
                self.tint.SetIsVisible(false)?;
            }
        }
        self.shown = shown;
        Ok(())
    }

    /// Extra backdrop blur in DIPs (animatable; stays at `style.blur` unless called).
    pub fn set_blur(&self, dips: f32) -> Result<()> {
        self.live.Properties()?.InsertScalar(&HSTRING::from("Blur.BlurAmount"), dips * self.scale)
    }

    /// Repaints the shadow after a device loss. Returns true when something was repainted.
    pub fn on_devices_changed(&mut self, gfx: &Gfx) -> Result<bool> {
        if self.shadow_surface.is_stale(gfx) {
            self.shadow_surface.repaint(gfx)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// True for a menu glass made with [`Glass::over`].
    pub fn is_over(&self) -> bool {
        self.over
    }

    pub fn style(&self) -> &GlassStyle {
        &self.style
    }

    /// Removes the glass from its parent.
    pub fn remove(&self, parent: &ContainerVisual) -> Result<()> {
        let v: Visual = self.root.cast()?;
        parent.Children()?.Remove(&v)
    }
}

fn to_ui_color(c: Color) -> windows::UI::Color {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    windows::UI::Color { A: b(c.a), R: b(c.r), G: b(c.g), B: b(c.b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparency_off_forces_solid() {
        assert_eq!(effective_backdrop(Backdrop::Live, false, true), Backdrop::Solid);
        assert_eq!(effective_backdrop(Backdrop::Wallpaper, false, true), Backdrop::Solid);
        assert_eq!(effective_backdrop(Backdrop::Live, true, false), Backdrop::Live);
        assert_eq!(effective_backdrop(Backdrop::Wallpaper, true, false), Backdrop::Solid);
        assert_eq!(effective_backdrop(Backdrop::Wallpaper, true, true), Backdrop::Wallpaper);
    }

    #[test]
    fn high_contrast_or_no_effects_means_no_transparency() {
        assert!(decide_transparency(true, false));
        assert!(!decide_transparency(false, false));
        assert!(!decide_transparency(true, true));
    }

    #[test]
    fn shadow_layers_build_a_monotonic_soft_edge() {
        let layers = shadow_layers(28.0, 11.2, 0.45, 28);
        assert_eq!(layers.len(), 28);
        // Drawn largest first; every alpha is valid.
        assert!(layers.windows(2).all(|w| w[0].0 > w[1].0));
        assert!(layers.iter().all(|(_, a)| (0.0..=1.0).contains(a)));
        // Cumulative opacity at the innermost layer approaches max_alpha, outermost is faint.
        let mut acc = 0.0f32;
        let mut first = 0.0;
        for (i, (_, a)) in layers.iter().enumerate() {
            acc = acc + a * (1.0 - acc);
            if i == 0 {
                first = acc;
            }
        }
        assert!(first < 0.05, "outer edge too strong: {first}");
        assert!((acc - 0.45).abs() < 0.03, "centre alpha {acc}");
    }
}
