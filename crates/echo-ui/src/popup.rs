//! Placing popups (select list, menu, tooltip) next to their anchor. Pure, so the host and tests share it.

use crate::geom::{Point, Rect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Above,
    Below,
    Left,
    Right,
}

/// Puts a `size` box on `side` of `anchor`, flips to the other side when only that one fits, then keeps it inside
/// `bounds`.
pub fn place_popup(anchor: Rect, size: Point, bounds: Rect, side: Side, gap: f32) -> Rect {
    let above = anchor.y - gap - size.y;
    let below = anchor.bottom() + gap;
    let left = anchor.x - gap - size.x;
    let right = anchor.right() + gap;
    let centered = anchor.center();
    let (x, y) = match side {
        Side::Above | Side::Below => {
            let (first, second) = if side == Side::Above { (above, below) } else { (below, above) };
            let fits = |y: f32| y >= bounds.y && y + size.y <= bounds.bottom();
            let y = if !fits(first) && fits(second) { second } else { first };
            (centered.x - size.x / 2.0, y)
        }
        Side::Left | Side::Right => {
            let (first, second) = if side == Side::Left { (left, right) } else { (right, left) };
            let fits = |x: f32| x >= bounds.x && x + size.x <= bounds.right();
            let x = if !fits(first) && fits(second) { second } else { first };
            (x, anchor.y)
        }
    };
    let clamp = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
    Rect::new(clamp(x, bounds.x, bounds.right() - size.x), clamp(y, bounds.y, bounds.bottom() - size.y), size.x, size.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: Rect = Rect::new(0.0, 0.0, 400.0, 300.0);

    #[test]
    fn keeps_the_wanted_side_when_it_fits() {
        let r = place_popup(Rect::new(100.0, 200.0, 40.0, 20.0), Point::new(80.0, 30.0), B, Side::Above, 8.0);
        assert_eq!(r, Rect::new(80.0, 162.0, 80.0, 30.0));
    }

    #[test]
    fn flips_and_clamps_at_edges() {
        let r = place_popup(Rect::new(0.0, 4.0, 40.0, 20.0), Point::new(100.0, 40.0), B, Side::Above, 8.0);
        assert_eq!(r, Rect::new(0.0, 32.0, 100.0, 40.0));
        let r = place_popup(Rect::new(380.0, 100.0, 20.0, 20.0), Point::new(100.0, 40.0), B, Side::Right, 4.0);
        assert_eq!(r.x, 276.0);
    }
}
