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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotifPlan {
    pub from: Rect,
    pub from_radius: f32,
    pub to: Rect,
    pub to_radius: f32,
    pub enter_dir: (f32, f32),
}

#[allow(clippy::too_many_arguments)]
pub fn notif_card(
    bar: Rect,
    bar_shown: bool,
    pill: Rect,
    area: Rect,
    size: (i32, i32),
    dock: Dock,
    gap: i32,
    to_radius: f32,
    obstacles: &[Rect],
) -> Option<NotifPlan> {
    let w = size.0.min((area.width() - 2 * gap).max(1));
    let h = size.1.min((area.height() - 2 * gap).max(1));
    if w <= 0 || h <= 0 {
        return None;
    }
    let sliver = 4.min(gap.max(2));
    let (from, from_radius, anchor_bar) = if bar_shown {
        (pill, (pill.width().min(pill.height()) as f32) * 0.5, bar)
    } else {
        let (from, edge_bar) = match dock {
            Dock::Bottom => (
                Rect::new(pill.left, area.bottom - sliver, pill.right, area.bottom),
                Rect::new(bar.left, area.bottom, bar.right, area.bottom),
            ),
            Dock::Top => (
                Rect::new(pill.left, area.top, pill.right, area.top + sliver),
                Rect::new(bar.left, area.top, bar.right, area.top),
            ),
            Dock::Left => (
                Rect::new(area.left, pill.top, area.left + sliver, pill.bottom),
                Rect::new(area.left, bar.top, area.left, bar.bottom),
            ),
            Dock::Right => (
                Rect::new(area.right - sliver, pill.top, area.right, pill.bottom),
                Rect::new(area.right, bar.top, area.right, bar.bottom),
            ),
        };
        (from, (sliver as f32) * 0.5, edge_bar)
    };

    let center = ((from.left + from.right) / 2, (from.top + from.bottom) / 2);
    let raw_base = panel(anchor_bar, area, center, (w, h), dock, gap);
    let clamp = |r: Rect| {
        let x = r.left.min(area.right - gap - w).max(area.left + gap);
        let y = r.top.min(area.bottom - gap - h).max(area.top + gap);
        Rect::new(x, y, x + w, y + h)
    };
    let in_area = |r: &Rect| {
        r.left >= area.left + gap
            && r.right <= area.right - gap
            && r.top >= area.top + gap
            && r.bottom <= area.bottom - gap
    };
    let base = clamp(raw_base);
    if !in_area(&base) {
        return None;
    }

    let expanded = |r: &Rect| Rect::new(r.left - gap, r.top - gap, r.right + gap, r.bottom + gap);
    let clear = |cand: &Rect| {
        in_area(cand)
            && (!bar_shown || !cand.intersects(&bar))
            && obstacles.iter().filter(|o| !o.is_empty()).all(|o| !cand.intersects(&expanded(o)))
    };

    let to = if clear(&base) {
        base
    } else {
        let mut candidates = Vec::new();
        for obs in obstacles.iter().filter(|o| !o.is_empty()) {
            match dock {
                Dock::Bottom | Dock::Top => {
                    candidates.push(Rect::new(obs.left - gap - w, base.top, obs.left - gap, base.bottom));
                    candidates.push(Rect::new(obs.right + gap, base.top, obs.right + gap + w, base.bottom));
                }
                Dock::Left | Dock::Right => {
                    candidates.push(Rect::new(base.left, obs.top - gap - h, base.right, obs.top - gap));
                    candidates.push(Rect::new(base.left, obs.bottom + gap, base.right, obs.bottom + gap + h));
                }
            }
            let away = match dock {
                Dock::Bottom => Rect::new(base.left, obs.top - gap - h, base.right, obs.top - gap),
                Dock::Top => Rect::new(base.left, obs.bottom + gap, base.right, obs.bottom + gap + h),
                Dock::Left => Rect::new(obs.right + gap, base.top, obs.right + gap + w, base.bottom),
                Dock::Right => Rect::new(obs.left - gap - w, base.top, obs.left - gap, base.bottom),
            };
            candidates.push(away);
        }
        let base_cx = (base.left + base.right) as i64;
        let base_cy = (base.top + base.bottom) as i64;
        candidates.into_iter().filter(|c| clear(c)).min_by_key(|c| {
            let dx = (c.left + c.right) as i64 - base_cx;
            let dy = (c.top + c.bottom) as i64 - base_cy;
            dx * dx + dy * dy
        })?
    };

    let enter_dir = match dock {
        Dock::Bottom => (0.0, 1.0),
        Dock::Top => (0.0, -1.0),
        Dock::Left => (-1.0, 0.0),
        Dock::Right => (1.0, 0.0),
    };
    Some(NotifPlan { from, from_radius, to, to_radius, enter_dir })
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

    #[test]
    fn notif_card_starts_at_pill_and_stays_inside_screen_for_all_four_edges() {
        let size = (360, 86);
        let gap = 8;
        let to_radius = 16.0;
        let cases = [
            (Dock::Bottom, Rect::new(8, 1016, 1912, 1080), Rect::new(100, 1026, 336, 1070)),
            (Dock::Bottom, Rect::new(8, 1016, 1912, 1080), Rect::new(1800, 1026, 1900, 1070)),
            (Dock::Top, Rect::new(8, 0, 1912, 64), Rect::new(20, 10, 256, 54)),
            (Dock::Top, Rect::new(8, 0, 1912, 64), Rect::new(1750, 10, 1900, 54)),
            (Dock::Left, Rect::new(0, 8, 64, 1072), Rect::new(10, 20, 54, 60)),
            (Dock::Left, Rect::new(0, 8, 64, 1072), Rect::new(10, 1000, 54, 1044)),
            (Dock::Right, Rect::new(1856, 8, 1920, 1072), Rect::new(1866, 20, 1910, 60)),
            (Dock::Right, Rect::new(1856, 8, 1920, 1072), Rect::new(1866, 1000, 1910, 1044)),
        ];
        for (dock, bar, pill) in cases {
            let plan = notif_card(bar, true, pill, AREA, size, dock, gap, to_radius, &[]).expect("plan");
            assert_eq!(plan.from, pill);
            assert_eq!(plan.from_radius, (pill.width().min(pill.height()) as f32) * 0.5);
            assert!(plan.to.left >= AREA.left + gap && plan.to.right <= AREA.right - gap, "{dock:?} {:?}", plan.to);
            assert!(plan.to.top >= AREA.top + gap && plan.to.bottom <= AREA.bottom - gap, "{dock:?} {:?}", plan.to);
            assert!(!plan.to.intersects(&bar), "{dock:?} overlaps bar");
            match dock {
                Dock::Bottom => assert_eq!(plan.to.bottom, bar.top - gap),
                Dock::Top => assert_eq!(plan.to.top, bar.bottom + gap),
                Dock::Left => assert_eq!(plan.to.left, bar.right + gap),
                Dock::Right => assert_eq!(plan.to.right, bar.left - gap),
            }
        }
    }

    #[test]
    fn notif_card_shows_at_edge_when_bar_hidden_and_avoids_popups() {
        let bar = Rect::new(8, 1016, 1912, 1080);
        let pill = Rect::new(840, 1026, 1076, 1070);
        let hidden = notif_card(bar, false, pill, AREA, (360, 86), Dock::Bottom, 8, 16.0, &[]).unwrap();
        assert_eq!(hidden.to.bottom, AREA.bottom - 8);
        assert_eq!(hidden.from.left, pill.left);
        assert_eq!(hidden.from.right, pill.right);
        assert_eq!(hidden.from.bottom, AREA.bottom);

        let popup = Rect::new(780, 700, 1140, 1008);
        let clear = notif_card(bar, true, pill, AREA, (360, 86), Dock::Bottom, 8, 16.0, &[popup]).unwrap();
        assert!(!clear.to.intersects(&popup));
        assert!(clear.to.left >= AREA.left + 8 && clear.to.right <= AREA.right - 8);

        let giant = Rect::new(8, 8, 1912, 1008);
        assert!(notif_card(bar, true, pill, AREA, (360, 86), Dock::Bottom, 8, 16.0, &[giant]).is_none());
    }
}
