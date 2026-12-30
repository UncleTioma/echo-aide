//! Where the pill's input window goes, and the field and panel inside it (pixels).

use crate::screen_side::{Dock, Rect};

use super::answer::MAX_H;

pub const WIDTH: f32 = 440.0;
pub const FIELD_H: f32 = 44.0;
pub const GAP: f32 = 8.0;
/// Room around the glass for its shadow.
pub const SHADOW: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// Screen pixels.
    pub window: Rect,
    /// Window pixels.
    pub field: Rect,
    /// The panel hangs above the field (bottom dock) instead of below it.
    pub grows_up: bool,
    /// Tallest panel that fits, window pixels.
    pub max_panel: i32,
    gap: i32,
}

impl Placement {
    /// The panel of `height` pixels, attached to the field's far side (window pixels).
    pub fn panel(&self, height: i32) -> Rect {
        let h = height.clamp(0, self.max_panel);
        let (top, bottom) = if self.grows_up {
            (self.field.top - self.gap - h, self.field.top - self.gap)
        } else {
            (self.field.bottom + self.gap, self.field.bottom + self.gap + h)
        };
        Rect::new(self.field.left, top, self.field.right, bottom)
    }
}

/// The field stays in the bar: `field` is the pill's column over the whole bar, so the panel
/// hangs off the bar's edge, starting at the pill's left.
pub fn place_inline(pill: Rect, card: Rect, area: Rect, dock: Dock, scale: f32) -> Placement {
    let px = |v: f32| (v * scale).round() as i32;
    let (w, h, gap, pad) = (px(WIDTH).min(area.width()), card.height(), px(GAP), px(SHADOW));
    let x = pill.left.min(area.right - w).max(area.left);
    let grows_up = dock != Dock::Top;
    let room = if grows_up { card.top - area.top } else { area.bottom - card.bottom } - gap;
    let max_panel = px(MAX_H).min(room).max(0);
    let above = if grows_up { gap + max_panel + pad } else { pad };
    let below = if grows_up { pad } else { gap + max_panel + pad };
    Placement {
        window: Rect::new(x - pad, card.top - above, x + w + pad, card.bottom + below),
        field: Rect::new(pad, above, pad + w, above + h),
        grows_up,
        max_panel,
        gap,
    }
}

/// `pill` and `card` (the bar) are screen pixels, `area` the monitor.
pub fn place(pill: Rect, card: Rect, area: Rect, dock: Dock, scale: f32) -> Placement {
    let px = |v: f32| (v * scale).round() as i32;
    let (w, h, gap, pad) = (px(WIDTH).min(area.width()), px(FIELD_H), px(GAP), px(SHADOW));
    let clamp_x = |x: i32| x.min(area.right - w).max(area.left);
    let centred = (pill.top + pill.bottom - h) / 2;
    let (x, y) = match dock {
        // A horizontal bar: the field covers the pill.
        Dock::Bottom | Dock::Top => (clamp_x(pill.left), centred),
        // A vertical bar is too narrow: the field opens beside it.
        Dock::Left => (clamp_x(card.right + gap), pill.top),
        Dock::Right => (clamp_x(card.left - gap - w), pill.top),
    };
    let y = y.min(area.bottom - h).max(area.top);
    let grows_up = dock == Dock::Bottom || (dock != Dock::Top && y > (area.top + area.bottom) / 2);
    let room = if grows_up { y - area.top } else { area.bottom - y - h } - gap;
    let max_panel = px(MAX_H).min(room).max(0);
    let above = if grows_up { gap + max_panel + pad } else { pad };
    let below = if grows_up { pad } else { gap + max_panel + pad };
    Placement {
        window: Rect::new(x - pad, y - above, x + w + pad, y + h + below),
        field: Rect::new(pad, above, pad + w, above + h),
        grows_up,
        max_panel,
        gap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 1920, 1080);

    fn screen(p: &Placement, r: Rect) -> Rect {
        Rect::new(r.left + p.window.left, r.top + p.window.top, r.right + p.window.left, r.bottom + p.window.top)
    }

    #[test]
    fn bottom_bar_covers_the_pill_and_grows_up() {
        let pill = Rect::new(8, 1036, 156, 1076);
        let p = place(pill, Rect::new(8, 1036, 1912, 1076), AREA, Dock::Bottom, 1.0);
        assert!(p.grows_up);
        assert_eq!(screen(&p, p.field), Rect::new(8, 1034, 448, 1078));
        let (small, big) = (p.panel(100), p.panel(300));
        // The edge next to the field stays put while the panel grows.
        assert_eq!(small.bottom, big.bottom);
        assert_eq!(big.bottom, p.field.top - 8);
        assert_eq!(p.panel(9999).height(), 360);
    }

    #[test]
    fn top_and_side_bars_stay_on_screen() {
        let top = place(Rect::new(1800, 4, 1900, 44), Rect::new(8, 4, 1912, 44), AREA, Dock::Top, 1.5);
        assert!(!top.grows_up);
        assert_eq!(screen(&top, top.field).right, 1920);
        assert_eq!(top.panel(10).top, top.field.bottom + 12);
        let card = Rect::new(4, 8, 44, 1072);
        let left = place(Rect::new(4, 8, 44, 46), card, AREA, Dock::Left, 1.0);
        assert_eq!(screen(&left, left.field).left, 52);
        assert!(!left.grows_up);
    }

    #[test]
    fn inline_panel_hangs_off_the_bar() {
        let card = Rect::new(0, 1016, 1920, 1080);
        let p = place_inline(Rect::new(500, 1026, 736, 1070), card, AREA, Dock::Bottom, 1.0);
        assert_eq!(screen(&p, p.panel(100)), Rect::new(500, 908, 940, 1008));
        let card = Rect::new(0, 0, 1920, 64);
        let p = place_inline(Rect::new(1800, 10, 1900, 54), card, AREA, Dock::Top, 1.0);
        assert_eq!(screen(&p, p.panel(100)), Rect::new(1480, 72, 1920, 172));
    }

    #[test]
    fn a_short_screen_limits_the_panel() {
        let area = Rect::new(0, 0, 800, 300);
        let p = place(Rect::new(8, 256, 156, 296), Rect::new(8, 256, 792, 296), area, Dock::Bottom, 1.0);
        assert!(p.max_panel < 360);
        assert!(p.window.top + p.panel(360).top >= 0);
    }
}
