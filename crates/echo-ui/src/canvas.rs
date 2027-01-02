//! The minimal drawing interface views need. `echo-gfx`'s painter implements it; `RecordingCanvas` records ops
//! for tests and golden draw-list comparisons.

use crate::geom::{Color, Point, Rect};
use crate::theme::Shadow;
use std::fmt::Write as _;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub mono: bool,
}

impl TextStyle {
    pub const fn new(size: f32, weight: u16) -> TextStyle {
        TextStyle { size, weight, mono: false }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextOpts {
    pub align: TextAlign,
    pub ellipsis: bool,
}

impl Default for TextOpts {
    fn default() -> Self {
        TextOpts { align: TextAlign::Start, ellipsis: true }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ImageId(pub u32);

/// Width and ink extents of a math run around its baseline.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct MathMetrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

pub trait Canvas {
    fn fill_rrect(&mut self, rect: Rect, radius: f32, color: Color);
    fn stroke_rrect(&mut self, rect: Rect, radius: f32, width: f32, color: Color);
    /// Single line of text, vertically centred in `rect`.
    fn text(&mut self, text: &str, rect: Rect, style: &TextStyle, color: Color, opts: TextOpts);
    /// Serif text, wrapped within its box (headlines and captions).
    fn serif_text(&mut self, text: &str, rect: Rect, size: f32, weight: u16, color: Color) {
        self.text(text, rect, &TextStyle::new(size, weight), color, TextOpts::default());
    }
    /// Natural height of a serif headline, wrapped to at most two lines.
    fn measure_serif(&mut self, text: &str, width: f32, size: f32, weight: u16) -> Point {
        let measured = self.measure_text(text, &TextStyle::new(size, weight));
        let lines = (measured.x / width.max(1.0)).ceil().clamp(1.0, 2.0);
        Point::new(measured.x.min(width), measured.y * lines)
    }
    /// One icon-font glyph centred in `rect`.
    fn glyph(&mut self, glyph: char, rect: Rect, size: f32, color: Color);
    fn image(&mut self, id: ImageId, rect: Rect);
    fn line(&mut self, a: Point, b: Point, width: f32, color: Color);
    /// Arc stroke; `sweep_deg == 360` is a ring. Angles in degrees, 0 = 3 o'clock, clockwise.
    fn arc(&mut self, center: Point, radius: f32, start_deg: f32, sweep_deg: f32, width: f32, color: Color);
    /// Single-colour icon: SVG path data from a 24x24 view box, filled into `rect`.
    fn path(&mut self, _d: &'static str, _rect: Rect, _color: Color) {}
    fn push_clip(&mut self, rect: Rect, radius: f32);
    fn pop_clip(&mut self);
    /// Multiplies the alpha of everything drawn until the matching pop.
    fn push_opacity(&mut self, opacity: f32);
    fn pop_opacity(&mut self);
    /// Drop shadow of a rounded rect, drawn before the surface. A canvas whose compositor owns shadows skips it.
    fn shadow(&mut self, _rect: Rect, _radius: f32, _shadow: &Shadow) {}
    /// Blurs what is already drawn inside `rect`; `sigma` in DIPs. A canvas that cannot keeps it sharp.
    fn blur_behind(&mut self, _rect: Rect, _sigma: f32) {}
    /// Width and height of a single line.
    fn measure_text(&mut self, text: &str, style: &TextStyle) -> Point;
    /// One run in the math font, its baseline starting at `origin`, stretched about it by `y_scale`.
    fn math_text(&mut self, text: &str, origin: Point, size: f32, y_scale: f32, color: Color);
    fn measure_math(&mut self, text: &str, size: f32) -> MathMetrics;
}

#[derive(Clone, PartialEq, Debug)]
pub enum DrawOp {
    FillRRect { rect: Rect, radius: f32, color: Color },
    StrokeRRect { rect: Rect, radius: f32, width: f32, color: Color },
    Text { text: String, rect: Rect, style: TextStyle, color: Color, opts: TextOpts },
    Serif { text: String, rect: Rect, size: f32, weight: u16, color: Color },
    Glyph { glyph: char, rect: Rect, size: f32, color: Color },
    Image { id: ImageId, rect: Rect },
    Line { a: Point, b: Point, width: f32, color: Color },
    Arc { center: Point, radius: f32, start: f32, sweep: f32, width: f32, color: Color },
    Path { d: &'static str, rect: Rect, color: Color },
    PushClip { rect: Rect, radius: f32 },
    PopClip,
    PushOpacity(f32),
    PopOpacity,
    Shadow { rect: Rect, radius: f32, dy: f32, blur: f32, color: Color },
    Blur { rect: Rect, sigma: f32 },
    Math { text: String, origin: Point, size: f32, y_scale: f32, color: Color },
}

#[derive(Default)]
pub struct RecordingCanvas {
    pub ops: Vec<DrawOp>,
}

impl RecordingCanvas {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stable text form, one op per line, nested ops indented: the golden-file format.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let mut depth = 0usize;
        for op in &self.ops {
            if matches!(op, DrawOp::PopClip | DrawOp::PopOpacity) {
                depth = depth.saturating_sub(1);
            }
            for _ in 0..depth {
                s.push_str("  ");
            }
            let _ = writeln!(s, "{}", fmt_op(op));
            if matches!(op, DrawOp::PushClip { .. } | DrawOp::PushOpacity(_)) {
                depth += 1;
            }
        }
        s
    }

    pub fn count(&self, pred: impl Fn(&DrawOp) -> bool) -> usize {
        self.ops.iter().filter(|o| pred(o)).count()
    }
}

fn n(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.to_string()
    }
}

fn r(r: &Rect) -> String {
    format!("[{} {} {} {}]", n(r.x), n(r.y), n(r.w), n(r.h))
}

fn c(c: &Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    let mut s = format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b));
    if c.a < 0.999 {
        let _ = write!(s, "@{}", n(c.a));
    }
    s
}

fn fmt_op(op: &DrawOp) -> String {
    match op {
        DrawOp::FillRRect { rect, radius, color } => format!("fill_rrect {} r={} {}", r(rect), n(*radius), c(color)),
        DrawOp::StrokeRRect { rect, radius, width, color } => {
            format!("stroke_rrect {} r={} w={} {}", r(rect), n(*radius), n(*width), c(color))
        }
        DrawOp::Text { text, rect, style, color, opts } => format!(
            "text {:?} {} size={} weight={}{} {:?}{} {}",
            text,
            r(rect),
            n(style.size),
            style.weight,
            if style.mono { " mono" } else { "" },
            opts.align,
            if opts.ellipsis { " ellipsis" } else { "" },
            c(color)
        ),
        DrawOp::Serif { text, rect, size, weight, color } => {
            format!("serif {text:?} {} size={} weight={weight} {}", r(rect), n(*size), c(color))
        }
        DrawOp::Glyph { glyph, rect, size, color } => {
            format!("glyph U+{:04X} {} size={} {}", *glyph as u32, r(rect), n(*size), c(color))
        }
        DrawOp::Image { id, rect } => format!("image #{} {}", id.0, r(rect)),
        DrawOp::Line { a, b, width, color } => {
            format!("line ({} {}) ({} {}) w={} {}", n(a.x), n(a.y), n(b.x), n(b.y), n(*width), c(color))
        }
        DrawOp::Arc { center, radius, start, sweep, width, color } => format!(
            "arc ({} {}) r={} start={} sweep={} w={} {}",
            n(center.x),
            n(center.y),
            n(*radius),
            n(*start),
            n(*sweep),
            n(*width),
            c(color)
        ),
        DrawOp::PushClip { rect, radius } => format!("clip {} r={}", r(rect), n(*radius)),
        DrawOp::Path { d, rect, color } => format!("path {} len={} {}", r(rect), d.len(), c(color)),
        DrawOp::PopClip => "end_clip".into(),
        DrawOp::PushOpacity(o) => format!("opacity {}", n(*o)),
        DrawOp::PopOpacity => "end_opacity".into(),
        DrawOp::Math { text, origin, size, y_scale, color } => {
            format!("math {text:?} [{} {}] size={} sy={} {}", n(origin.x), n(origin.y), n(*size), n(*y_scale), c(color))
        }
        DrawOp::Shadow { rect, radius, dy, blur, color } => {
            format!("shadow {} r={} dy={} blur={} {}", r(rect), n(*radius), n(*dy), n(*blur), c(color))
        }
        DrawOp::Blur { rect, sigma } => format!("blur {} sigma={}", r(rect), n(*sigma)),
    }
}

impl Canvas for RecordingCanvas {
    fn fill_rrect(&mut self, rect: Rect, radius: f32, color: Color) {
        self.ops.push(DrawOp::FillRRect { rect, radius, color });
    }
    fn stroke_rrect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        self.ops.push(DrawOp::StrokeRRect { rect, radius, width, color });
    }
    fn text(&mut self, text: &str, rect: Rect, style: &TextStyle, color: Color, opts: TextOpts) {
        self.ops.push(DrawOp::Text { text: text.to_string(), rect, style: *style, color, opts });
    }
    fn serif_text(&mut self, text: &str, rect: Rect, size: f32, weight: u16, color: Color) {
        self.ops.push(DrawOp::Serif { text: text.into(), rect, size, weight, color });
    }
    fn glyph(&mut self, glyph: char, rect: Rect, size: f32, color: Color) {
        self.ops.push(DrawOp::Glyph { glyph, rect, size, color });
    }
    fn image(&mut self, id: ImageId, rect: Rect) {
        self.ops.push(DrawOp::Image { id, rect });
    }
    fn line(&mut self, a: Point, b: Point, width: f32, color: Color) {
        self.ops.push(DrawOp::Line { a, b, width, color });
    }
    fn arc(&mut self, center: Point, radius: f32, start: f32, sweep: f32, width: f32, color: Color) {
        self.ops.push(DrawOp::Arc { center, radius, start, sweep, width, color });
    }
    fn path(&mut self, d: &'static str, rect: Rect, color: Color) {
        self.ops.push(DrawOp::Path { d, rect, color });
    }
    fn push_clip(&mut self, rect: Rect, radius: f32) {
        self.ops.push(DrawOp::PushClip { rect, radius });
    }
    fn pop_clip(&mut self) {
        self.ops.push(DrawOp::PopClip);
    }
    fn push_opacity(&mut self, opacity: f32) {
        self.ops.push(DrawOp::PushOpacity(opacity));
    }
    fn pop_opacity(&mut self) {
        self.ops.push(DrawOp::PopOpacity);
    }
    fn shadow(&mut self, rect: Rect, radius: f32, shadow: &Shadow) {
        let &Shadow { dy, blur, color } = shadow;
        self.ops.push(DrawOp::Shadow { rect, radius, dy, blur, color });
    }
    fn blur_behind(&mut self, rect: Rect, sigma: f32) {
        self.ops.push(DrawOp::Blur { rect, sigma });
    }
    /// Deterministic fake metrics: half the font size per char, 1.25 line height.
    fn measure_text(&mut self, text: &str, style: &TextStyle) -> Point {
        Point::new(text.chars().count() as f32 * style.size * 0.5, (style.size * 1.25).ceil())
    }
    fn math_text(&mut self, text: &str, origin: Point, size: f32, y_scale: f32, color: Color) {
        self.ops.push(DrawOp::Math { text: text.to_string(), origin, size, y_scale, color });
    }
    fn measure_math(&mut self, text: &str, size: f32) -> MathMetrics {
        let width = text.chars().count() as f32 * size * 0.5;
        MathMetrics { width, ascent: size * 0.7, descent: size * 0.2 }
    }
}
