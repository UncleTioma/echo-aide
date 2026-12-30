//! The slide between bar screens. Each screen on the way is painted once and DWM moves the
//! pictures, so the app does no work per frame. Same curve and length as the old bar.

use std::time::Duration;

use echo_gfx::windows::core::{Interface, Result, HSTRING};
use echo_gfx::windows::Foundation::TimeSpan;
use echo_gfx::windows::UI::Composition::{CompositionStretch, SpriteVisual};
use echo_gfx::{Gfx, Surface};
use echo_ui::DrawOp;
use windows_numerics::{Vector2, Vector3};

use super::canvas::{replay, PainterCanvas};

/// A change of screen slides this long.
pub const SLIDE: Duration = Duration::from_millis(500);
const KEYS: u32 = 30;

/// Ease in and out (cubic): share of the way done at share `t` of the time.
pub fn ease(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (2.0 - 2.0 * t).powi(3) / 2.0
    }
}

/// The screens a slide between two positions passes, the destination last.
pub fn passed(from: f32, to: usize) -> Vec<usize> {
    let lo = from.min(to as f32).floor().max(0.0) as usize;
    let hi = from.max(to as f32).ceil() as usize;
    let mut pages: Vec<usize> = (lo..=hi).filter(|&p| p != to).collect();
    pages.push(to);
    pages
}

pub struct Layout {
    /// Bar size in DIPs.
    pub size: (f32, f32),
    pub scale: f32,
    pub vertical: bool,
    /// What stays put at the start and end of the bar, DIPs.
    pub insets: (f32, f32),
}

/// Replaces what `host` shows with the pictures of `pages` and starts moving them.
pub fn start(
    gfx: &Gfx,
    host: &SpriteVisual,
    layout: &Layout,
    pages: Vec<(usize, Vec<DrawOp>)>,
    images: &std::collections::HashMap<echo_ui::ImageId, echo_gfx::Image>,
    (from, to): (f32, usize),
) -> Result<()> {
    let Layout { size: (w, h), scale, vertical, insets: (lead, tail) } = *layout;
    let compositor = gfx.compositor();
    let pixels = Vector2 { X: (w * scale).round(), Y: (h * scale).round() };
    let length = if vertical { pixels.Y } else { pixels.X };
    let along = |v: f32| {
        if vertical {
            Vector3 { X: 0.0, Y: v, Z: 0.0 }
        } else {
            Vector3 { X: v, Y: 0.0, Z: 0.0 }
        }
    };

    let window = compositor.CreateContainerVisual()?;
    window.SetSize(pixels)?;
    let clip = compositor.CreateInsetClip()?;
    if vertical {
        clip.SetTopInset(lead * scale)?;
        clip.SetBottomInset(tail * scale)?;
    } else {
        clip.SetLeftInset(lead * scale)?;
        clip.SetRightInset(tail * scale)?;
    }
    window.SetClip(&clip)?;
    let strip = compositor.CreateContainerVisual()?;
    window.Children()?.InsertAtTop(&strip)?;

    let mut destination = None;
    for (page, ops) in pages {
        let mut surface = Surface::new(gfx, w, h, scale)?;
        let images = images.clone();
        surface.paint(gfx, move |p| {
            p.clear();
            let mut canvas = PainterCanvas::new(p).with_images(&images);
            replay(&ops, &mut canvas);
            canvas.error.map_or(Ok(()), Err)
        })?;
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetBrush(&surface.brush(gfx)?)?;
        visual.SetSize(pixels)?;
        visual.SetOffset(along(page as f32 * length))?;
        strip.Children()?.InsertAtTop(&visual)?;
        if page == to {
            destination = Some(surface);
        }
    }

    let linear = compositor.CreateLinearEasingFunction()?;
    let a = compositor.CreateVector3KeyFrameAnimation()?;
    for i in 0..=KEYS {
        let k = i as f32 / KEYS as f32;
        let at = from + (to as f32 - from) * ease(k);
        a.InsertKeyFrameWithEasingFunction(k, along(-at * length), &linear)?;
    }
    a.SetDuration(TimeSpan { Duration: (SLIDE.as_secs_f64() * 1e7) as i64 })?;
    strip.SetOffset(along(-from * length))?;
    strip.cast::<echo_gfx::windows::UI::Composition::Visual>()?.StartAnimation(&HSTRING::from("Offset"), &a)?;

    let children = host.Children()?;
    children.RemoveAll()?;
    children.InsertAtTop(&window)?;
    // The ends of the bar (its handles) do not travel.
    let total = if vertical { h } else { w };
    if let Some(surface) = destination {
        for (at, len) in [(0.0, lead), (total - tail, tail)] {
            let brush = surface.brush(gfx)?;
            brush.SetStretch(CompositionStretch::None)?;
            brush.SetHorizontalAlignmentRatio(0.0)?;
            brush.SetVerticalAlignmentRatio(0.0)?;
            let offset = along(-at * scale);
            brush.SetOffset(Vector2 { X: offset.X, Y: offset.Y })?;
            let visual = compositor.CreateSpriteVisual()?;
            visual.SetBrush(&brush)?;
            visual.SetSize(if vertical {
                Vector2 { X: pixels.X, Y: len * scale }
            } else {
                Vector2 { X: len * scale, Y: pixels.Y }
            })?;
            visual.SetOffset(along(at * scale))?;
            children.InsertAtTop(&visual)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_and_screens_on_the_way() {
        assert_eq!((ease(0.0), ease(0.5), ease(1.0)), (0.0, 0.5, 1.0));
        assert_eq!(passed(0.0, 1), [0, 1]);
        assert_eq!(passed(0.4, 0), [1, 0]);
        assert_eq!(passed(0.0, 2), [0, 1, 2]);
        assert_eq!(passed(1.7, 3), [1, 2, 3]);
    }
}
