//! Fixed-height virtual list: only strips near the visible range are painted and recorded.

use crate::geom::Rect;
use crate::ui::Ui;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VirtualList {
    pub count: usize,
    pub item_h: f32,
    /// Extra items kept above and below the viewport so scrolling never shows a gap.
    pub overscan: usize,
}

impl VirtualList {
    pub fn new(count: usize, item_h: f32) -> VirtualList {
        VirtualList { count, item_h, overscan: 2 }
    }
    pub fn content_height(&self) -> f32 {
        self.count as f32 * self.item_h
    }
    pub fn max_scroll(&self, viewport_h: f32) -> f32 {
        (self.content_height() - viewport_h).max(0.0)
    }
    pub fn clamp_scroll(&self, scroll: f32, viewport_h: f32) -> f32 {
        scroll.clamp(0.0, self.max_scroll(viewport_h))
    }
    /// Items to paint for `scroll` (px from the top), including overscan.
    pub fn visible_range(&self, scroll: f32, viewport_h: f32) -> Range<usize> {
        if self.count == 0 || self.item_h <= 0.0 || viewport_h <= 0.0 {
            return 0..0;
        }
        let s = self.clamp_scroll(scroll, viewport_h);
        let first = (s / self.item_h).floor() as usize;
        let last = ((s + viewport_h) / self.item_h).ceil() as usize;
        first.saturating_sub(self.overscan)..(last + self.overscan).min(self.count)
    }
    /// Rect of item `i` inside `viewport` for the given scroll.
    pub fn item_rect(&self, i: usize, viewport: Rect, scroll: f32) -> Rect {
        Rect::new(viewport.x, viewport.y + i as f32 * self.item_h - scroll, viewport.w, self.item_h)
    }
    /// New scroll offset that brings item `i` fully into view (unchanged when it already is).
    pub fn scroll_to_reveal(&self, i: usize, scroll: f32, viewport_h: f32) -> f32 {
        let top = i as f32 * self.item_h;
        let bottom = top + self.item_h;
        let s = if top < scroll {
            top
        } else if bottom > scroll + viewport_h {
            bottom - viewport_h
        } else {
            scroll
        };
        self.clamp_scroll(s, viewport_h)
    }
}

impl<A: Clone> Ui<'_, A> {
    /// Paints the visible strip of `list` inside `viewport`, clipped; `item(ui, index, rect)` draws one item.
    /// Returns the scroll actually used (clamped).
    pub fn virtual_list(
        &mut self,
        list: &VirtualList,
        viewport: Rect,
        scroll: f32,
        mut item: impl FnMut(&mut Self, usize, Rect),
    ) -> f32 {
        let scroll = list.clamp_scroll(scroll, viewport.h);
        self.clip(viewport, 0.0, |ui| {
            for i in list.visible_range(scroll, viewport.h) {
                let r = list.item_rect(i, viewport, scroll);
                // Index-based id: stable while the list scrolls, unlike the draw order.
                ui.with_id(&i, |ui| item(ui, i, r));
            }
        });
        scroll
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l() -> VirtualList {
        VirtualList { count: 1000, item_h: 20.0, overscan: 2 }
    }

    #[test]
    fn range_covers_viewport_plus_overscan() {
        // viewport 100 px = 5 items at scroll 0 → 0..5 + 2
        assert_eq!(l().visible_range(0.0, 100.0), 0..7);
        // scroll 205 → first item 10, last ceil(305/20)=16
        assert_eq!(l().visible_range(205.0, 100.0), 8..18);
    }

    #[test]
    fn range_clamps_at_the_end_and_for_empty() {
        assert_eq!(l().visible_range(1e9, 100.0), 993..1000);
        assert_eq!(VirtualList::new(0, 20.0).visible_range(0.0, 100.0), 0..0);
        assert_eq!(VirtualList::new(3, 20.0).visible_range(0.0, 100.0), 0..3);
    }

    #[test]
    fn reveal_scrolls_minimally() {
        let l = l();
        assert_eq!(l.scroll_to_reveal(5, 0.0, 100.0), 20.0); // item 5 ends at 120
        assert_eq!(l.scroll_to_reveal(2, 100.0, 100.0), 40.0);
        assert_eq!(l.scroll_to_reveal(7, 100.0, 100.0), 100.0); // already visible (140..160)
    }

    #[test]
    fn item_rect_follows_scroll() {
        let r = l().item_rect(10, Rect::new(5.0, 50.0, 200.0, 100.0), 150.0);
        assert_eq!(r, Rect::new(5.0, 100.0, 200.0, 20.0));
    }
}
