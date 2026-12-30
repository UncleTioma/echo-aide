//! The bar as compositor layers. Each island shows its own slice of the one painted
//! surface and each app icon is a visual of its own, so DWM can slide, grow, squash and
//! bounce them. The app only states targets; nothing here runs on a timer.

use super::canvas::{replay, PainterCanvas};
use super::scroll_layer::moved;
use echo_core::screen_side::Dock;
use echo_gfx::windows::core::{Interface, Result, HSTRING};
use echo_gfx::windows::Foundation::TimeSpan;
use echo_gfx::windows::UI::Composition::{
    AnimationDelayBehavior, AnimationIterationBehavior, CompositionPropertySet, CompositionStretch, Compositor,
    SpriteVisual, Visual,
};
use echo_gfx::{Gfx, Image, Surface};
use echo_motion::bar::BarMotion;
use echo_motion::Spring;
use echo_ui::{DrawOp, ImageId, Rect};
use windows_numerics::{Vector2, Vector3};

const PRESS_KEYS: u32 = 16;

/// Full-height rectangles of the bar picture: the islands. Hover fills inside one of them
/// and repeats of the same rectangle are dropped. DIPs.
pub fn islands(ops: &[DrawOp], size: (f32, f32), vertical: bool) -> Vec<Rect> {
    let full = |r: &Rect| if vertical { r.w >= size.0 - 0.5 } else { r.h >= size.1 - 0.5 };
    let inside = |a: &Rect, b: &Rect| {
        a.x >= b.x - 0.5 && a.y >= b.y - 0.5 && a.right() <= b.right() + 0.5 && a.bottom() <= b.bottom() + 0.5
    };
    let mut out: Vec<Rect> = Vec::new();
    for op in ops {
        let DrawOp::FillRRect { rect, .. } = op else { continue };
        if !full(rect) || out.iter().any(|o| inside(rect, o)) {
            continue;
        }
        out.retain(|o| !inside(o, rect));
        out.push(*rect);
    }
    out
}

/// Whether `clip` leaves `r` whole. Edges are compared with slack: `intersect` gives the width
/// back as `right - left`, which in f32 misses 24 where an icon straddles 512, 1024 or 2048.
fn uncut(r: &Rect, clip: &Rect) -> bool {
    const SLACK: f32 = 0.02;
    r.x >= clip.x - SLACK
        && r.y >= clip.y - SLACK
        && r.right() <= clip.right() + SLACK
        && r.bottom() <= clip.bottom() + SLACK
}

/// Takes the icons that get their own layer out of the picture. An icon that a clip cuts
/// stays painted in place.
pub fn split_icons(ops: &[DrawOp], wanted: impl Fn(ImageId) -> bool) -> (Vec<DrawOp>, Vec<(ImageId, Rect)>) {
    let mut clips: Vec<Rect> = Vec::new();
    let mut base = Vec::with_capacity(ops.len());
    let mut icons = Vec::new();
    for op in ops {
        match op {
            DrawOp::PushClip { rect, .. } => clips.push(*rect),
            DrawOp::PopClip => {
                clips.pop();
            }
            DrawOp::Image { id, rect } if wanted(*id) => {
                let whole = clips.iter().all(|c| uncut(rect, c));
                if whole {
                    icons.push((*id, *rect));
                    continue;
                }
            }
            _ => {}
        }
        base.push(op.clone());
    }
    (base, icons)
}

pub fn split_bell(ops: &[DrawOp], bell_rect: Option<Rect>) -> (Vec<DrawOp>, Option<(Rect, Vec<DrawOp>)>) {
    let Some(target) = bell_rect else { return (ops.to_vec(), None) };
    let mut clips: Vec<Rect> = Vec::new();
    let mut base = Vec::with_capacity(ops.len());
    let mut bell = None;
    let mut capturing = 0usize;
    let mut captured = Vec::new();
    for op in ops {
        if capturing > 0 {
            match op {
                DrawOp::PushClip { .. } => {
                    capturing += 1;
                    captured.push(moved(op, -target.x, -target.y));
                }
                DrawOp::PopClip => {
                    capturing -= 1;
                    if capturing == 0 {
                        bell = Some((target, std::mem::take(&mut captured)));
                    } else {
                        captured.push(op.clone());
                    }
                }
                _ => captured.push(moved(op, -target.x, -target.y)),
            }
            continue;
        }
        match op {
            DrawOp::PushClip { rect, .. }
                if bell.is_none()
                    && (*rect == target
                        || ((rect.x - target.x).abs() < 0.05
                            && (rect.y - target.y).abs() < 0.05
                            && (rect.w - target.w).abs() < 0.05
                            && (rect.h - target.h).abs() < 0.05))
                    && clips.iter().all(|c| uncut(rect, c)) =>
            {
                capturing = 1;
                continue;
            }
            DrawOp::PushClip { rect, .. } => clips.push(*rect),
            DrawOp::PopClip => {
                clips.pop();
            }
            _ => {}
        }
        base.push(op.clone());
    }
    (base, bell)
}

struct Piece {
    rect: Rect,
    visual: SpriteVisual,
}

struct Icon {
    id: ImageId,
    rect: Rect,
    /// Squashes and hops.
    inner: SpriteVisual,
    surface: Surface,
}

struct BellLayer {
    rect: Rect,
    ops: Vec<DrawOp>,
    visual: SpriteVisual,
    surface: Surface,
}

pub struct BarLayers {
    pieces: Vec<Piece>,
    icons: Vec<Icon>,
    bell: Option<BellLayer>,
    /// `x`: pointer along the bar in pixels, `on`: 0..1 presence.
    pointer: CompositionPropertySet,
    hovering: bool,
    pressed: Option<ImageId>,
    bouncing: Option<ImageId>,
    built: Option<(BarMotion, f32, bool)>,
}

fn span(seconds: f64) -> TimeSpan {
    TimeSpan { Duration: (seconds.max(0.001) * 1e7) as i64 }
}

/// A scale or offset following the exact curve of `spring` from `from` to `to`.
fn spring_move(
    compositor: &Compositor,
    visual: &Visual,
    property: &str,
    (from, to): (Vector3, Vector3),
    spring: Spring,
    delay: f64,
) -> Result<()> {
    let settle = spring.settle_time(1.0, 0.0, 0.005).max(0.05);
    let a = compositor.CreateVector3KeyFrameAnimation()?;
    for i in 0..=PRESS_KEYS {
        let k = i as f32 / PRESS_KEYS as f32;
        let left = if i == PRESS_KEYS { 0.0 } else { spring.displacement(1.0, 0.0, settle * f64::from(k)).0 as f32 };
        let at = |f: f32, t: f32| t + (f - t) * left;
        a.InsertKeyFrame(k, Vector3 { X: at(from.X, to.X), Y: at(from.Y, to.Y), Z: 0.0 })?;
    }
    a.SetDuration(span(settle))?;
    if delay > 0.0 {
        a.SetDelayTime(span(delay))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    visual.StartAnimation(&HSTRING::from(property), &a)
}

fn flat(v: f32) -> Vector3 {
    Vector3 { X: v, Y: v, Z: 1.0 }
}

impl BarLayers {
    pub fn new(gfx: &Gfx) -> Result<BarLayers> {
        let pointer = gfx.compositor().CreatePropertySet()?;
        pointer.InsertScalar(&HSTRING::from("x"), 0.0)?;
        pointer.InsertScalar(&HSTRING::from("on"), 0.0)?;
        Ok(BarLayers {
            pieces: Vec::new(),
            icons: Vec::new(),
            bell: None,
            pointer,
            hovering: false,
            pressed: None,
            bouncing: None,
            built: None,
        })
    }

    /// Makes the layers match the painted picture. Unchanged layers are left alone.
    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        gfx: &Gfx,
        host: &SpriteVisual,
        surface: &Surface,
        rects: &[Rect],
        icons: &[(ImageId, Rect)],
        bell: Option<(Rect, Vec<DrawOp>)>,
        images: &std::collections::HashMap<ImageId, Image>,
        (motion, scale, vertical): (BarMotion, f32, bool),
    ) -> Result<()> {
        let same_pieces = self.pieces.len() == rects.len() && self.pieces.iter().zip(rects).all(|(p, r)| p.rect == *r);
        let same_icons = self.icons.len() == icons.len()
            && self.icons.iter().zip(icons).all(|(i, (id, r))| i.id == *id && i.rect == *r);
        let same_bell = self.bell.as_ref().map(|b| (&b.rect, &b.ops)) == bell.as_ref().map(|(r, o)| (r, o));
        let same_look = self.built == Some((motion, scale, vertical));
        if same_pieces && same_icons && same_bell && same_look {
            return Ok(());
        }
        self.built = Some((motion, scale, vertical));
        let children = host.Children()?;
        children.RemoveAll()?;
        // New visuals carry no animations yet.
        self.pressed = None;
        self.bouncing = None;
        self.pieces.clear();
        self.icons.clear();
        self.bell = None;
        for r in rects {
            let brush = surface.brush(gfx)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;
            brush.SetOffset(Vector2 { X: -r.x * scale, Y: -r.y * scale })?;
            let visual = gfx.compositor().CreateSpriteVisual()?;
            visual.SetBrush(&brush)?;
            visual.SetSize(Vector2 { X: r.w * scale, Y: r.h * scale })?;
            visual.SetOffset(Vector3 { X: r.x * scale, Y: r.y * scale, Z: 0.0 })?;
            children.InsertAtTop(&visual)?;
            self.pieces.push(Piece { rect: *r, visual });
        }
        for &(id, r) in icons {
            let Some(image) = images.get(&id).cloned() else { continue };
            let Some(piece) = self.pieces.iter().find(|p| p.rect.contains(r.center())) else { continue };
            let mut own = Surface::new(gfx, r.w, r.h, scale)?;
            let dest = echo_gfx::Rect::new(0.0, 0.0, r.w, r.h);
            own.paint(gfx, move |p| {
                p.clear();
                p.draw_image(&image, dest, 1.0)
            })?;
            let size = Vector2 { X: r.w * scale, Y: r.h * scale };
            let outer = gfx.compositor().CreateContainerVisual()?;
            outer.SetSize(size)?;
            let local = Vector3 { X: (r.x - piece.rect.x) * scale, Y: (r.y - piece.rect.y) * scale, Z: 0.0 };
            outer.SetOffset(local)?;
            // Icons grow from their bottom edge, up out of the bar.
            outer.SetCenterPoint(Vector3 { X: size.X / 2.0, Y: size.Y, Z: 0.0 })?;
            let inner = gfx.compositor().CreateSpriteVisual()?;
            inner.SetSize(size)?;
            inner.SetBrush(&own.brush(gfx)?)?;
            inner.SetCenterPoint(Vector3 { X: size.X / 2.0, Y: size.Y, Z: 0.0 })?;
            outer.Children()?.InsertAtTop(&inner)?;
            piece.visual.Children()?.InsertAtTop(&outer)?;
            if motion.magnify > 0.0 {
                let c = r.center();
                let along = if vertical { c.y } else { c.x };
                let text = motion.magnify_expression(along * scale, motion.magnify_radius as f32 * scale);
                let grow = gfx.compositor().CreateExpressionAnimationWithExpression(&HSTRING::from(text.as_str()))?;
                grow.SetReferenceParameter(&HSTRING::from("p"), &self.pointer)?;
                let visual: Visual = outer.cast()?;
                visual.StartAnimation(&HSTRING::from("Scale.X"), &grow)?;
                visual.StartAnimation(&HSTRING::from("Scale.Y"), &grow)?;
            }
            self.icons.push(Icon { id, rect: r, inner, surface: own });
        }
        if let Some((r, bell_ops)) = bell {
            if let Some(piece) = self.pieces.iter().find(|p| p.rect.contains(r.center())) {
                let mut own = Surface::new(gfx, r.w, r.h, scale)?;
                let ops = bell_ops.clone();
                own.paint(gfx, move |p| {
                    p.clear();
                    let mut canvas = PainterCanvas::new(p);
                    replay(&ops, &mut canvas);
                    canvas.error.map_or(Ok(()), Err)
                })?;
                let size = Vector2 { X: r.w * scale, Y: r.h * scale };
                let visual = gfx.compositor().CreateSpriteVisual()?;
                visual.SetSize(size)?;
                visual.SetBrush(&own.brush(gfx)?)?;
                visual.SetOffset(Vector3 {
                    X: (r.x - piece.rect.x) * scale,
                    Y: (r.y - piece.rect.y) * scale,
                    Z: 0.0,
                })?;
                visual.SetCenterPoint(Vector3 { X: size.X * 0.5, Y: size.Y * 0.2, Z: 0.0 })?;
                piece.visual.Children()?.InsertAtTop(&visual)?;
                self.bell = Some(BellLayer { rect: r, ops: bell_ops, visual, surface: own });
            }
        }
        Ok(())
    }

    pub fn wiggle_bell(&self, compositor: &Compositor, reduced: bool) -> Result<()> {
        if reduced {
            return Ok(());
        }
        let Some(bell) = &self.bell else { return Ok(()) };
        let a = compositor.CreateScalarKeyFrameAnimation()?;
        for (at, angle) in
            [(0.0, 0.0), (0.10, 18.0), (0.24, -15.0), (0.40, 11.0), (0.56, -7.0), (0.72, 4.0), (0.86, -1.5), (1.0, 0.0)]
        {
            a.InsertKeyFrame(at, angle)?;
        }
        a.SetDuration(span(0.55))?;
        bell.visual.cast::<Visual>()?.StartAnimation(&HSTRING::from("RotationAngleInDegrees"), &a)
    }

    /// Islands travel in from the screen edge; the ones near the pointer start first.
    pub fn slide_in(
        &self,
        compositor: &Compositor,
        motion: BarMotion,
        pointer_along: f32,
        dock: Dock,
        scale: f32,
    ) -> Result<()> {
        let Some(spring) = motion.slide else { return Ok(()) };
        let vertical = matches!(dock, Dock::Left | Dock::Right);
        let centers: Vec<f64> = self
            .pieces
            .iter()
            .map(|p| f64::from(if vertical { p.rect.center().y } else { p.rect.center().x }))
            .collect();
        for (piece, delay) in self.pieces.iter().zip(motion.delays(&centers, f64::from(pointer_along))) {
            let r = piece.rect;
            let at = Vector3 { X: r.x * scale, Y: r.y * scale, Z: 0.0 };
            let (dx, dy) = match dock {
                Dock::Bottom => (0.0, r.h),
                Dock::Top => (0.0, -r.h),
                Dock::Left => (-r.w, 0.0),
                Dock::Right => (r.w, 0.0),
            };
            let from = Vector3 { X: at.X + dx * scale, Y: at.Y + dy * scale, Z: 0.0 };
            spring_move(compositor, &piece.visual.cast()?, "Offset", (from, at), spring, delay)?;
        }
        Ok(())
    }

    /// `along` in pixels from the start of the bar; `None` when the pointer left.
    pub fn pointer(&mut self, compositor: &Compositor, along: Option<f32>) -> Result<()> {
        if let Some(x) = along {
            self.pointer.InsertScalar(&HSTRING::from("x"), x)?;
        }
        if along.is_some() != self.hovering {
            self.hovering = along.is_some();
            let a = compositor.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(1.0, if self.hovering { 1.0 } else { 0.0 })?;
            a.SetDuration(span(0.14))?;
            self.pointer.StartAnimation(&HSTRING::from("on"), &a)?;
        }
        Ok(())
    }

    /// The icon under a point (DIPs), if any.
    pub fn icon_at(&self, x: f32, y: f32) -> Option<ImageId> {
        let near = |r: &Rect| Rect::new(r.x - 6.0, r.y - 6.0, r.w + 12.0, r.h + 12.0);
        self.icons.iter().find(|i| near(&i.rect).contains(echo_ui::Point::new(x, y))).map(|i| i.id)
    }

    /// Squashes the pressed icon; `None` lets it go.
    pub fn press(&mut self, compositor: &Compositor, id: Option<ImageId>, motion: BarMotion) -> Result<()> {
        let Some(squash) = motion.squash.map(|s| s as f32) else { return Ok(()) };
        let (target, from, to) = match (self.pressed, id) {
            (None, Some(id)) => (id, 1.0, squash),
            (Some(old), None) => (old, squash, 1.0),
            _ => return Ok(()),
        };
        self.pressed = id;
        if let Some(icon) = self.icons.iter().find(|i| i.id == target) {
            spring_move(compositor, &icon.inner.cast()?, "Scale", (flat(from), flat(to)), motion.press, 0.0)?;
        }
        Ok(())
    }

    /// Hops the icon while its program starts; `None` stops. Ends by itself after a while.
    pub fn bounce(
        &mut self,
        compositor: &Compositor,
        id: Option<ImageId>,
        motion: BarMotion,
        scale: f32,
    ) -> Result<()> {
        if self.bouncing == id && id.is_some_and(|id| self.icons.iter().any(|i| i.id == id)) {
            return Ok(());
        }
        let offset = HSTRING::from("Offset.Y");
        if let Some(old) = self.bouncing.take() {
            if let Some(icon) = self.icons.iter().find(|i| i.id == old) {
                icon.inner.StopAnimation(&offset)?;
                icon.inner.SetOffset(Vector3 { X: 0.0, Y: 0.0, Z: 0.0 })?;
            }
        }
        if motion.bounce_height <= 0.0 {
            return Ok(());
        }
        let Some(icon) = id.and_then(|id| self.icons.iter().find(|i| i.id == id)) else { return Ok(()) };
        let height = motion.bounce_height as f32 * scale;
        let a = compositor.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, 0.0)?;
        a.InsertKeyFrame(0.35, -height)?;
        a.InsertKeyFrame(0.7, 0.0)?;
        a.InsertKeyFrame(1.0, 0.0)?;
        a.SetDuration(span(motion.bounce_secs))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Count)?;
        a.SetIterationCount(motion.bounces as i32)?;
        icon.inner.StartAnimation(&offset, &a)?;
        self.bouncing = id;
        Ok(())
    }

    /// Paints the icon surfaces again after a device loss.
    pub fn repaint_lost(&mut self, gfx: &Gfx) -> Result<()> {
        for icon in &mut self.icons {
            if icon.surface.is_stale(gfx) {
                icon.surface.repaint(gfx)?;
            }
        }
        if let Some(bell) = &mut self.bell {
            if bell.surface.is_stale(gfx) {
                bell.surface.repaint(gfx)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::Color;

    fn fill(x: f32, w: f32, h: f32) -> DrawOp {
        DrawOp::FillRRect { rect: Rect::new(x, 0.0, w, h), radius: 4.0, color: Color::rgba(0.0, 0.0, 0.0, 1.0) }
    }

    #[test]
    fn islands_are_full_height_and_not_nested() {
        let ops = [fill(0.0, 100.0, 40.0), fill(10.0, 20.0, 40.0), fill(0.0, 100.0, 40.0), fill(110.0, 8.0, 8.0)];
        assert_eq!(islands(&ops, (500.0, 40.0), false), [Rect::new(0.0, 0.0, 100.0, 40.0)]);
    }

    #[test]
    fn clipped_icons_stay_in_the_picture() {
        let image = |x| DrawOp::Image { id: ImageId(1), rect: Rect::new(x, 0.0, 24.0, 24.0) };
        let clip = DrawOp::PushClip { rect: Rect::new(0.0, 0.0, 50.0, 40.0), radius: 0.0 };
        let (base, icons) = split_icons(&[clip, image(4.0), image(40.0), DrawOp::PopClip], |_| true);
        assert_eq!((base.len(), icons.len()), (3, 1));
        assert_eq!(split_icons(&[image(0.0)], |_| false).1.len(), 0);
    }

    #[test]
    fn bell_is_split_when_uncut_and_kept_when_clipped() {
        let bell_r = Rect::new(100.0, 10.0, 24.0, 24.0);
        let line = DrawOp::Line {
            a: echo_ui::Point::new(104.0, 14.0),
            b: echo_ui::Point::new(118.0, 14.0),
            width: 2.0,
            color: Color::rgba(1.0, 1.0, 1.0, 1.0),
        };
        let outer = DrawOp::PushClip { rect: Rect::new(0.0, 0.0, 200.0, 44.0), radius: 0.0 };
        let inner = DrawOp::PushClip { rect: bell_r, radius: 0.0 };
        let ops = [outer.clone(), inner.clone(), line.clone(), DrawOp::PopClip, DrawOp::PopClip];
        let (base, extracted) = split_bell(&ops, Some(bell_r));
        assert_eq!(base.len(), 2);
        let (rect, bell_ops) = extracted.expect("extracted bell");
        assert_eq!(rect, bell_r);
        assert_eq!(bell_ops.len(), 1);
        match &bell_ops[0] {
            DrawOp::Line { a, b, .. } => {
                assert_eq!((*a, *b), (echo_ui::Point::new(4.0, 4.0), echo_ui::Point::new(18.0, 4.0)))
            }
            other => panic!("unexpected op {other:?}"),
        }

        let cut = [
            DrawOp::PushClip { rect: Rect::new(0.0, 0.0, 110.0, 44.0), radius: 0.0 },
            inner,
            line,
            DrawOp::PopClip,
            DrawOp::PopClip,
        ];
        let (base_cut, none) = split_bell(&cut, Some(bell_r));
        assert_eq!(base_cut.len(), 5);
        assert!(none.is_none());
    }

    #[test]
    fn whole_icons_are_lifted_at_any_position() {
        let clip = Rect::new(0.0, 0.0, 8192.0, 8192.0);
        // Fractional steps, across 512, 1024 and 2048 among others.
        for i in 0..30_000 {
            let at = i as f32 * 0.137;
            for rect in [Rect::new(at, 8.0, 24.0, 24.0), Rect::new(8.0, at, 24.0, 24.0)] {
                let ops = [DrawOp::PushClip { rect: clip, radius: 0.0 }, DrawOp::Image { id: ImageId(1), rect }];
                assert_eq!(split_icons(&ops, |_| true).1.len(), 1, "{rect:?}");
            }
        }
    }

    #[test]
    fn an_icon_cut_on_any_side_stays() {
        let clip = DrawOp::PushClip { rect: Rect::new(500.0, 500.0, 40.0, 40.0), radius: 0.0 };
        for (x, y) in [(499.5, 508.0), (516.5, 508.0), (508.0, 499.5), (508.0, 516.5)] {
            let image = DrawOp::Image { id: ImageId(1), rect: Rect::new(x, y, 24.0, 24.0) };
            assert!(split_icons(&[clip.clone(), image], |_| true).1.is_empty(), "{x} {y}");
        }
    }

    /// The layout on which icons in the middle of a power of two stayed still.
    #[test]
    fn every_app_icon_of_a_bar_gets_a_layer_with_room_to_grow() {
        use crate::shell::view::{self, AppButton, Msg};
        use echo_ui::{Input, RecordingCanvas, Session, Theme};
        let layout = echo_core::settings::import::parse(
            r#"{"bar_layout":{"version":5,"main_screen":0,"entries":[
            {"id":"pinned","type":"widget","at":0.5385},{"id":"sp-1","type":"spacer","page":true},
            {"id":"music","type":"widget","variant":"full","at":0},{"id":"start","type":"widget","at":0.5084},
            {"id":"echo","type":"widget"},{"id":"crypto","type":"widget","at":1},
            {"id":"sp-2","type":"spacer","page":true},{"id":"clock","type":"widget"}]}}"#,
        )
        .settings
        .bar_layout;
        let size = (2560.0 / 1.5, 64.0);
        let motion = echo_motion::bar::BarMotionPrefs::default().resolve(false);
        let mut data = crate::shell::render::sample_data();
        data.layout = layout;
        // With 20 buttons it is the first one that straddles 512.
        for n in 1..=30u32 {
            for pinned in 0..=n {
                data.apps = (0..n)
                    .map(|i| AppButton {
                        key: i.to_string(),
                        name: i.to_string(),
                        icon: Some(ImageId(i)),
                        pinned: i < pinned,
                        active: false,
                        running: true,
                        attention: false,
                        windows: Vec::new(),
                    })
                    .collect();
                let mut canvas = RecordingCanvas::new();
                let bounds = Rect::new(0.0, 0.0, size.0, size.1);
                Session::<Msg>::new().paint(&mut canvas, &Theme::dark(), 1.5, &Input::default(), &[], bounds, |ui| {
                    view::bar(ui, &data, false, 0.0, 0.0);
                });
                let (base, icons) = split_icons(&canvas.ops, |id| id.0 < n);
                assert_eq!(icons.len(), n as usize, "{n} apps, {pinned} pinned");
                let pieces = islands(&base, size, false);
                for (_, r) in icons {
                    let piece = pieces.iter().find(|p| p.contains(r.center())).expect("an island under the icon");
                    // Grown from its bottom edge it covers neither a neighbouring island nor the window edge.
                    let k = motion.scale_at(0.0) as f32;
                    let grown = Rect::new(r.center().x - r.w * k / 2.0, r.bottom() - r.h * k, r.w * k, r.h * k);
                    assert!(grown.x >= piece.x && grown.right() <= piece.right(), "{grown:?} in {piece:?}");
                    assert!(grown.y - motion.bounce_height as f32 >= 0.0, "{grown:?}");
                }
            }
        }
    }
}
