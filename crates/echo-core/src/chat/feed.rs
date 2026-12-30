//! Virtualized message feed: variable item heights, windowing, scroll anchoring and wheel easing.
//! Heights start as estimates and are replaced when an item is laid out.

use std::ops::Range;

/// Logical px per wheel notch.
pub const WHEEL_STEP: f32 = 72.0;
/// Share of the remaining distance covered per second is `1 - exp(-EASE)`.
const EASE: f32 = 18.0;

#[derive(Clone, Debug, Default)]
pub struct Feed {
    /// `tops[i]` is the top of item `i`; the last entry is the content height.
    tops: Vec<f32>,
    offset: f32,
    target: f32,
    viewport: f32,
    /// Stays at the newest message while true.
    follow: bool,
}

impl Feed {
    pub fn new(heights: impl IntoIterator<Item = f32>) -> Feed {
        let mut feed = Feed { follow: true, ..Feed::default() };
        feed.reset(heights);
        feed
    }

    /// Replaces every height (new session or new width), keeping the follow flag.
    pub fn reset(&mut self, heights: impl IntoIterator<Item = f32>) {
        let mut top = 0.0;
        self.tops.clear();
        self.tops.push(0.0);
        for h in heights {
            top += h.max(0.0);
            self.tops.push(top);
        }
        self.settle();
    }

    pub fn len(&self) -> usize {
        self.tops.len().saturating_sub(1)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn content_height(&self) -> f32 {
        self.tops.last().copied().unwrap_or(0.0)
    }
    pub fn height(&self, i: usize) -> f32 {
        self.tops[i + 1] - self.tops[i]
    }
    /// Top of item `i` relative to the viewport top.
    pub fn item_y(&self, i: usize) -> f32 {
        self.tops[i] - self.offset
    }
    pub fn offset(&self) -> f32 {
        self.offset
    }
    pub fn viewport(&self) -> f32 {
        self.viewport
    }
    pub fn following(&self) -> bool {
        self.follow
    }
    pub fn max_offset(&self) -> f32 {
        (self.content_height() - self.viewport).max(0.0)
    }

    pub fn push(&mut self, height: f32) {
        if self.tops.is_empty() {
            self.tops.push(0.0);
        }
        let top = self.content_height();
        self.tops.push(top + height.max(0.0));
        self.settle();
    }

    pub fn set_viewport(&mut self, height: f32) {
        self.viewport = height.max(0.0);
        self.settle();
    }

    /// Records the measured height. What is on screen does not move when an item above it changes.
    pub fn set_height(&mut self, i: usize, height: f32) {
        if i >= self.len() {
            return;
        }
        let delta = height.max(0.0) - self.height(i);
        if delta.abs() < 0.5 {
            return;
        }
        let above = self.tops[i + 1] <= self.offset;
        for top in &mut self.tops[i + 1..] {
            *top += delta;
        }
        if above && !self.follow {
            self.offset += delta;
            self.target += delta;
        }
        self.settle();
    }

    /// Items intersecting the viewport, widened by `overscan` px on both sides.
    pub fn visible(&self, overscan: f32) -> Range<usize> {
        let n = self.len();
        if n == 0 || self.viewport <= 0.0 {
            return 0..0;
        }
        let from = self.offset - overscan;
        let to = self.offset + self.viewport + overscan;
        let first = self.tops[1..].partition_point(|&bottom| bottom <= from);
        let last = self.tops[..n].partition_point(|&top| top < to);
        first.min(n)..last.max(first.min(n))
    }

    /// Jumps, without easing.
    pub fn scroll_to(&mut self, offset: f32) {
        self.offset = offset.clamp(0.0, self.max_offset());
        self.target = self.offset;
        self.follow = self.offset >= self.max_offset() - 1.0;
    }

    pub fn scroll_to_end(&mut self) {
        self.follow = true;
        self.settle();
    }

    /// Positive notches go towards older messages (wheel away from the user).
    pub fn wheel(&mut self, notches: f32) {
        self.target = (self.target - notches * WHEEL_STEP).clamp(0.0, self.max_offset());
        self.follow = self.target >= self.max_offset() - 1.0;
    }

    pub fn is_moving(&self) -> bool {
        (self.target - self.offset).abs() >= 0.5
    }

    /// Eases towards the wheel target; true while another frame is needed.
    pub fn advance(&mut self, dt: f32) -> bool {
        self.offset += (self.target - self.offset) * (1.0 - (-EASE * dt.max(0.0)).exp());
        if !self.is_moving() {
            self.offset = self.target;
        }
        self.is_moving()
    }

    /// `(y, height)` of the scrollbar thumb inside a track of `track` px.
    pub fn thumb(&self, track: f32) -> Option<(f32, f32)> {
        let max = self.max_offset();
        if max <= 0.0 || track <= 0.0 {
            return None;
        }
        let h = (track * self.viewport / self.content_height()).clamp(24.0_f32.min(track), track);
        Some(((track - h) * self.offset / max, h))
    }

    /// Offset for a thumb dragged `dy` px from where `start` was the offset.
    pub fn drag_offset(&self, start: f32, dy: f32, track: f32) -> f32 {
        let thumb = self.thumb(track).map_or(track, |t| t.1);
        if track <= thumb {
            return start;
        }
        start + dy * self.max_offset() / (track - thumb)
    }

    fn settle(&mut self) {
        let max = self.max_offset();
        if self.follow {
            self.offset = max;
            self.target = max;
        } else {
            self.offset = self.offset.clamp(0.0, max);
            self.target = self.target.clamp(0.0, max);
        }
    }
}

/// Height guess for an item that has not been laid out yet.
pub fn estimate_height(text: &str, width: f32) -> f32 {
    let per_line = (width / 7.0).max(1.0) as usize;
    let lines: usize = text.lines().map(|l| l.chars().count().div_ceil(per_line).max(1)).sum();
    lines.max(1) as f32 * 20.0 + 36.0
}

/// Greedy word wrap for plain text; a word wider than the line is cut by characters.
pub fn wrap_plain(text: &str, width: f32, mut measure: impl FnMut(&str) -> f32) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        let mut current = String::new();
        for word in line.split_inclusive(' ') {
            let joined = format!("{current}{word}");
            if measure(joined.trim_end()) <= width {
                current = joined;
                continue;
            }
            if !current.is_empty() {
                out.push(current.trim_end().to_string());
                current.clear();
            }
            if measure(word.trim_end()) <= width {
                current.push_str(word);
                continue;
            }
            for c in word.chars() {
                current.push(c);
                if measure(&current) > width && current.chars().count() > 1 {
                    current.pop();
                    out.push(std::mem::take(&mut current));
                    current.push(c);
                }
            }
        }
        out.push(current.trim_end().to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(n: usize) -> Feed {
        let mut f = Feed::new(std::iter::repeat_n(50.0, n));
        f.set_viewport(500.0);
        f
    }

    #[test]
    fn thousand_items_keep_a_small_window() {
        let mut f = feed(1000);
        assert_eq!(f.content_height(), 50_000.0);
        assert_eq!(f.visible(0.0), 990..1000);
        f.scroll_to(25_000.0);
        assert_eq!(f.visible(0.0), 500..510);
        assert_eq!(f.visible(100.0), 498..512);
        f.scroll_to(0.0);
        assert_eq!(f.visible(0.0), 0..10);
        assert_eq!(feed(0).visible(100.0), 0..0);
        assert_eq!(feed(1).visible(0.0), 0..1);
    }

    #[test]
    fn measuring_above_keeps_the_picture_still() {
        let mut f = feed(100);
        f.scroll_to(1000.0);
        let before = f.item_y(20);
        f.set_height(3, 200.0);
        assert_eq!(f.item_y(20), before);
        f.set_height(60, 10.0);
        assert_eq!(f.item_y(20), before);
    }

    #[test]
    fn follows_new_content_until_scrolled_up() {
        let mut f = feed(20);
        f.push(80.0);
        assert_eq!(f.offset(), f.max_offset());
        f.set_height(20, 300.0);
        assert_eq!(f.offset(), f.max_offset());
        f.wheel(1.0);
        while f.advance(0.016) {}
        assert!(!f.following());
        let at = f.offset();
        f.push(80.0);
        assert_eq!(f.offset(), at);
        f.scroll_to_end();
        assert_eq!(f.offset(), f.max_offset());
    }

    #[test]
    fn wheel_eases_and_stops() {
        let mut f = feed(100);
        let start = f.offset();
        f.wheel(2.0);
        assert!(f.is_moving());
        assert!(f.advance(0.016));
        assert!(f.offset() < start && f.offset() > start - 2.0 * WHEEL_STEP);
        for _ in 0..100 {
            f.advance(0.016);
        }
        assert!(!f.is_moving());
        assert_eq!(f.offset(), start - 2.0 * WHEEL_STEP);
    }

    #[test]
    fn thumb_and_drag() {
        let mut f = feed(100);
        f.scroll_to(0.0);
        let (y, h) = f.thumb(500.0).unwrap();
        assert_eq!((y, h), (0.0, 50.0));
        assert_eq!(f.drag_offset(0.0, 450.0, 500.0), f.max_offset());
        assert!(feed(3).thumb(500.0).is_none());
    }

    #[test]
    fn wrapping_and_estimates() {
        let chars = |s: &str| s.chars().count() as f32;
        assert_eq!(wrap_plain("one two three", 7.0, chars), ["one two", "three"]);
        assert_eq!(wrap_plain("abcdefgh", 3.0, chars), ["abc", "def", "gh"]);
        assert_eq!(wrap_plain("a\n\nb", 9.0, chars), ["a", "", "b"]);
        assert!(estimate_height(&"word ".repeat(100), 300.0) > estimate_height("hi", 300.0));
    }
}
