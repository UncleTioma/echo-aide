//! The one smooth scroller (widgets page, settings): the list is painted into strips, and a
//! scroll only moves their parent on a compositor spring. No painting per frame, nothing
//! ticks. Below it is the panel's own picture, above it whatever was drawn after the list.

use std::collections::{btree_map::Entry, BTreeMap, HashMap};

use echo_core::smooth_scroll as math;
use echo_gfx::anim::Scalars;
use echo_gfx::windows::core::{Interface, Result, HSTRING};
use echo_gfx::windows::Foundation::TimeSpan;
use echo_gfx::windows::UI::Composition::{
    CompositionLinearGradientBrush, Compositor, ContainerVisual, SpriteVisual, Visual,
};
use echo_gfx::{Gfx, Image, Surface};
use echo_motion::Spring;
use echo_ui::{Color, DrawOp, ImageId, Point, Rect};
use windows_numerics::{Vector2, Vector3};

use super::damage::{bounds, Drawn, Repaint};
use super::perf;

/// The thumb stays this long after a scroll, the last part fading.
const THUMB_MS: i64 = 900;
/// The thumb's distance from the right edge.
const THUMB_INSET: f32 = 3.0;

/// Where the list is in the panel and how it is scrolled, DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollSpec {
    pub viewport: Rect,
    pub scroll: f32,
    pub content_h: f32,
    /// The still scroll bar the view drew (for offline pictures); the layer has its own.
    pub bar: Option<Rect>,
    pub thumb: Color,
    /// What lies behind the list: the edges fade into it.
    pub background: Color,
    /// No overshoot.
    pub calm: bool,
    /// Another content (section, search): the offset jumps instead of gliding.
    pub key: u64,
}

pub struct Split {
    /// The panel without the list and without what lies over it.
    pub base: Vec<DrawOp>,
    /// The list in content coordinates: the same whatever the scroll.
    pub content: Vec<DrawOp>,
    pub over: Vec<DrawOp>,
}

/// Cuts the picture at the clip that is the list's viewport.
pub fn split(ops: &[DrawOp], spec: &ScrollSpec) -> Option<Split> {
    let at = ops.iter().position(|op| matches!(op, DrawOp::PushClip { rect, .. } if *rect == spec.viewport))?;
    let mut depth = 0;
    let end = at
        + ops[at..].iter().position(|op| {
            match op {
                DrawOp::PushClip { .. } => depth += 1,
                DrawOp::PopClip => depth -= 1,
                _ => {}
            }
            depth == 0
        })?;
    let (dx, dy) = (-spec.viewport.x, spec.scroll - spec.viewport.y);
    let bar = |op: &DrawOp| matches!(op, DrawOp::FillRRect { rect, .. } if Some(*rect) == spec.bar);
    Some(Split {
        base: ops[..at].to_vec(),
        content: ops[at + 1..end].iter().map(|op| moved(op, dx, dy)).collect(),
        over: ops[end + 1..].iter().filter(|op| !bar(op)).cloned().collect(),
    })
}

/// The part of `content` that shows in the strip from `y` to `y + h`, in its coordinates.
pub fn strip_ops(content: &[DrawOp], y: f32, h: f32) -> Vec<DrawOp> {
    // A pixel of slack for strokes and glyph overhang.
    let meets = |r: &Rect| r.bottom() + 1.0 > y && r.y - 1.0 < y + h;
    let mut out = Vec::new();
    // Depth inside a clip group that is left out.
    let mut skipped = 0;
    for op in content {
        match op {
            DrawOp::PushClip { rect, .. } if skipped > 0 || !meets(rect) => skipped += 1,
            DrawOp::PopClip if skipped > 0 => skipped -= 1,
            _ if skipped > 0 => {}
            DrawOp::PushClip { .. } => out.push(moved(op, 0.0, -y)),
            _ if bounds(op).is_some_and(|r| !meets(&r)) => {}
            _ => out.push(moved(op, 0.0, -y)),
        }
    }
    out
}

/// `op` shifted, snapped to 1/16 DIP so that float noise does not count as a change.
pub(super) fn moved(op: &DrawOp, dx: f32, dy: f32) -> DrawOp {
    let snap = |v: f32| (v * 16.0).round() / 16.0;
    let rect = |r: &mut Rect| *r = Rect::new(snap(r.x + dx), snap(r.y + dy), snap(r.w), snap(r.h));
    let point = |p: &mut Point| *p = Point::new(snap(p.x + dx), snap(p.y + dy));
    let mut op = op.clone();
    match &mut op {
        DrawOp::FillRRect { rect: r, .. }
        | DrawOp::StrokeRRect { rect: r, .. }
        | DrawOp::Serif { rect: r, .. }
        | DrawOp::Text { rect: r, .. }
        | DrawOp::Glyph { rect: r, .. }
        | DrawOp::Image { rect: r, .. }
        | DrawOp::Path { rect: r, .. }
        | DrawOp::PushClip { rect: r, .. }
        | DrawOp::Shadow { rect: r, .. }
        | DrawOp::Blur { rect: r, .. } => rect(r),
        DrawOp::Line { a, b, .. } => {
            point(a);
            point(b);
        }
        DrawOp::Arc { center, .. } => point(center),
        DrawOp::Math { origin, .. } => point(origin),
        DrawOp::PopClip | DrawOp::PushOpacity(_) | DrawOp::PopOpacity => {}
    }
    op
}

pub(super) struct Sheet {
    pub(super) visual: SpriteVisual,
    surface: Option<Surface>,
    size: (f32, f32),
    drawn: Drawn,
}

impl Sheet {
    pub(super) fn new(gfx: &Gfx) -> Result<Sheet> {
        let visual = gfx.compositor().CreateSpriteVisual()?;
        Ok(Sheet { visual, surface: None, size: (0.0, 0.0), drawn: Drawn::default() })
    }

    pub(super) fn update(
        &mut self,
        gfx: &Gfx,
        size: (f32, f32),
        scale: f32,
        ops: Vec<DrawOp>,
        images: &HashMap<ImageId, Image>,
    ) -> Result<Repaint> {
        let px = echo_gfx::metrics::surface_px(size.0, size.1, scale);
        let keep = self.size == size && self.surface.as_ref().is_some_and(|s| s.size_px() == px && !s.is_stale(gfx));
        if !keep {
            let surface = Surface::new(gfx, size.0, size.1, scale)?;
            self.visual.SetBrush(&surface.brush(gfx)?)?;
            self.visual.SetSize(Vector2 { X: px.0 as f32, Y: px.1 as f32 })?;
            (self.surface, self.size) = (Some(surface), size);
        }
        let Some(surface) = &mut self.surface else { return Ok(Repaint::Skipped) };
        self.drawn.paint(gfx, surface, size, ops, images, !keep)
    }
}

/// Pixel geometry of the parts that do not depend on the offset.
#[derive(Clone, Copy, PartialEq)]
struct Geometry {
    window: (f32, f32, f32, f32),
    track: f32,
    thumb_h: f32,
    thumb: Color,
    background: Color,
    scale: f32,
}

pub struct ScrollLayer {
    window: ContainerVisual,
    scroller: ContainerVisual,
    strips: BTreeMap<usize, Sheet>,
    top: SpriteVisual,
    bottom: SpriteVisual,
    thumb: SpriteVisual,
    over: Sheet,
    /// `y`: the offset, `max`: its limit; pixels.
    scalars: Scalars,
    geometry: Option<Geometry>,
    /// Where the offset was last sent (pixels) and for which content.
    target: Option<(f32, u64)>,
}

const Y: usize = 0;
const MAX: usize = 1;

/// Binds `property` of `visual` to an expression over the scroll scalars (`p`).
fn bind(visual: &Visual, scalars: &Scalars, property: &str, expression: &str, constants: &[(&str, f32)]) -> Result<()> {
    let compositor = visual.Compositor()?;
    let a = compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(expression))?;
    a.SetReferenceParameter(&HSTRING::from("p"), scalars.set())?;
    for (name, value) in constants {
        a.SetScalarParameter(&HSTRING::from(*name), *value)?;
    }
    visual.StartAnimation(&HSTRING::from(property), &a)
}

/// A vertical gradient from `color` to nothing (`down`), or the other way round.
fn gradient(compositor: &Compositor, color: Color, down: bool) -> Result<CompositionLinearGradientBrush> {
    let brush = compositor.CreateLinearGradientBrush()?;
    brush.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
    brush.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
    let stops = brush.ColorStops()?;
    for (at, alpha) in [(0.0, if down { color.a } else { 0.0 }), (1.0, if down { 0.0 } else { color.a })] {
        stops.Append(
            &compositor.CreateColorGradientStopWithOffsetAndColor(at, ui_color(Color { a: alpha, ..color }))?,
        )?;
    }
    Ok(brush)
}

fn ui_color(c: Color) -> echo_gfx::windows::UI::Color {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    echo_gfx::windows::UI::Color { A: byte(c.a), R: byte(c.r), G: byte(c.g), B: byte(c.b) }
}

impl ScrollLayer {
    pub fn new(gfx: &Gfx, host: &SpriteVisual) -> Result<ScrollLayer> {
        let compositor = gfx.compositor();
        let window = compositor.CreateContainerVisual()?;
        window.SetClip(&compositor.CreateInsetClip()?)?;
        let scroller = compositor.CreateContainerVisual()?;
        let (top, bottom) = (compositor.CreateSpriteVisual()?, compositor.CreateSpriteVisual()?);
        let thumb = compositor.CreateSpriteVisual()?;
        thumb.SetOpacity(0.0)?;
        let over = Sheet::new(gfx)?;
        let children = window.Children()?;
        children.InsertAtTop(&scroller.cast::<Visual>()?)?;
        for sprite in [&top, &bottom, &thumb] {
            children.InsertAtTop(&sprite.cast::<Visual>()?)?;
        }
        let children = host.Children()?;
        children.RemoveAll()?;
        children.InsertAtTop(&window.cast::<Visual>()?)?;
        children.InsertAtTop(&over.visual.cast::<Visual>()?)?;
        let scalars = Scalars::new(compositor, &[("y", 0.0), ("max", 0.0)])?;
        // Whole pixels keep the text sharp.
        let v: Visual = scroller.cast()?;
        bind(&v, &scalars, "Offset", "Vector3(0, -Floor(p.y + 0.5), 0)", &[])?;
        Ok(ScrollLayer {
            window,
            scroller,
            strips: BTreeMap::new(),
            top,
            bottom,
            thumb,
            over,
            scalars,
            geometry: None,
            target: None,
        })
    }

    /// Sizes, brushes and bindings of the window, the fades and the thumb.
    fn arrange(&mut self, gfx: &Gfx, g: Geometry) -> Result<()> {
        if self.geometry == Some(g) {
            return Ok(());
        }
        let compositor = gfx.compositor();
        let (x, y, w, h) = g.window;
        self.window.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        self.window.SetSize(Vector2 { X: w, Y: h })?;
        let fade = (math::FADE * g.scale).round();
        for (sprite, down, at) in [(&self.top, true, 0.0), (&self.bottom, false, h - fade)] {
            sprite.SetBrush(&gradient(compositor, g.background, down)?)?;
            sprite.SetSize(Vector2 { X: w, Y: fade })?;
            sprite.SetOffset(Vector3 { X: 0.0, Y: at, Z: 0.0 })?;
        }
        // No fade at an end that has been reached.
        bind(&self.top.cast()?, &self.scalars, "Opacity", "Clamp(p.y / fade, 0, 1)", &[("fade", fade)])?;
        let under = "Clamp((p.max - p.y) / fade, 0, 1)";
        bind(&self.bottom.cast()?, &self.scalars, "Opacity", under, &[("fade", fade)])?;

        let width = (math::THUMB_W * g.scale).round();
        self.thumb.SetBrush(&compositor.CreateColorBrushWithColor(ui_color(g.thumb))?)?;
        self.thumb.SetSize(Vector2 { X: width, Y: g.thumb_h })?;
        let shape = compositor.CreateRoundedRectangleGeometry()?;
        shape.SetSize(Vector2 { X: width, Y: g.thumb_h })?;
        shape.SetCornerRadius(Vector2 { X: width / 2.0, Y: width / 2.0 })?;
        self.thumb.SetClip(&compositor.CreateGeometricClipWithGeometry(&shape)?)?;
        let at = w - width - (THUMB_INSET * g.scale).round();
        let follow = "Vector3(x, Clamp(p.y / Max(p.max, 1), 0, 1) * track, 0)";
        bind(&self.thumb.cast()?, &self.scalars, "Offset", follow, &[("x", at), ("track", g.track)])?;
        self.geometry = Some(g);
        Ok(())
    }

    fn flash_thumb(&self, gfx: &Gfx) -> Result<()> {
        let a = gfx.compositor().CreateScalarKeyFrameAnimation()?;
        a.InsertExpressionKeyFrame(0.0, &HSTRING::from("this.StartingValue"))?;
        a.InsertKeyFrame(0.08, 1.0)?;
        a.InsertKeyFrame(0.6, 1.0)?;
        a.InsertKeyFrame(1.0, 0.0)?;
        a.SetDuration(TimeSpan { Duration: THUMB_MS * 10_000 })?;
        self.thumb.cast::<Visual>()?.StartAnimation(&HSTRING::from("Opacity"), &a)
    }

    /// Paints the strips the way from here to the new position needs, drops far ones.
    fn paint_strips(
        &mut self,
        gfx: &Gfx,
        spec: &ScrollSpec,
        from: f32,
        content: &[DrawOp],
        scale: f32,
        images: &HashMap<ImageId, Image>,
    ) -> Result<(usize, usize)> {
        let (view, total) = (spec.viewport, spec.content_h);
        let needed = math::needed(from, spec.scroll, view.h, total);
        let kept = math::kept(&needed, total);
        let children = self.scroller.Children()?;
        let far: Vec<usize> = self.strips.keys().copied().filter(|i| !kept.contains(i)).collect();
        for i in far {
            if let Some(sheet) = self.strips.remove(&i) {
                children.Remove(&sheet.visual.cast::<Visual>()?)?;
            }
        }
        let mut painted = 0;
        for i in needed {
            let sheet = match self.strips.entry(i) {
                Entry::Occupied(at) => at.into_mut(),
                Entry::Vacant(at) => {
                    let sheet = Sheet::new(gfx)?;
                    children.InsertAtTop(&sheet.visual.cast::<Visual>()?)?;
                    at.insert(sheet)
                }
            };
            let (y, h) = (i as f32 * math::STRIP, math::strip_height(i, total));
            sheet.visual.SetOffset(Vector3 { X: 0.0, Y: (y * scale).round(), Z: 0.0 })?;
            let done = sheet.update(gfx, (view.w, h), scale, strip_ops(content, y, h), images)?;
            painted += usize::from(done != Repaint::Skipped);
        }
        Ok((painted, self.strips.len()))
    }

    /// Brings the layers up to the recorded picture and springs to the scroll position.
    pub fn sync(
        &mut self,
        gfx: &Gfx,
        spec: ScrollSpec,
        parts: (Vec<DrawOp>, Vec<DrawOp>),
        panel: (f32, f32),
        scale: f32,
        images: &HashMap<ImageId, Image>,
    ) -> Result<()> {
        let v = spec.viewport;
        let px = |d: f32| (d * scale).round();
        let content_h = spec.content_h.max(v.h);
        let max = px(content_h - v.h).max(0.0);
        let to = px(spec.scroll).clamp(0.0, max);
        let (thumb_h, track) = math::thumb(v.h, content_h).map_or((0.0, 0.0), |(h, t)| (px(h), px(t)));
        // Offsets are pixels: at another scale the old ones mean nothing.
        let rescaled = self.geometry.is_some_and(|g| g.scale != scale);
        self.arrange(
            gfx,
            Geometry {
                window: (px(v.x), px(v.y), px(v.w), px(v.h)),
                track,
                thumb_h,
                thumb: spec.thumb,
                background: spec.background,
                scale,
            },
        )?;
        // New content, or a limit that moved under the old position: no glide.
        let jump = rescaled || self.target.is_none_or(|(old, key)| key != spec.key || old > max);
        let from = if jump { spec.scroll } else { self.scalars.value(Y) / scale };
        let spec = ScrollSpec { content_h, ..spec };
        let (painted, strips) = self.paint_strips(gfx, &spec, from, &parts.0, scale, images)?;
        let over = self.over.update(gfx, panel, scale, parts.1, images)?;
        perf::note(format_args!("strips={painted}/{strips} over={over}"));
        self.scalars.put(MAX, max)?;
        if rescaled || self.target.map(|t| t.0) != Some(to) {
            if jump {
                self.scalars.put(Y, to)?;
            } else {
                let zeta = if spec.calm { math::ZETA_CALM } else { math::ZETA };
                // Carries position and speed over from a spring still on its way.
                self.scalars.animate(Y, to, Spring::new(math::OMEGA, zeta))?;
                self.flash_thumb(gfx)?;
            }
        }
        self.target = Some((to, spec.key));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::damage::{damage, Damage};
    use echo_ui::Color;

    fn fill(y: f32, a: f32) -> DrawOp {
        DrawOp::FillRRect {
            rect: Rect::new(10.0, y, 20.0, 20.0),
            radius: 0.0,
            color: Color { r: 0.0, g: 0.0, b: 0.0, a },
        }
    }

    fn spec(scroll: f32) -> ScrollSpec {
        ScrollSpec {
            viewport: Rect::new(10.0, 100.0, 200.0, 300.0),
            scroll,
            content_h: 900.0,
            bar: Some(Rect::new(200.0, 110.0, 5.0, 50.0)),
            thumb: Color::hex(0, 1.0),
            background: Color::hex(0, 1.0),
            calm: false,
            key: 0,
        }
    }

    fn picture(scroll: f32) -> Vec<DrawOp> {
        let clip = |rect| DrawOp::PushClip { rect, radius: 0.0 };
        vec![
            fill(0.0, 1.0),
            clip(spec(0.0).viewport),
            clip(Rect::new(10.0, 120.3 - scroll, 50.0, 50.0)),
            fill(120.3 - scroll, 0.5),
            DrawOp::PopClip,
            DrawOp::PopClip,
            fill(500.0, 1.0),
        ]
    }

    #[test]
    fn scrolled_list_keeps_the_same_content() {
        let a = split(&picture(0.0), &spec(0.0)).unwrap();
        let b = split(&picture(96.0), &spec(96.0)).unwrap();
        assert_eq!((a.base.len(), a.content.len(), a.over.len()), (1, 3, 1));
        assert_eq!(a.content, b.content);
        assert_eq!(damage(&a.content, &b.content), Damage::None);
        assert!(split(&picture(0.0), &ScrollSpec { viewport: Rect::new(0.0, 0.0, 1.0, 1.0), ..spec(0.0) }).is_none());
    }

    #[test]
    fn the_still_bar_is_left_out() {
        let mut ops = picture(0.0);
        ops.push(DrawOp::FillRRect { rect: spec(0.0).bar.unwrap(), radius: 2.0, color: Color::hex(0, 1.0) });
        assert_eq!(split(&ops, &spec(0.0)).unwrap().over.len(), 1);
    }

    #[test]
    fn a_strip_holds_only_what_it_shows() {
        let clip = DrawOp::PushClip { rect: Rect::new(0.0, 600.0, 50.0, 50.0), radius: 0.0 };
        let content = [fill(10.0, 1.0), clip, fill(610.0, 1.0), DrawOp::PopClip, fill(470.0, 1.0)];
        // The strip border cuts the last square: both strips draw it.
        assert_eq!(strip_ops(&content, 0.0, 480.0), [fill(10.0, 1.0), fill(470.0, 1.0)]);
        let second = strip_ops(&content, 480.0, 480.0);
        assert_eq!(second.len(), 4);
        assert_eq!(second.last(), Some(&fill(-10.0, 1.0)));
    }

    #[test]
    fn only_changed_pixels_are_repainted() {
        let old = [fill(0.0, 1.0), fill(100.0, 1.0)];
        let new = [fill(0.0, 1.0), fill(100.0, 0.5)];
        assert_eq!(damage(&old, &new), Damage::Area(Rect::new(8.0, 98.0, 24.0, 24.0)));
        assert_eq!(damage(&old, &new[..1]), Damage::Area(Rect::new(8.0, 98.0, 24.0, 24.0)));
    }
}

#[cfg(test)]
mod gallery_tests {
    use super::*;
    use crate::shell::damage::{damage, Damage};
    use crate::shell::view::{self, BarData, Msg, PanelKind};
    use echo_ui::{Input, RecordingCanvas, Session, Theme};

    /// The real widgets page: scrolling changes nothing in the list's own picture.
    #[test]
    fn scrolling_the_gallery_repaints_no_list() {
        let data = BarData { edit: Some(Default::default()), ..crate::shell::render::sample_data() };
        let bounds = Rect::new(0.0, 0.0, 1120.0, 860.0);
        let mut session = Session::<Msg>::new();
        let mut list = |scroll: f32| {
            data.edit.as_ref().unwrap().scroll.set(scroll);
            let mut canvas = RecordingCanvas::new();
            session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
                view::panel(ui, &data, PanelKind::Gallery);
            });
            let spec = crate::shell::gallery_view::scroll_spec(&data, bounds, &Theme::dark()).unwrap();
            (split(&canvas.ops, &spec).unwrap(), spec)
        };
        let (top, spec) = list(0.0);
        assert!(spec.content_h > spec.viewport.h && !top.content.is_empty());
        let (down, _) = list(96.0);
        assert_eq!(damage(&top.content, &down.content), Damage::None);
        assert_eq!(top.base, down.base);
    }
}

/// Headless: real surfaces and animations on a compositor that shows nothing.
#[cfg(test)]
mod headless_tests {
    use super::*;
    use crate::shell::canvas::{replay, MeasuredCanvas, PainterCanvas};
    use crate::shell::damage::{damage, Damage};
    use crate::shell::settings_ui::SettingsPage;
    use crate::shell::view::{self, BarData, Msg, PanelKind};
    use echo_core::settings_form::Section;
    use echo_ui::{Input, Session, Theme};
    use std::time::Instant;

    const SCALE: f32 = 1.5;
    const PANEL: (f32, f32) = (1120.0, 860.0);

    fn gallery_data() -> BarData {
        BarData { edit: Some(Default::default()), ..crate::shell::render::sample_data() }
    }

    fn gallery(gfx: &Gfx, data: &BarData, session: &mut Session<Msg>, scroll: f32) -> (Vec<DrawOp>, ScrollSpec) {
        let bounds = Rect::new(0.0, 0.0, PANEL.0, PANEL.1);
        data.edit.as_ref().unwrap().scroll.set(scroll);
        let mut canvas = MeasuredCanvas::new(gfx);
        session.paint(&mut canvas, &Theme::dark(), SCALE, &Input::default(), &[], bounds, |ui| {
            view::panel(ui, data, PanelKind::Gallery);
        });
        let spec = crate::shell::gallery_view::scroll_spec(data, bounds, &Theme::dark()).unwrap();
        (canvas.rec.ops, spec)
    }

    fn draw(p: &echo_gfx::Painter<'_>, ops: &[DrawOp], data: &BarData) -> Result<()> {
        let mut canvas = PainterCanvas::new(p).with_images(&data.images);
        replay(ops, &mut canvas);
        canvas.error.map_or(Ok(()), Err)
    }

    /// Strips put together show what one painting of the whole panel shows.
    #[test]
    fn strips_look_like_the_direct_picture() {
        let gfx = Gfx::new().unwrap();
        let data = gallery_data();
        let mut session = Session::<Msg>::new();
        gallery(&gfx, &data, &mut session, 0.0);
        // Far enough to have a strip border inside the view.
        let max = data.edit.as_ref().unwrap().scroll_max.get();
        let scroll = 300.0f32.min(max);
        let (ops, spec) = gallery(&gfx, &data, &mut session, scroll);
        // With the still bar kept, to compare like with like.
        let split = split(&ops, &ScrollSpec { bar: None, ..spec }).unwrap();
        let v = spec.viewport;
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.work");
        std::fs::create_dir_all(&out).unwrap();
        let direct = echo_gfx::render_raster(PANEL.0, PANEL.1, SCALE, None, |p| draw(p, &ops, &data)).unwrap();
        let strips = math::needed(scroll, scroll, v.h, spec.content_h);
        assert!(strips.len() > 1);
        let tiled = echo_gfx::render_raster(PANEL.0, PANEL.1, SCALE, None, |p| {
            draw(p, &split.base, &data)?;
            p.push_clip(echo_gfx::Rect::new(v.x, v.y, v.w, v.h));
            for i in strips.clone() {
                let (y, h) = (i as f32 * math::STRIP, math::strip_height(i, spec.content_h));
                let top = v.y - scroll + y;
                p.push_clip(echo_gfx::Rect::new(v.x, top, v.w, h));
                let ops: Vec<_> = strip_ops(&split.content, y, h).iter().map(|op| moved(op, v.x, top)).collect();
                draw(p, &ops, &data)?;
                p.pop_clip();
            }
            p.pop_clip();
            draw(p, &split.over, &data)
        })
        .unwrap();
        for (name, raster) in [("gallery-direct", &direct), ("gallery-strips", &tiled)] {
            let png = echo_gfx::encode_png(raster.w, raster.h, &raster.pbgra).unwrap();
            std::fs::write(out.join(format!("{name}-mid-scroll.png")), png).unwrap();
        }
        let wrong = direct.pbgra.chunks(4).zip(tiled.pbgra.chunks(4)).filter(|(a, b)| a != b).count();
        println!("scroll {scroll} of {max}: {wrong} pixels differ");
        assert!(wrong < (direct.w * direct.h) as usize / 1000, "{wrong}");
    }

    #[test]
    fn layer_syncs_gallery_scrolls() {
        let gfx = Gfx::new().unwrap();
        let data = gallery_data();
        let mut session = Session::<Msg>::new();
        let host = gfx.compositor().CreateSpriteVisual().unwrap();
        let mut layer = ScrollLayer::new(&gfx, &host).unwrap();
        gallery(&gfx, &data, &mut session, 0.0);
        let max = data.edit.as_ref().unwrap().scroll_max.get();
        for (step, scroll) in [0.0, 92.0, 184.0, max, 0.0, 0.0].into_iter().enumerate() {
            let t = Instant::now();
            let (ops, spec) = gallery(&gfx, &data, &mut session, scroll);
            let record = t.elapsed().as_secs_f64() * 1000.0;
            let s = split(&ops, &spec).unwrap();
            let t = Instant::now();
            layer.sync(&gfx, spec, (s.content, s.over), PANEL, SCALE, &data.images).unwrap();
            let sync = t.elapsed().as_secs_f64() * 1000.0;
            println!(
                "step {step} to {scroll}: record {record:.2} ms, layers {sync:.2} ms, {} strips",
                layer.strips.len()
            );
            let needed = math::needed(scroll, scroll, spec.viewport.h, spec.content_h);
            assert!(needed.clone().all(|i| layer.strips.contains_key(&i)), "{needed:?}");
            assert_eq!(layer.target.unwrap().0, (scroll * SCALE).round());
        }
    }

    /// The settings body: scrolling changes nothing in its own picture, and the layer takes it.
    #[test]
    fn settings_body_is_scroll_independent() {
        let gfx = Gfx::new().unwrap();
        let theme = Theme::dark();
        let bounds = Rect::new(0.0, 0.0, 900.0, 600.0);
        let mut page: SettingsPage = crate::shell::dialogs::sample_settings_page();
        page.set_advanced(true);
        let host = gfx.compositor().CreateSpriteVisual().unwrap();
        let mut layer = ScrollLayer::new(&gfx, &host).unwrap();
        for section in Section::ALL {
            page.show(section);
            let mut session = Session::<()>::new();
            let mut shot = |scroll: f32| {
                page.scroll = scroll;
                let mut canvas = MeasuredCanvas::new(&gfx);
                session.paint(&mut canvas, &theme, SCALE, &Input::default(), &[], bounds, |ui| {
                    page.panel(ui, bounds, ());
                });
                let spec = page.scroll_spec(&theme).unwrap();
                (split(&canvas.rec.ops, &spec).unwrap(), spec)
            };
            shot(0.0);
            let (top, spec) = shot(0.0);
            let (down, moved_spec) = shot(92.0);
            if moved_spec.scroll > 0.0 {
                assert_eq!(damage(&top.content, &down.content), Damage::None, "{}", section.id());
                assert_eq!(top.over, down.over, "{}", section.id());
            }
            for (s, spec) in [(top, spec), (down, moved_spec)] {
                layer.sync(&gfx, spec, (s.content, s.over), (900.0, 600.0), SCALE, &HashMap::new()).unwrap();
            }
        }
    }
}
