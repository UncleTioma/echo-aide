//! The pages of the quick panel as compositor layers. All tiles are painted once into one
//! wide surface and the dots are shapes; both follow one number `p`, the position in pages,
//! which the compositor animates along a spring. Nothing is painted or ticks while it moves.

use std::collections::HashMap;
use std::time::Instant;

use echo_core::quick_pager::{self as pager, PageSlide};
use echo_gfx::windows::core::{Interface, Result, HSTRING};
use echo_gfx::windows::Foundation::TimeSpan;
use echo_gfx::windows::UI::Composition::{
    CompositionPropertySet, Compositor, ContainerVisual, ExpressionAnimation, ShapeVisual, Visual,
};
use echo_gfx::{Gfx, Image};
use echo_ui::{Color, DrawOp, ImageId, Point, Rect};
use windows_numerics::Vector2;

use super::perf;
use super::quick_view::PagerSpec;
use super::scroll_layer::{moved, Sheet};

/// Samples of the spring's curve given to the compositor.
const KEYS: u32 = 32;

/// What the pager looks like, besides where it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PagerLook {
    pub hover: Option<usize>,
    pub accent: Color,
    pub track: Color,
    pub dim: Color,
}

/// A rectangle snapped out to whole pixels, so that the text in it stays sharp.
fn pixels(r: Rect, scale: f32) -> Rect {
    let (x, y) = ((r.x * scale).floor(), (r.y * scale).floor());
    Rect::new(x, y, (r.right() * scale).ceil() - x, (r.bottom() * scale).ceil() - y)
}

/// The end of the clip group that starts at `at`.
fn group_end(ops: &[DrawOp], at: usize) -> Option<usize> {
    let mut depth = 0;
    let end = ops[at..].iter().position(|op| {
        match op {
            DrawOp::PushClip { .. } => depth += 1,
            DrawOp::PopClip => depth -= 1,
            _ => {}
        }
        depth == 0
    })?;
    Some(at + end)
}

/// Cuts the tiles and the dots out of the panel's picture. Returns the rest and the tiles
/// in the track's own coordinates, which are the same whatever page is shown.
pub fn split(ops: &[DrawOp], spec: &PagerSpec, scale: f32) -> Option<(Vec<DrawOp>, Vec<DrawOp>)> {
    let clip = |rect: Rect| ops.iter().position(|op| matches!(op, DrawOp::PushClip { rect: r, .. } if *r == rect));
    let tiles = clip(spec.viewport)?;
    let tiles_end = group_end(ops, tiles)?;
    let dots = clip(spec.dots_clip)?;
    let dots_end = group_end(ops, dots)?;
    let window = pixels(spec.viewport, scale);
    let (dx, dy) = (spec.page as f32 * spec.stride - window.x / scale, -window.y / scale);
    let content = ops[tiles + 1..tiles_end].iter().map(|op| moved(op, dx, dy)).collect();
    let base = ops
        .iter()
        .enumerate()
        .filter(|(i, _)| !(tiles..=tiles_end).contains(i) && !(dots..=dots_end).contains(i))
        .map(|(_, op)| op.clone())
        .collect();
    Some((base, content))
}

fn ui_color(c: Color) -> echo_gfx::windows::UI::Color {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    echo_gfx::windows::UI::Color { A: b(c.a), R: b(c.r), G: b(c.g), B: b(c.b) }
}

pub struct PageLayer {
    window: ContainerVisual,
    content: Sheet,
    dots: ShapeVisual,
    /// `p`: the position in pages.
    props: CompositionPropertySet,
    slide: PageSlide,
    epoch: Instant,
    /// What the expressions were built for.
    built: Option<(PagerSpec, PagerLook, f32)>,
}

impl PageLayer {
    pub fn new(gfx: &Gfx, host: &echo_gfx::windows::UI::Composition::SpriteVisual, page: usize) -> Result<PageLayer> {
        let compositor = gfx.compositor();
        let window = compositor.CreateContainerVisual()?;
        window.SetClip(&compositor.CreateInsetClip()?)?;
        let content = Sheet::new(gfx)?;
        window.Children()?.InsertAtTop(&content.visual.cast::<Visual>()?)?;
        let dots = compositor.CreateShapeVisual()?;
        let props = compositor.CreatePropertySet()?;
        props.InsertScalar(&HSTRING::from("p"), page as f32)?;
        let children = host.Children()?;
        children.RemoveAll()?;
        children.InsertAtTop(&window.cast::<Visual>()?)?;
        children.InsertAtTop(&dots.cast::<Visual>()?)?;
        Ok(PageLayer { window, content, dots, props, slide: PageSlide::new(page), epoch: Instant::now(), built: None })
    }

    fn now(&self) -> f64 {
        self.epoch.elapsed().as_secs_f64()
    }

    /// Whether a click at `p` (DIPs in the panel) would hit a tile that is not there yet.
    pub fn blocks(&self, p: Point) -> bool {
        self.built.is_some_and(|(spec, ..)| spec.viewport.contains(p)) && self.slide.far(self.now())
    }

    /// Brings the layers up to the recorded picture and slides to the page.
    pub fn sync(
        &mut self,
        gfx: &Gfx,
        spec: PagerSpec,
        look: PagerLook,
        content: Vec<DrawOp>,
        scale: f32,
        images: &HashMap<ImageId, Image>,
    ) -> Result<()> {
        let window = pixels(spec.viewport, scale);
        self.window.SetOffset(windows_numerics::Vector3 { X: window.x, Y: window.y, Z: 0.0 })?;
        self.window.SetSize(Vector2 { X: window.w, Y: window.h })?;
        let width = (spec.pages - 1) as f32 * spec.stride + window.w / scale;
        let painted = self.content.update(gfx, (width, window.h / scale), scale, content, images)?;
        perf::note(format_args!("pages={painted}"));
        let compositor = gfx.compositor();
        // The page number does not matter to the expressions.
        let built = (PagerSpec { page: 0, ..spec }, look, scale);
        if self.built.map(|(s, l, z)| (PagerSpec { page: 0, ..s }, l, z)) != Some(built) {
            self.build(compositor, spec, look, scale)?;
        }
        self.built = Some((spec, look, scale));
        if self.slide.page() != spec.page {
            let now = self.now();
            let (secs, keys) = if self.slide.go(spec.page, now, echo_gfx::motion_prefs().reduced) {
                self.slide.keyframes(now, KEYS)
            } else {
                // A very short animation: a value set directly is skipped now and then.
                (0.001, vec![spec.page as f32])
            };
            self.animate(compositor, secs, &keys)?;
        }
        Ok(())
    }

    fn animate(&self, compositor: &Compositor, secs: f64, keys: &[f32]) -> Result<()> {
        let animation = compositor.CreateScalarKeyFrameAnimation()?;
        let linear = compositor.CreateLinearEasingFunction()?;
        let last = keys.len().saturating_sub(1).max(1);
        for (i, &value) in keys.iter().enumerate() {
            let at = if keys.len() == 1 { 1.0 } else { i as f32 / last as f32 };
            animation.InsertKeyFrameWithEasingFunction(at, value, &linear)?;
        }
        animation.SetDuration(TimeSpan { Duration: (secs * 1e7) as i64 })?;
        self.props.StartAnimation(&HSTRING::from("p"), &animation)
    }

    fn expression(&self, compositor: &Compositor, text: &str) -> Result<ExpressionAnimation> {
        let e = compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(text))?;
        e.SetReferenceParameter(&HSTRING::from("v"), &self.props)?;
        Ok(e)
    }

    /// The expressions of the track and of the dots; they repeat `quick_pager`.
    fn build(&mut self, compositor: &Compositor, spec: PagerSpec, look: PagerLook, scale: f32) -> Result<()> {
        let track = format!("Vector3(Floor(0.5 - v.p * {:.4}), 0, 0)", spec.stride * scale);
        let content: Visual = self.content.visual.cast()?;
        content.StartAnimation(&HSTRING::from("Offset"), &self.expression(compositor, &track)?)?;

        let area = pixels(spec.dots, scale);
        // Room for the soft edge of the last dot.
        self.dots.SetOffset(windows_numerics::Vector3 { X: area.x, Y: area.y, Z: 0.0 })?;
        self.dots.SetSize(Vector2 { X: area.w + 1.0, Y: area.h })?;
        let left = spec.dots.x * scale - area.x;
        let top = (spec.dots.y + (spec.dots.h - pager::DOT) / 2.0) * scale - area.y;
        let shapes = self.dots.Shapes()?;
        shapes.Clear()?;
        let at = format!("Clamp(v.p, 0, {})", spec.pages - 1);
        for i in 0..spec.pages {
            let weight = format!("Max(0, 1 - Abs({at} - {i}))");
            let geometry = compositor.CreateRoundedRectangleGeometry()?;
            let radius = pager::DOT * scale / 2.0;
            geometry.SetCornerRadius(Vector2 { X: radius, Y: radius })?;
            let size = format!(
                "Vector2(({} + {} * {weight}) * {scale}, {} * {scale})",
                pager::DOT,
                pager::DOT_ACTIVE - pager::DOT,
                pager::DOT
            );
            geometry.StartAnimation(&HSTRING::from("Size"), &self.expression(compositor, &size)?)?;
            let shape = compositor.CreateSpriteShapeWithGeometry(&geometry)?;
            let offset = format!(
                "Vector2({left} + ({} + {} * Clamp({i} - {at}, 0, 1)) * {scale}, {top})",
                i as f32 * (pager::DOT + pager::DOT_GAP),
                pager::DOT_ACTIVE - pager::DOT
            );
            shape.StartAnimation(&HSTRING::from("Offset"), &self.expression(compositor, &offset)?)?;
            let rest = if look.hover == Some(i) { look.dim } else { look.track };
            let brush = compositor.CreateColorBrushWithColor(ui_color(rest))?;
            let color = self.expression(compositor, &format!("ColorLerpRGB(a, b, {weight})"))?;
            color.SetColorParameter(&HSTRING::from("a"), ui_color(rest))?;
            color.SetColorParameter(&HSTRING::from("b"), ui_color(look.accent))?;
            brush.StartAnimation(&HSTRING::from("Color"), &color)?;
            shape.SetFillBrush(&brush)?;
            shapes.Append(&shape)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::damage::{damage, Damage};
    use crate::shell::quick_view;
    use crate::shell::view::{self, BarData, Msg, PanelKind};
    use echo_ui::{Input, RecordingCanvas, Session, Theme};

    fn record(data: &BarData, bounds: Rect, session: &mut Session<Msg>) -> Vec<DrawOp> {
        let mut canvas = RecordingCanvas::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            view::panel(ui, data, PanelKind::Quick);
        });
        canvas.ops
    }

    /// The compositor checks the expressions only when they are started. No window: the
    /// layers hang on a visual that nothing shows.
    #[test]
    fn the_compositor_accepts_the_expressions() {
        let gfx = Gfx::new().expect("compositor");
        let host = gfx.compositor().CreateSpriteVisual().unwrap();
        let mut data = crate::shell::render::sample_data();
        data.quick = quick_view::sample();
        let (w, h) = quick_view::size_dip(&data);
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut layer = PageLayer::new(&gfx, &host, 0).unwrap();
        let c = Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 };
        for (page, hover) in [(0, None), (1, None), (0, Some(0)), (2, Some(3))] {
            data.quick.page = page;
            let ops = record(&data, bounds, &mut Session::new());
            let spec = quick_view::pager_spec(&data.quick, bounds).unwrap();
            let (_, content) = split(&ops, &spec, 1.5).unwrap();
            let look = PagerLook { hover, accent: c, track: c, dim: c };
            layer.sync(&gfx, spec, look, content, 1.5, &data.images).unwrap();
            assert_eq!(layer.slide.page(), page);
        }
        assert_eq!(layer.dots.Shapes().unwrap().Size().unwrap(), 4);
        // Still on its way to the third page: the tiles take no clicks yet.
        assert!(layer.blocks(Point::new(100.0, 40.0)));
        assert!(!layer.blocks(Point::new(100.0, h as f32 - 10.0)));
    }

    /// The real panel: turning the page changes nothing in the track's picture, and only
    /// the tiles of the page shown can be clicked.
    #[test]
    fn turning_the_page_repaints_no_tiles() {
        let mut data = crate::shell::render::sample_data();
        data.quick = quick_view::sample();
        let (w, h) = quick_view::size_dip(&data);
        let bounds = Rect::new(0.0, 0.0, w as f32, h as f32);
        let mut session = Session::<Msg>::new();
        let mut page = |page: usize| {
            data.quick.page = page;
            let ops = record(&data, bounds, &mut session);
            let spec = quick_view::pager_spec(&data.quick, bounds).unwrap();
            let tiles: Vec<Rect> = session
                .frame()
                .hits
                .iter()
                .filter(|h| h.clip.is_some_and(|c| c == spec.viewport))
                .map(|h| h.rect)
                .collect();
            (split(&ops, &spec, 1.0).unwrap(), tiles, spec)
        };
        let ((_, first), first_tiles, spec) = page(0);
        let ((base, second), second_tiles, _) = page(1);
        assert!(!first.is_empty());
        assert_eq!(damage(&first, &second), Damage::None);
        for tiles in [first_tiles, second_tiles] {
            assert!(!tiles.is_empty() && tiles.iter().all(|r| spec.viewport.intersect(r) == *r), "{tiles:?}");
        }
        assert!(!base.iter().any(|op| matches!(op, DrawOp::PushClip { rect, .. } if *rect == spec.viewport)));
    }
}
