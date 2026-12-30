//! Pure pixel geometry of the islands.

use echo_core::screen_side::{Dock, Rect};

/// DIP to pixels, rounded.
pub fn px(dip: i32, dpi: u32) -> i32 {
    (i64::from(dip) * i64::from(dpi.max(1)) + 48) as i32 / 96
}

/// The bar card inside its strip: `inset` pixels free on the short axis.
pub fn card(strip: Rect, dock: Dock, inset: i32) -> Rect {
    match dock {
        Dock::Bottom | Dock::Top => Rect::new(strip.left, strip.top + inset, strip.right, strip.bottom - inset),
        Dock::Left | Dock::Right => Rect::new(strip.left + inset, strip.top, strip.right - inset, strip.bottom),
    }
}

/// A panel of `size` next to the bar card, on the side away from the edge, centred on
/// `anchor` along the bar and kept `gap` inside `area`.
pub fn panel(card: Rect, area: Rect, anchor: (i32, i32), size: (i32, i32), dock: Dock, gap: i32) -> Rect {
    let (w, h) = size;
    let along = |centre: i32, len: i32, lo: i32, hi: i32| (centre - len / 2).min(hi - gap - len).max(lo + gap);
    let (x, y) = match dock {
        Dock::Bottom => (along(anchor.0, w, area.left, area.right), card.top - gap - h),
        Dock::Top => (along(anchor.0, w, area.left, area.right), card.bottom + gap),
        Dock::Left => (card.right + gap, along(anchor.1, h, area.top, area.bottom)),
        Dock::Right => (card.left - gap - w, along(anchor.1, h, area.top, area.bottom)),
    };
    Rect::new(x, y, x + w, y + h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0, 0, 1920, 1080);

    #[test]
    fn pixels_scale_with_dpi() {
        assert_eq!((px(48, 96), px(48, 144), px(2, 120)), (48, 72, 3));
    }

    #[test]
    fn panel_sits_off_the_edge_and_stays_on_screen() {
        let bar = Rect::new(8, 1036, 1912, 1076);
        assert_eq!(panel(bar, AREA, (960, 1056), (300, 200), Dock::Bottom, 8), Rect::new(810, 828, 1110, 1028));
        // Anchor near the right end: pushed back inside.
        assert_eq!(panel(bar, AREA, (1900, 1056), (300, 200), Dock::Bottom, 8).right, 1912);
        let left = Rect::new(4, 8, 44, 1072);
        assert_eq!(panel(left, AREA, (24, 20), (300, 200), Dock::Left, 8), Rect::new(52, 8, 352, 208));
        let top = Rect::new(8, 4, 1912, 44);
        assert_eq!(panel(top, AREA, (100, 24), (300, 200), Dock::Top, 8).top, 52);
        let right = Rect::new(1876, 8, 1916, 1072);
        assert_eq!(panel(right, AREA, (1896, 1070), (300, 200), Dock::Right, 8), Rect::new(1568, 872, 1868, 1072));
    }

    #[test]
    fn card_is_inset_across_the_bar_only() {
        let strip = Rect::new(8, 1032, 1912, 1080);
        assert_eq!(card(strip, Dock::Bottom, 4), Rect::new(8, 1036, 1912, 1076));
        assert_eq!(card(Rect::new(0, 8, 48, 1072), Dock::Left, 4), Rect::new(4, 8, 44, 1072));
    }
}
