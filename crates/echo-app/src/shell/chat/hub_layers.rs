//! Hub card sheets reuse the bar's interruptible spring tracks. DWM owns every animation.
use super::hub::Layer;
use crate::shell::{
    motion_layers::{spring_offset, step_track},
    scroll_layer::{moved, Sheet},
};
use echo_gfx::windows::{
    core::{Interface, Result, HSTRING},
    UI::Composition::{ContainerVisual, SpriteVisual, Visual},
};
use echo_gfx::{Gfx, Image};
use echo_motion::{Animated, Spring};
use echo_ui::{DrawOp, ImageId, Rect};
use std::{collections::HashMap, time::Instant};
use windows_numerics::{Vector2, Vector3};

type CardOps = Vec<(Layer, Vec<DrawOp>)>;
type Split = (Vec<DrawOp>, CardOps, Vec<DrawOp>);

/// Removes only the explicitly marked card groups, keeping the surrounding clips balanced.
pub(super) fn split(ops: &[DrawOp], specs: &[Layer], viewport: Rect) -> Split {
    let Some(start) = ops.iter().position(|op| matches!(op, DrawOp::PushClip { rect, .. } if *rect == viewport)) else {
        return (ops.to_vec(), Vec::new(), Vec::new());
    };
    let mut depth = 0;
    let Some(end) = ops[start..]
        .iter()
        .position(|op| {
            match op {
                DrawOp::PushClip { .. } => depth += 1,
                DrawOp::PopClip => depth -= 1,
                _ => {}
            }
            depth == 0
        })
        .map(|end| start + end + 1)
    else {
        return (ops.to_vec(), Vec::new(), Vec::new());
    };
    let over = ops[end..].to_vec();
    let ops = &ops[..end];
    let mut base = Vec::new();
    let mut cards = Vec::new();
    let mut i = 0;
    while i < ops.len() {
        let spec = if let DrawOp::PushClip { rect, radius: 0.0 } = &ops[i] {
            specs.iter().find(|s| s.rect == *rect)
        } else {
            None
        };
        if let Some(spec) = spec {
            let mut depth = 1;
            let start = i + 1;
            i += 1;
            while i < ops.len() && depth > 0 {
                match ops[i] {
                    DrawOp::PushClip { .. } => depth += 1,
                    DrawOp::PopClip => depth -= 1,
                    _ => {}
                }
                if depth > 0 {
                    i += 1;
                }
            }
            if depth == 0 {
                cards.push((
                    spec.clone(),
                    ops[start..i].iter().map(|op| moved(op, -spec.rect.x, -spec.rect.y)).collect(),
                ));
                i += 1;
                continue;
            }
            // Keep an invalid/incomplete group on the ordinary replay path.
            base.extend_from_slice(&ops[start - 1..]);
            break;
        }
        base.push(ops[i].clone());
        i += 1;
    }
    (base, cards, over)
}
struct CardLayer {
    sheet: Sheet,
    track: (Animated, Animated),
    held: bool,
}
pub(super) struct Cards {
    window: ContainerVisual,
    content: ContainerVisual,
    over: Sheet,
    cards: HashMap<String, CardLayer>,
    geometry: Option<(Rect, f32)>,
    scroll: Option<f32>,
    order: Vec<String>,
    epoch: Instant,
}
impl Cards {
    pub fn new(gfx: &Gfx, host: &SpriteVisual) -> Result<Self> {
        let window = gfx.compositor().CreateContainerVisual()?;
        window.SetClip(&gfx.compositor().CreateInsetClip()?)?;
        let content = gfx.compositor().CreateContainerVisual()?;
        window.Children()?.InsertAtTop(&content)?;
        host.Children()?.InsertAtTop(&window)?;
        let over = Sheet::new(gfx)?;
        host.Children()?.InsertAtTop(&over.visual)?;
        Ok(Self {
            window,
            content,
            over,
            cards: HashMap::new(),
            geometry: None,
            scroll: None,
            order: Vec::new(),
            epoch: Instant::now(),
        })
    }
    pub fn remove(self, host: &SpriteVisual) -> Result<()> {
        host.Children()?.Remove(&self.window)?;
        host.Children()?.Remove(&self.over.visual)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        gfx: &Gfx,
        viewport: Rect,
        scroll: f32,
        scale: f32,
        spring: Option<Spring>,
        parts: (CardOps, Vec<DrawOp>),
        panel: (f32, f32),
        images: &HashMap<ImageId, Image>,
    ) -> Result<()> {
        let spring = spring.filter(|_| !echo_gfx::motion_prefs().reduced);
        let (parts, over) = parts;
        self.over.update(gfx, panel, scale, over, images)?;
        let geometry = (viewport, scale);
        let rescale = self.geometry.is_some_and(|(_, old)| old != scale);
        if self.geometry != Some(geometry) {
            self.window.SetOffset(Vector3 { X: viewport.x * scale, Y: viewport.y * scale, Z: 0.0 })?;
            self.window.SetSize(Vector2 { X: viewport.w * scale, Y: viewport.h * scale })?;
            self.geometry = Some(geometry);
        }
        if self.scroll != Some(scroll) {
            self.content.SetOffset(Vector3 { X: 0.0, Y: -scroll * scale, Z: 0.0 })?;
            self.scroll = Some(scroll);
        }
        let now = self.epoch.elapsed().as_secs_f64();
        let order: Vec<_> = parts.iter().map(|(s, _)| s.id.clone()).collect();
        self.cards.retain(|id, _| order.contains(id));
        for (spec, ops) in parts {
            let r = spec.rect;
            let to = (r.x - viewport.x, r.y - viewport.y + scroll);
            let card = match self.cards.entry(spec.id) {
                std::collections::hash_map::Entry::Occupied(at) => at.into_mut(),
                std::collections::hash_map::Entry::Vacant(at) => {
                    let sheet = Sheet::new(gfx)?;
                    let track = step_track(None, to, spring, now);
                    sheet.visual.SetOffset(Vector3 { X: to.0 * scale, Y: to.1 * scale, Z: 0.0 })?;
                    at.insert(CardLayer { sheet, track, held: spec.held })
                }
            };
            card.sheet.update(gfx, (r.w, r.h), scale, ops, images)?;
            let target = (card.track.0.target() as f32, card.track.1.target() as f32);
            if target != to || rescale || card.held != spec.held {
                let animate = if spec.held || rescale { None } else { spring };
                card.track = step_track(Some(card.track), to, animate, now);
                let visual: Visual = card.sheet.visual.cast()?;
                visual.StopAnimation(&HSTRING::from("Offset"))?;
                visual.SetOffset(Vector3 { X: to.0 * scale, Y: to.1 * scale, Z: 0.0 })?;
                if animate.is_some() {
                    spring_offset(gfx.compositor(), &visual, (&card.track.0, &card.track.1), None, now, scale)?;
                }
                card.held = spec.held;
            }
        }
        if self.order != order {
            let children = self.content.Children()?;
            children.RemoveAll()?;
            for id in &order {
                if let Some(card) = self.cards.get(id) {
                    children.InsertAtTop(&card.sheet.visual)?;
                }
            }
            self.order = order;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{Canvas, Color, RecordingCanvas};
    #[test]
    fn card_groups_keep_paths_and_share_the_bars_interruptible_tracks() {
        let gfx = Gfx::new().unwrap();
        let host = gfx.compositor().CreateSpriteVisual().unwrap();
        let mut layers = Cards::new(&gfx, &host).unwrap();
        let r = Rect::new(10.0, 200.0, 310.0, 164.0);
        let spec = Layer { id: "today".into(), rect: r, held: false };
        let mut draw = RecordingCanvas::new();
        draw.push_clip(Rect::new(0.0, 80.0, 972.0, 460.0), 0.0);
        draw.push_clip(r, 0.0);
        draw.path("M0 24L12 0L24 24Z", r, Color::rgba(1.0, 0.0, 0.0, 1.0));
        draw.pop_clip();
        draw.pop_clip();
        draw.fill_rrect(Rect::new(0.0, 540.0, 972.0, 60.0), 0.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        let (base, parts, over) = split(&draw.ops, &[spec], Rect::new(0.0, 80.0, 972.0, 460.0));
        assert_eq!(base.len(), 2);
        assert_eq!(parts.len(), 1);
        assert_eq!(over.len(), 1, "footer and popup operations stay above the card sheets");
        assert!(matches!(&parts[0].1[0], DrawOp::Path { rect, .. } if rect.x == 0.0 && rect.y == 0.0));
        let view = Rect::new(0.0, 80.0, 972.0, 460.0);
        // Compare the card-sheet image composition with the old single-surface picture.
        let card = echo_gfx::render_raster(r.w, r.h, 1.5, None, |p| {
            let mut c = crate::shell::canvas::PainterCanvas::new(p);
            crate::shell::canvas::replay(&parts[0].1, &mut c);
            c.error.map_or(Ok(()), Err)
        })
        .unwrap();
        let image = Image::from_pbgra(card.w, card.h, card.pbgra);
        let actual = echo_gfx::render_raster(972.0, 600.0, 1.5, None, |p| {
            let mut c = crate::shell::canvas::PainterCanvas::new(p);
            crate::shell::canvas::replay(&base, &mut c);
            c.push_clip(view, 0.0);
            p.draw_image(&image, echo_gfx::Rect::new(r.x, r.y, r.w, r.h), 1.0)?;
            c.pop_clip();
            crate::shell::canvas::replay(&over, &mut c);
            c.error.map_or(Ok(()), Err)
        })
        .unwrap();
        let expected = echo_gfx::render_raster(972.0, 600.0, 1.5, None, |p| {
            let mut c = crate::shell::canvas::PainterCanvas::new(p);
            crate::shell::canvas::replay(&draw.ops, &mut c);
            c.error.map_or(Ok(()), Err)
        })
        .unwrap();
        assert_eq!(actual.pbgra, expected.pbgra);
        let spring = Some(Spring::new(26.0, 0.92));
        layers
            .sync(&gfx, view, 0.0, 1.5, spring, (parts.clone(), over.clone()), (972.0, 600.0), &HashMap::new())
            .unwrap();
        let mut shifted = parts.clone();
        shifted[0].0.rect.x += 320.0;
        layers
            .sync(&gfx, view, 0.0, 1.5, spring, (shifted.clone(), over.clone()), (972.0, 600.0), &HashMap::new())
            .unwrap();
        let track = layers.cards["today"].track;
        assert_eq!(track.0.target(), 330.0);
        assert!(track.0.value(0.0) < 330.0);
        layers
            .sync(&gfx, view, 0.0, 1.5, spring, (shifted.clone(), over.clone()), (972.0, 600.0), &HashMap::new())
            .unwrap();
        assert_eq!(layers.cards["today"].track, track, "same target never restarts a spring");
        shifted[0].0.held = true;
        shifted[0].0.rect.x += 40.0;
        layers.sync(&gfx, view, 0.0, 1.5, spring, (shifted, over), (972.0, 600.0), &HashMap::new()).unwrap();
        assert_eq!(layers.cards["today"].track.0.sample(layers.epoch.elapsed().as_secs_f64()), (370.0, 0.0));
        layers.remove(&host).unwrap();
        assert_eq!(host.Children().unwrap().Count().unwrap(), 0);
    }
}
