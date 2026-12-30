//! Simple flow layout: no constraint solver. Rows and columns with spacing, fixed/fill sizes, insets.

use crate::geom::Rect;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Row,
    Column,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Size {
    Fixed(f32),
    /// Share of the remaining space, by weight.
    Fill(f32),
}

impl Size {
    pub const FILL: Size = Size::Fill(1.0);
}

/// Position on the cross axis (vertical in a row, horizontal in a column).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CrossAlign {
    Start,
    Center,
    End,
}

/// Lengths for `sizes` inside `total`, separated by `spacing`. Fixed first, the rest by weight.
pub fn distribute(total: f32, spacing: f32, sizes: &[Size]) -> Vec<f32> {
    if sizes.is_empty() {
        return Vec::new();
    }
    let gaps = spacing * (sizes.len() - 1) as f32;
    let fixed: f32 = sizes.iter().map(|s| if let Size::Fixed(v) = s { *v } else { 0.0 }).sum();
    let weight: f32 = sizes.iter().map(|s| if let Size::Fill(w) = s { *w } else { 0.0 }).sum();
    let rest = (total - gaps - fixed).max(0.0);
    sizes
        .iter()
        .map(|s| match *s {
            Size::Fixed(v) => v,
            Size::Fill(w) if weight > 0.0 => rest * w / weight,
            Size::Fill(_) => 0.0,
        })
        .collect()
}

/// Splits `rect` along `dir` into one rect per size.
pub fn split(rect: Rect, dir: Dir, spacing: f32, sizes: &[Size]) -> Vec<Rect> {
    let total = if dir == Dir::Row { rect.w } else { rect.h };
    let mut pos = 0.0;
    distribute(total, spacing, sizes)
        .into_iter()
        .map(|len| {
            let r = match dir {
                Dir::Row => Rect::new(rect.x + pos, rect.y, len, rect.h),
                Dir::Column => Rect::new(rect.x, rect.y + pos, rect.w, len),
            };
            pos += len + spacing;
            r
        })
        .collect()
}

/// A flow in progress: hands out rects one after another.
#[derive(Clone, Debug)]
pub(crate) struct Flow {
    pub bounds: Rect,
    pub dir: Dir,
    pub spacing: f32,
    pub align: CrossAlign,
    used: f32,
    count: usize,
}

impl Flow {
    pub fn new(bounds: Rect, dir: Dir, spacing: f32, align: CrossAlign) -> Flow {
        Flow { bounds, dir, spacing, align, used: 0.0, count: 0 }
    }

    fn main_total(&self) -> f32 {
        if self.dir == Dir::Row {
            self.bounds.w
        } else {
            self.bounds.h
        }
    }

    fn next_offset(&self) -> f32 {
        self.used + if self.count > 0 { self.spacing } else { 0.0 }
    }

    /// Unused part of the main axis.
    pub fn remaining(&self) -> Rect {
        let off = self.next_offset().min(self.main_total());
        match self.dir {
            Dir::Row => Rect::new(self.bounds.x + off, self.bounds.y, (self.bounds.w - off).max(0.0), self.bounds.h),
            Dir::Column => Rect::new(self.bounds.x, self.bounds.y + off, self.bounds.w, (self.bounds.h - off).max(0.0)),
        }
    }

    pub fn space(&mut self, len: f32) {
        self.used = self.next_offset() + len;
        self.count += 1;
    }

    /// Next rect of `w` x `h`. A `Fill` on the main axis takes what is left, on the cross axis the full extent.
    pub fn alloc(&mut self, w: Size, h: Size) -> Rect {
        let rem = self.remaining();
        let b = self.bounds;
        let (main, cross, main_avail, cross_total) = match self.dir {
            Dir::Row => (w, h, rem.w, b.h),
            Dir::Column => (h, w, rem.h, b.w),
        };
        let main_len = match main {
            Size::Fixed(v) => v,
            Size::Fill(_) => main_avail,
        };
        let cross_len = match cross {
            Size::Fixed(v) => v,
            Size::Fill(_) => cross_total,
        };
        let cross_off = match self.align {
            CrossAlign::Start => 0.0,
            CrossAlign::Center => (cross_total - cross_len) / 2.0,
            CrossAlign::End => cross_total - cross_len,
        };
        self.used = self.next_offset() + main_len;
        self.count += 1;
        match self.dir {
            Dir::Row => Rect::new(rem.x, b.y + cross_off, main_len, cross_len),
            Dir::Column => Rect::new(b.x + cross_off, rem.y, cross_len, main_len),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Insets;

    #[test]
    fn distribute_fixed_and_fill_with_gaps() {
        let l = distribute(100.0, 10.0, &[Size::Fixed(20.0), Size::FILL, Size::Fill(2.0)]);
        // 100 - 20 gaps - 20 fixed = 60 shared 1:2
        assert_eq!(l, vec![20.0, 20.0, 40.0]);
    }

    #[test]
    fn distribute_never_negative_and_handles_empty() {
        let l = distribute(10.0, 4.0, &[Size::Fixed(30.0), Size::FILL]);
        assert_eq!(l, vec![30.0, 0.0]);
        assert!(distribute(10.0, 4.0, &[]).is_empty());
    }

    #[test]
    fn split_places_rects_end_to_end() {
        let r = split(Rect::new(10.0, 5.0, 100.0, 20.0), Dir::Row, 10.0, &[Size::Fixed(30.0), Size::FILL]);
        assert_eq!(r[0], Rect::new(10.0, 5.0, 30.0, 20.0));
        assert_eq!(r[1], Rect::new(50.0, 5.0, 60.0, 20.0));
        let c = split(Rect::new(0.0, 0.0, 50.0, 100.0), Dir::Column, 0.0, &[Size::FILL, Size::FILL]);
        assert_eq!(c[1], Rect::new(0.0, 50.0, 50.0, 50.0));
    }

    #[test]
    fn column_flow_stacks_with_spacing_and_fill_takes_rest() {
        let mut f = Flow::new(Rect::new(0.0, 0.0, 200.0, 100.0), Dir::Column, 8.0, CrossAlign::Start);
        let a = f.alloc(Size::FILL, Size::Fixed(30.0));
        let b = f.alloc(Size::Fixed(50.0), Size::Fixed(20.0));
        let c = f.alloc(Size::FILL, Size::FILL);
        assert_eq!(a, Rect::new(0.0, 0.0, 200.0, 30.0));
        assert_eq!(b, Rect::new(0.0, 38.0, 50.0, 20.0));
        assert_eq!(c, Rect::new(0.0, 66.0, 200.0, 34.0));
        assert_eq!(f.remaining().h, 0.0);
    }

    #[test]
    fn row_flow_centres_on_cross_axis() {
        let mut f = Flow::new(Rect::new(0.0, 0.0, 100.0, 40.0), Dir::Row, 4.0, CrossAlign::Center);
        let a = f.alloc(Size::Fixed(10.0), Size::Fixed(20.0));
        let b = f.alloc(Size::Fixed(10.0), Size::Fixed(40.0));
        assert_eq!(a, Rect::new(0.0, 10.0, 10.0, 20.0));
        assert_eq!(b, Rect::new(14.0, 0.0, 10.0, 40.0));
    }

    #[test]
    fn end_align_and_space() {
        let mut f = Flow::new(Rect::new(0.0, 0.0, 100.0, 40.0), Dir::Row, 0.0, CrossAlign::End);
        f.space(30.0);
        let a = f.alloc(Size::Fixed(10.0), Size::Fixed(10.0));
        assert_eq!(a, Rect::new(30.0, 30.0, 10.0, 10.0));
    }

    #[test]
    fn insets_deflate_and_clamp() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0).deflate(Insets::xy(10.0, 5.0));
        assert_eq!(r, Rect::new(10.0, 5.0, 80.0, 40.0));
        assert_eq!(Rect::new(0.0, 0.0, 4.0, 4.0).deflate(Insets::all(10.0)).w, 0.0);
    }

    #[test]
    fn rect_contains_is_half_open_and_intersect_is_empty_when_disjoint() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(r.contains(crate::geom::Point::new(0.0, 0.0)));
        assert!(!r.contains(crate::geom::Point::new(10.0, 5.0)));
        assert!(r.intersect(&Rect::new(20.0, 20.0, 5.0, 5.0)).is_empty());
        assert_eq!(r.intersect(&Rect::new(5.0, 5.0, 10.0, 10.0)), Rect::new(5.0, 5.0, 5.0, 5.0));
    }
}
