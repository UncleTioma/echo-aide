//! Where bar items sit. Pure: widths in DIP in, positions out.
//!
//! One configured screen: a single row with no limit; the bar scrolls horizontally.
//! Two or more screens: a fixed grid. Items fill page 1, spill to the next page in order,
//! and the last page takes the rest even if it overflows. The page indicator is shown only
//! when more than one page is in use.

/// Bar geometry in DIP. `capacity` is the available bar length along the dock axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub capacity: f64,
    pub gap: f64,
    pub pad: f64,
}

/// Lets a row sit 1 DIP past the edge without spilling; matches the TS tolerance.
const TOLERANCE: f64 = 1.0;

/// Width of a row with `widths` laid out with `gap` between items and `pad` at both ends.
pub fn used_width(widths: &[f64], gap: f64, pad: f64) -> f64 {
    if widths.is_empty() {
        return 2.0 * pad;
    }
    let sum: f64 = widths.iter().sum();
    sum + gap * (widths.len() as f64 - 1.0) + 2.0 * pad
}

pub fn fits(widths: &[f64], m: Metrics) -> bool {
    used_width(widths, m.gap, m.pad) <= m.capacity + TOLERANCE
}

/// Where a new item of `width` goes when `from` is full: the current screen, then the next
/// ones in order (wrapping), then a new screen if fewer than `max_screens` exist. `None` when
/// the item fits nowhere and no screen can be added.
pub fn pick_screen_for(width: f64, from: usize, screens: &[Vec<f64>], m: Metrics, max_screens: usize) -> Option<usize> {
    let n = screens.len();
    if n > 0 {
        let start = from.min(n - 1);
        for offset in 0..n {
            let idx = (start + offset) % n;
            let mut candidate = screens[idx].clone();
            candidate.push(width);
            if fits(&candidate, m) {
                return Some(idx);
            }
        }
    }
    (n < max_screens).then_some(n)
}

/// Splits a run of widths into consecutive pages that each fit. An item too wide for any page
/// sits alone. At most `max_pages` pages: the last one takes everything that remains.
/// Returns indices into `widths`.
pub fn split_into_pages(widths: &[f64], m: Metrics, max_pages: usize) -> Vec<Vec<usize>> {
    let mut pages: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    for (i, &w) in widths.iter().enumerate() {
        if current.is_empty() {
            current.push(i);
            continue;
        }
        let mut candidate: Vec<f64> = current.iter().map(|&j| widths[j]).collect();
        candidate.push(w);
        if pages.len() + 1 < max_pages && !fits(&candidate, m) {
            pages.push(std::mem::take(&mut current));
            current.push(i);
        } else {
            current.push(i);
        }
    }
    if !current.is_empty() {
        pages.push(current);
    }
    pages
}

/// One item's place. `x` is in the bar's coordinates: for one screen it includes the scroll
/// offset's content space (subtract `BarPages::scroll` to get the on-screen position); for the
/// grid it is relative to the start of its page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub index: usize,
    pub page: usize,
    pub x: f64,
    pub width: f64,
    /// True when the item sticks out past its page (only possible on the last page or for an
    /// item wider than the page). Always false with one screen, which scrolls instead.
    pub overflows: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarPages {
    pub items: Vec<Placed>,
    /// Pages in use; 0 when there are no items.
    pub pages: usize,
    /// Clamped scroll offset. Always 0 with two or more screens.
    pub scroll: f64,
    /// Largest useful scroll offset. Always 0 with two or more screens.
    pub max_scroll: f64,
    /// Width of the whole row including both pads.
    pub content_width: f64,
}

impl BarPages {
    /// The page indicator is shown only when there is more than one page to switch between.
    pub fn show_indicator(&self) -> bool {
        self.pages > 1
    }

    pub fn page_items(&self, page: usize) -> impl Iterator<Item = &Placed> {
        self.items.iter().filter(move |p| p.page == page)
    }
}

/// Lays out `widths` on a bar with `screens` configured screens (0 counts as 1).
/// `scroll` is used only with one screen and is clamped to `[0, max_scroll]`.
pub fn layout(widths: &[f64], m: Metrics, screens: usize, scroll: f64) -> BarPages {
    let content_width = used_width(widths, m.gap, m.pad);
    if screens.max(1) == 1 {
        let max_scroll = (content_width - m.capacity).max(0.0);
        let scroll = if scroll.is_nan() { 0.0 } else { scroll.clamp(0.0, max_scroll) };
        let mut x = m.pad;
        let items = widths
            .iter()
            .enumerate()
            .map(|(index, &width)| {
                let placed = Placed { index, page: 0, x, width, overflows: false };
                x += width + m.gap;
                placed
            })
            .collect::<Vec<_>>();
        let pages = usize::from(!items.is_empty());
        return BarPages { items, pages, scroll, max_scroll, content_width };
    }

    let pages = split_into_pages(widths, m, screens);
    let mut items = Vec::with_capacity(widths.len());
    for (page, indices) in pages.iter().enumerate() {
        let mut x = m.pad;
        for &index in indices {
            let width = widths[index];
            // Right edge plus the trailing pad must stay inside the bar (same tolerance as `fits`).
            let overflows = x + width + m.pad > m.capacity + TOLERANCE;
            items.push(Placed { index, page, x, width, overflows });
            x += width + m.gap;
        }
    }
    BarPages { pages: pages.len(), items, scroll: 0.0, max_scroll: 0.0, content_width }
}

/// A screen's extent along the bar, in the same units as the scroll offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub left: f64,
    pub width: f64,
}

/// A scroll position that keeps one screen's edge in view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub stop: f64,
    pub screen: usize,
}

/// Wheel and key navigation stops: every screen start, plus steps of `rail_width` inside
/// screens wider than the rail. Stops are clamped to `[0, max_scroll]`; stops within 1 unit of
/// the previous one merge, keeping the lower screen index.
pub fn page_stops(screens: &[Span], rail_width: f64, max_scroll: f64) -> Vec<Stop> {
    let max = max_scroll.max(0.0);
    let clamp = |v: f64| v.clamp(0.0, max);
    let mut raw: Vec<Stop> = Vec::new();
    for (screen, s) in screens.iter().enumerate() {
        raw.push(Stop { stop: clamp(s.left), screen });
        if rail_width > 0.0 && s.width > rail_width {
            let end = s.left + s.width - rail_width;
            let mut pos = s.left + rail_width;
            while pos < end {
                raw.push(Stop { stop: clamp(pos), screen });
                pos += rail_width;
            }
            raw.push(Stop { stop: clamp(end), screen });
        }
    }
    raw.sort_by(|a, b| a.stop.total_cmp(&b.stop).then(a.screen.cmp(&b.screen)));
    let mut merged: Vec<Stop> = Vec::new();
    for item in raw {
        match merged.last_mut() {
            Some(prev) if item.stop - prev.stop <= 1.0 => {
                if item.screen < prev.screen {
                    prev.screen = item.screen;
                }
            }
            _ => merged.push(item),
        }
    }
    merged
}
