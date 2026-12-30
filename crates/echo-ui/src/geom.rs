//! Plain geometry and colour types. Logical (DIP) units everywhere; the host divides pixels by the scale.

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Point {
        Point { x, y }
    }
    pub fn dist(self, o: Point) -> f32 {
        ((self.x - o.x).powi(2) + (self.y - o.y).powi(2)).sqrt()
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Insets {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Insets {
    pub const fn all(v: f32) -> Insets {
        Insets { l: v, t: v, r: v, b: v }
    }
    pub const fn xy(x: f32, y: f32) -> Insets {
        Insets { l: x, t: y, r: x, b: y }
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    /// Half-open: left/top edges are inside, right/bottom are not.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    /// Intersection; an empty rect (zero size) when the two are disjoint.
    pub fn intersect(&self, o: &Rect) -> Rect {
        let l = self.x.max(o.x);
        let t = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        if r <= l || b <= t {
            Rect::new(l, t, 0.0, 0.0)
        } else {
            Rect::new(l, t, r - l, b - t)
        }
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
    pub fn deflate(&self, i: Insets) -> Rect {
        Rect::new(self.x + i.l, self.y + i.t, (self.w - i.l - i.r).max(0.0), (self.h - i.t - i.b).max(0.0))
    }
    pub fn inflate(&self, v: f32) -> Rect {
        Rect::new(self.x - v, self.y - v, self.w + 2.0 * v, self.h + 2.0 * v)
    }
    pub fn translate(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
        Color { r, g, b, a }
    }
    /// `0xRRGGBB` plus alpha.
    pub fn hex(rgb: u32, a: f32) -> Color {
        let c = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
        Color { r: c(16), g: c(8), b: c(0), a }
    }
    pub fn with_alpha(self, a: f32) -> Color {
        Color { a, ..self }
    }
    pub fn mul_alpha(self, k: f32) -> Color {
        Color { a: self.a * k, ..self }
    }
}
