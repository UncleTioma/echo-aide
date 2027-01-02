//! Repainting only what changed: two recorded pictures are compared and the surface is
//! redrawn inside the rectangle that holds every difference.

use std::collections::HashMap;

use echo_gfx::windows::core::Result;
use echo_gfx::{Gfx, Image, Surface};
use echo_ui::{DrawOp, ImageId, Rect};

use super::canvas::{replay, PainterCanvas};

/// What a surface has to repaint to get from one picture to the next.
#[derive(Debug, PartialEq)]
pub enum Damage {
    None,
    Area(Rect),
    All,
}

/// How far ahead the comparison looks for ops that were inserted or removed.
const RESYNC: usize = 4;

/// The pixels an op may touch; `None` for ops that change how later ones are drawn, and for
/// those whose size is not known.
pub fn bounds(op: &DrawOp) -> Option<Rect> {
    Some(match op {
        // Text and glyphs are clipped to their box when drawn.
        DrawOp::FillRRect { rect, .. }
        | DrawOp::Glyph { rect, .. }
        | DrawOp::Image { rect, .. }
        | DrawOp::Path { rect, .. }
        | DrawOp::Serif { rect, .. }
        | DrawOp::Text { rect, .. } => *rect,
        DrawOp::StrokeRRect { rect, width, .. } => rect.inflate(*width),
        DrawOp::Line { a, b, width, .. } => {
            Rect::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs()).inflate(*width)
        }
        DrawOp::Arc { center, radius, width, .. } => {
            Rect::new(center.x - radius, center.y - radius, 2.0 * radius, 2.0 * radius).inflate(*width)
        }
        DrawOp::Shadow { rect, dy, blur, .. } => {
            Rect::new(rect.x, rect.y + dy, rect.w, rect.h).inflate(blur.max(0.0) / 2.0)
        }
        _ => return None,
    })
}

fn join(area: Option<Rect>, r: Rect) -> Rect {
    area.map_or(r, |u| {
        let (x, y) = (u.x.min(r.x), u.y.min(r.y));
        Rect::new(x, y, u.right().max(r.right()) - x, u.bottom().max(r.bottom()) - y)
    })
}

/// The pictures differ in a clip or an opacity. When whole groups of those came, went or changed,
/// everything before and after is drawn as it was, and the damage is what lies between.
fn between(old: &[DrawOp], new: &[DrawOp]) -> Damage {
    // Anywhere in the picture, also before the difference: it reads what is already there.
    if new.iter().any(|op| matches!(op, DrawOp::Blur { .. })) {
        return Damage::All;
    }
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[start..], &new[start..]);
    let end = old.iter().rev().zip(new.iter().rev()).take_while(|(a, b)| a == b).count();
    let mut area = None;
    // Clips (true) and opacities still open after the difference.
    let mut open: [Vec<bool>; 2] = Default::default();
    for (ops, open) in [&old[..old.len() - end], &new[..new.len() - end]].into_iter().zip(&mut open) {
        if ops.iter().any(|op| !walk(op, open, &mut area)) {
            return Damage::All;
        }
    }
    if open[0] != open[1] {
        return Damage::All;
    }
    // A group that only opens differently ends in the common part.
    let [mut open, _] = open;
    let mut rest = new[new.len() - end..].iter();
    while !open.is_empty() {
        if !rest.next().is_some_and(|op| walk(op, &mut open, &mut area)) {
            return Damage::All;
        }
    }
    area.map_or(Damage::None, |a| Damage::Area(a.inflate(2.0)))
}

/// Counts one op of a changed stretch; false when its reach is not known.
fn walk(op: &DrawOp, open: &mut Vec<bool>, area: &mut Option<Rect>) -> bool {
    match op {
        DrawOp::PushClip { .. } => open.push(true),
        DrawOp::PushOpacity(_) => open.push(false),
        DrawOp::PopClip => return open.pop() == Some(true),
        DrawOp::PopOpacity => return open.pop() == Some(false),
        op => match bounds(op) {
            Some(r) => *area = Some(join(*area, r)),
            None => return false,
        },
    }
    true
}

/// Ops found in both pictures, in the same order, draw the same pixels everywhere else.
/// A clip or opacity that never closes, or a blur (it reads what is already there), repaints all.
pub fn damage(old: &[DrawOp], new: &[DrawOp]) -> Damage {
    let (mut i, mut j) = (0, 0);
    let mut area: Option<Rect> = None;
    let mut add = |op: &DrawOp| bounds(op).map(|r| area = Some(join(area, r))).is_some();
    while i < old.len() || j < new.len() {
        let (a, b) = (old.get(i), new.get(j));
        if a == b {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        let inserted = a.and_then(|a| (1..=RESYNC).find(|&d| new.get(j + d) == Some(a)));
        let removed = b.and_then(|b| (1..=RESYNC).find(|&d| old.get(i + d) == Some(b)));
        let known = match (inserted, removed) {
            (Some(n), None) => {
                let ok = new[j..j + n].iter().all(&mut add);
                j += n;
                ok
            }
            (_, Some(n)) => {
                let ok = old[i..i + n].iter().all(&mut add);
                i += n;
                ok
            }
            (None, None) => {
                let ok = a.is_none_or(&mut add) && b.is_none_or(&mut add);
                (i, j) = ((i + 1).min(old.len()), (j + 1).min(new.len()));
                ok
            }
        };
        if !known {
            return between(old, new);
        }
    }
    let Some(area) = area else { return Damage::None };
    if new.iter().any(|op| matches!(op, DrawOp::Blur { .. })) {
        return Damage::All;
    }
    Damage::Area(area.inflate(2.0))
}

/// The ops that can show inside `area`; clips and opacities stay.
pub fn within(ops: &[DrawOp], area: Rect) -> Vec<DrawOp> {
    ops.iter()
        .filter(|op| {
            bounds(op).is_none_or(|r| {
                r.x - 1.0 < area.right()
                    && r.right() + 1.0 > area.x
                    && r.y - 1.0 < area.bottom()
                    && r.bottom() + 1.0 > area.y
            })
        })
        .cloned()
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Repaint {
    Skipped,
    /// Share of the surface that was drawn again.
    Partial(f32),
    Full,
}

impl std::fmt::Display for Repaint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Repaint::Skipped => f.write_str("skip"),
            Repaint::Partial(share) => write!(f, "part:{:.0}%", share * 100.0),
            Repaint::Full => f.write_str("full"),
        }
    }
}

/// What a surface shows now.
#[derive(Default)]
pub struct Drawn {
    pub ops: Vec<DrawOp>,
    images: HashMap<ImageId, Image>,
}

impl Drawn {
    /// Forgets the picture: the next one is drawn in full.
    pub fn clear(&mut self) {
        self.ops.clear();
        self.images.clear();
    }

    /// Brings `surface` (`size` in DIPs) up to `ops`. `fresh` is a surface with no picture yet.
    /// Nothing is drawn when the ops are those already on it.
    pub fn paint(
        &mut self,
        gfx: &Gfx,
        surface: &mut Surface,
        size: (f32, f32),
        ops: Vec<DrawOp>,
        images: &HashMap<ImageId, Image>,
        fresh: bool,
    ) -> Result<Repaint> {
        if !fresh && ops == self.ops {
            return Ok(Repaint::Skipped);
        }
        let whole = Rect::new(0.0, 0.0, size.0, size.1);
        let mut change = if fresh || self.ops.is_empty() { Damage::All } else { damage(&self.ops, &ops) };
        // A picture replaced under the same id has the same ops.
        if let Damage::Area(mut area) = change {
            for op in &ops {
                let DrawOp::Image { id, rect } = op else { continue };
                if !same_image(self.images.get(id), images.get(id)) {
                    area = join(Some(area), *rect);
                }
            }
            change = Damage::Area(area);
        }
        let area = match change {
            Damage::None => {
                self.ops = ops;
                return Ok(Repaint::Skipped);
            }
            Damage::Area(a) => a.intersect(&whole),
            Damage::All => whole,
        };
        let part = if area == whole { Vec::new() } else { within(&ops, area) };
        let list = if area == whole { &ops } else { &part };
        surface.paint_area(gfx, echo_gfx::Rect::new(area.x, area.y, area.w, area.h), |p| {
            p.clear();
            let mut canvas = PainterCanvas::new(p).with_images(images);
            replay(list, &mut canvas);
            canvas.error.map_or(Ok(()), Err)
        })?;
        self.ops = ops;
        self.images = self
            .ops
            .iter()
            .filter_map(|op| match op {
                DrawOp::Image { id, .. } => images.get(id).map(|i| (*id, i.clone())),
                _ => None,
            })
            .collect();
        Ok(if area == whole { Repaint::Full } else { Repaint::Partial((area.w * area.h) / (size.0 * size.1).max(1.0)) })
    }
}

fn same_image(a: Option<&Image>, b: Option<&Image>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.same(b),
        (None, None) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::Color;

    fn fill(y: f32, a: f32) -> DrawOp {
        DrawOp::FillRRect {
            rect: Rect::new(10.0, y, 20.0, 20.0),
            radius: 0.0,
            color: Color { r: 0.0, g: 0.0, b: 0.0, a },
        }
    }

    #[test]
    fn inserted_and_removed_ops_damage_only_themselves() {
        let old = [fill(0.0, 1.0), fill(200.0, 1.0), fill(400.0, 1.0)];
        let new = [fill(0.0, 1.0), fill(200.0, 1.0), fill(220.0, 0.5), fill(400.0, 1.0)];
        let area = Damage::Area(Rect::new(8.0, 218.0, 24.0, 24.0));
        assert_eq!(damage(&old, &new), area);
        assert_eq!(damage(&new, &old), area);
        assert_eq!(damage(&old, &old), Damage::None);
        assert_eq!(within(&new, Rect::new(8.0, 218.0, 24.0, 24.0)).len(), 2);
    }

    #[test]
    fn a_changed_clip_repaints_what_it_holds() {
        let clip = |w| DrawOp::PushClip { rect: Rect::new(0.0, 0.0, w, 5.0), radius: 0.0 };
        let (head, tail) = (fill(400.0, 1.0), fill(800.0, 1.0));
        let plain = [head.clone(), fill(0.0, 1.0), tail.clone()];
        let clipped = |w| [head.clone(), clip(w), fill(0.0, 1.0), DrawOp::PopClip, tail.clone()];
        let area = Damage::Area(Rect::new(8.0, -2.0, 24.0, 24.0));
        assert_eq!(damage(&plain, &clipped(5.0)), area);
        assert_eq!(damage(&clipped(5.0), &plain), area);
        // Only the start of the group differs.
        assert_eq!(damage(&clipped(5.0), &clipped(6.0)), area);
        assert_eq!(damage(&plain, &[head.clone(), clip(5.0), fill(0.0, 1.0), tail.clone()]), Damage::All);
    }

    #[test]
    fn a_blur_before_a_fading_group_repaints_all() {
        let blur = DrawOp::Blur { rect: Rect::new(0.0, 0.0, 50.0, 50.0), sigma: 4.0 };
        let faded = |a| [blur.clone(), DrawOp::PushOpacity(a), fill(0.0, 1.0), DrawOp::PopOpacity];
        assert_eq!(damage(&faded(0.2), &faded(0.4)), Damage::All);
    }

    #[test]
    fn a_group_that_fades_repaints_only_its_place() {
        let faded =
            |a| [fill(400.0, 1.0), DrawOp::PushOpacity(a), fill(0.0, 1.0), DrawOp::PopOpacity, fill(800.0, 1.0)];
        assert_eq!(damage(&faded(0.2), &faded(0.4)), Damage::Area(Rect::new(8.0, -2.0, 24.0, 24.0)));
    }
}

#[cfg(test)]
mod idle_tests {
    use super::*;

    /// A tick that changes nothing must not touch the surface: every touch is a compositor frame.
    #[test]
    fn the_same_picture_is_not_drawn_again() {
        let gfx = Gfx::new().unwrap();
        let mut surface = Surface::new(&gfx, 40.0, 20.0, 1.0).unwrap();
        let ops = vec![DrawOp::FillRRect {
            rect: Rect::new(2.0, 2.0, 10.0, 10.0),
            radius: 2.0,
            color: echo_ui::Color::rgba(1.0, 0.0, 0.0, 1.0),
        }];
        let (mut drawn, images) = (Drawn::default(), HashMap::new());
        let mut paint = |ops, fresh| drawn.paint(&gfx, &mut surface, (40.0, 20.0), ops, &images, fresh).unwrap();
        assert_eq!(paint(ops.clone(), true), Repaint::Full);
        assert_eq!(paint(ops, false), Repaint::Skipped);
    }
}
