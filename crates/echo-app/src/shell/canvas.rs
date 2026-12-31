//! `echo_ui::Canvas` over `echo_gfx::Painter`, plus the replay of a recorded draw list.
//! Views paint into a `RecordingCanvas`; the list is kept by the surface so it can be
//! drawn again after a device loss, and compared to skip repaints that change nothing.

use echo_gfx::windows::core::Error;
use echo_gfx::{Painter, TextStyle as GfxText};
use echo_ui::{Canvas, Color, DrawOp, ImageId, MathMetrics, Point, Rect, TextAlign, TextOpts, TextStyle};

const TEXT_FONT: &str = "Segoe UI Variable";

pub struct PainterCanvas<'a, 'p> {
    painter: &'a Painter<'p>,
    opacity: Vec<f32>,
    images: Option<&'a std::collections::HashMap<ImageId, echo_gfx::Image>>,
    /// First failure; the `Canvas` methods cannot return it.
    pub error: Option<Error>,
}

impl<'a, 'p> PainterCanvas<'a, 'p> {
    pub fn new(painter: &'a Painter<'p>) -> Self {
        PainterCanvas { painter, opacity: Vec::new(), images: None, error: None }
    }

    fn color(&self, c: Color) -> echo_gfx::Color {
        let k: f32 = self.opacity.iter().product();
        echo_gfx::Color::rgba(c.r, c.g, c.b, c.a * k)
    }

    fn keep(&mut self, r: echo_gfx::windows::core::Result<()>) {
        if let Err(e) = r {
            self.error.get_or_insert(e);
        }
    }

    pub fn with_images(mut self, images: &'a std::collections::HashMap<ImageId, echo_gfx::Image>) -> Self {
        self.images = Some(images);
        self
    }
}

pub fn text_style(style: &TextStyle, align: TextAlign) -> GfxText {
    GfxText {
        family: if style.mono { "Cascadia Mono" } else { TEXT_FONT },
        size: style.size,
        weight: style.weight,
        align: match align {
            TextAlign::Start => echo_gfx::Align::Left,
            TextAlign::Center => echo_gfx::Align::Center,
            TextAlign::End => echo_gfx::Align::Right,
        },
        ..GfxText::default()
    }
}

fn rect(r: Rect) -> echo_gfx::Rect {
    echo_gfx::Rect::new(r.x, r.y, r.w, r.h)
}

impl Canvas for PainterCanvas<'_, '_> {
    fn fill_rrect(&mut self, r: Rect, radius: f32, color: Color) {
        let result = self.painter.fill_rounded_rect(rect(r), radius, self.color(color));
        self.keep(result);
    }
    fn stroke_rrect(&mut self, r: Rect, radius: f32, width: f32, color: Color) {
        let result = self.painter.stroke_rounded_rect(rect(r), radius, width, self.color(color));
        self.keep(result);
    }
    fn text(&mut self, text: &str, r: Rect, style: &TextStyle, color: Color, opts: TextOpts) {
        let gfx = text_style(style, opts.align);
        let mut dest = rect(r);
        if !opts.ellipsis {
            match self.painter.measure_text(text, &gfx, None) {
                Ok(m) => {
                    let width = m.width.max(r.w) + 1.0;
                    dest.x -= match opts.align {
                        TextAlign::Start => 0.0,
                        TextAlign::Center => (width - r.w) / 2.0,
                        TextAlign::End => width - r.w,
                    };
                    dest.w = width;
                }
                Err(e) => {
                    self.error.get_or_insert(e);
                }
            }
        }
        self.painter.push_clip(rect(r));
        let result = self.painter.draw_text(text, dest, &gfx, self.color(color));
        self.painter.pop_clip();
        self.keep(result);
    }
    fn serif_text(&mut self, text: &str, r: Rect, size: f32, weight: u16, color: Color) {
        let style = GfxText {
            family: "Georgia",
            size,
            weight,
            max_lines: if r.h > size * 2.0 { 2 } else { 1 },
            valign: echo_gfx::VAlign::Top,
            ..GfxText::default()
        };
        let result = self.painter.draw_text(text, rect(r), &style, self.color(color));
        self.keep(result);
    }
    fn glyph(&mut self, glyph: char, r: Rect, size: f32, color: Color) {
        let result = self.painter.draw_icon(glyph, rect(r), size, self.color(color));
        self.keep(result);
    }
    fn image(&mut self, id: ImageId, r: Rect) {
        if let Some(image) = self.images.and_then(|images| images.get(&id)) {
            let result = self.painter.draw_image(image, rect(r), self.opacity.iter().product());
            self.keep(result);
        }
    }
    fn line(&mut self, a: Point, b: Point, width: f32, color: Color) {
        let result = self.painter.draw_line((a.x, a.y), (b.x, b.y), width, self.color(color), true);
        self.keep(result);
    }
    fn arc(&mut self, center: Point, radius: f32, start: f32, sweep: f32, width: f32, color: Color) {
        let result =
            self.painter.stroke_arc((center.x, center.y), radius, start + 90.0, sweep, width, self.color(color), true);
        self.keep(result);
    }
    fn path(&mut self, d: &'static str, r: Rect, color: Color) {
        let result = self.painter.fill_svg_path(d, 24.0, rect(r), self.color(color));
        self.keep(result);
    }
    fn push_clip(&mut self, r: Rect, radius: f32) {
        let result = self.painter.push_rounded_clip(rect(r), radius);
        if result.is_err() {
            // Keep the stack balanced even when allocation of a rounded mask fails.
            self.painter.push_clip(rect(r));
        }
        self.keep(result);
    }
    fn pop_clip(&mut self) {
        self.painter.pop_clip();
    }
    fn shadow(&mut self, r: Rect, radius: f32, shadow: &echo_ui::Shadow) {
        // A bounded soft silhouette for raster surfaces; compositor glass owns its own shadow.
        for step in (1..=12).rev() {
            let spread = shadow.blur.max(0.0) * step as f32 / 24.0;
            let color = Color { a: shadow.color.a / 12.0, ..shadow.color };
            self.fill_rrect(
                Rect::new(r.x - spread, r.y + shadow.dy - spread, r.w + 2.0 * spread, r.h + 2.0 * spread),
                radius + spread,
                color,
            );
        }
    }

    fn blur_behind(&mut self, r: Rect, sigma: f32) {
        // Cosmetic: the dim layer above still covers the chat when the surface cannot be read.
        let _ = self.painter.blur_behind(rect(r), sigma);
    }

    fn push_opacity(&mut self, opacity: f32) {
        // Canvas opacity multiplies each primitive's alpha, including images.
        self.opacity.push(opacity);
    }
    fn pop_opacity(&mut self) {
        self.opacity.pop();
    }
    fn math_text(&mut self, text: &str, origin: Point, size: f32, y_scale: f32, color: Color) {
        let result = self.painter.draw_math(text, origin.x, origin.y, size, y_scale, self.color(color));
        self.keep(result);
    }
    fn measure_math(&mut self, text: &str, size: f32) -> MathMetrics {
        match echo_gfx::measure_math(self.painter.dwrite(), text, size) {
            Ok(m) => MathMetrics { width: m.width, ascent: m.ascent, descent: m.descent },
            Err(e) => {
                self.error.get_or_insert(e);
                MathMetrics::default()
            }
        }
    }
    fn measure_serif(&mut self, text: &str, width: f32, size: f32, weight: u16) -> Point {
        match measure_serif(self.painter.dwrite(), text, width, size, weight) {
            Ok(m) => m,
            Err(e) => {
                self.error.get_or_insert(e);
                Point::default()
            }
        }
    }
    fn measure_text(&mut self, text: &str, style: &TextStyle) -> Point {
        match echo_gfx::measure_text(self.painter.dwrite(), text, &text_style(style, TextAlign::Start), None) {
            Ok(m) => Point::new(m.width, m.height),
            Err(e) => {
                self.error.get_or_insert(e);
                Point::new(0.0, 0.0)
            }
        }
    }
}

/// Records ops like `RecordingCanvas`, but measures text with DirectWrite, so wrapping and
/// carets match what is painted later.
pub struct MeasuredCanvas<'a> {
    pub rec: echo_ui::RecordingCanvas,
    gfx: &'a echo_gfx::Gfx,
}

impl<'a> MeasuredCanvas<'a> {
    pub fn new(gfx: &'a echo_gfx::Gfx) -> Self {
        Self { rec: echo_ui::RecordingCanvas::new(), gfx }
    }
}

impl Canvas for MeasuredCanvas<'_> {
    fn serif_text(&mut self, text: &str, r: Rect, size: f32, weight: u16, color: Color) {
        self.rec.serif_text(text, r, size, weight, color);
    }
    fn fill_rrect(&mut self, r: Rect, radius: f32, color: Color) {
        self.rec.fill_rrect(r, radius, color);
    }
    fn stroke_rrect(&mut self, r: Rect, radius: f32, width: f32, color: Color) {
        self.rec.stroke_rrect(r, radius, width, color);
    }
    fn text(&mut self, text: &str, r: Rect, style: &TextStyle, color: Color, opts: TextOpts) {
        self.rec.text(text, r, style, color, opts);
    }
    fn glyph(&mut self, glyph: char, r: Rect, size: f32, color: Color) {
        self.rec.glyph(glyph, r, size, color);
    }
    fn image(&mut self, id: ImageId, r: Rect) {
        self.rec.image(id, r);
    }
    fn line(&mut self, a: Point, b: Point, width: f32, color: Color) {
        self.rec.line(a, b, width, color);
    }
    fn arc(&mut self, center: Point, radius: f32, start: f32, sweep: f32, width: f32, color: Color) {
        self.rec.arc(center, radius, start, sweep, width, color);
    }
    fn path(&mut self, d: &'static str, r: Rect, color: Color) {
        self.rec.path(d, r, color);
    }
    fn push_clip(&mut self, r: Rect, radius: f32) {
        self.rec.push_clip(r, radius);
    }
    fn pop_clip(&mut self) {
        self.rec.pop_clip();
    }
    fn shadow(&mut self, r: Rect, radius: f32, shadow: &echo_ui::Shadow) {
        self.rec.shadow(r, radius, shadow);
    }
    fn blur_behind(&mut self, r: Rect, sigma: f32) {
        self.rec.blur_behind(r, sigma);
    }
    fn push_opacity(&mut self, opacity: f32) {
        self.rec.push_opacity(opacity);
    }
    fn pop_opacity(&mut self) {
        self.rec.pop_opacity();
    }
    fn math_text(&mut self, text: &str, origin: Point, size: f32, y_scale: f32, color: Color) {
        self.rec.math_text(text, origin, size, y_scale, color);
    }
    fn measure_math(&mut self, text: &str, size: f32) -> MathMetrics {
        match self.gfx.measure_math(text, size) {
            Ok(m) => MathMetrics { width: m.width, ascent: m.ascent, descent: m.descent },
            Err(_) => self.rec.measure_math(text, size),
        }
    }
    fn measure_serif(&mut self, text: &str, width: f32, size: f32, weight: u16) -> Point {
        match measure_serif(self.gfx.dwrite(), text, width, size, weight) {
            Ok(m) => m,
            Err(_) => self.rec.measure_serif(text, width, size, weight),
        }
    }
    fn measure_text(&mut self, text: &str, style: &TextStyle) -> Point {
        match self.gfx.measure_text(text, &text_style(style, TextAlign::Start)) {
            Ok(m) if !text.is_empty() => Point::new(m.width, m.height),
            // Empty text still has a line height.
            _ => self.rec.measure_text(text, style),
        }
    }
}

pub fn replay(ops: &[DrawOp], to: &mut dyn Canvas) {
    for op in ops {
        match op {
            DrawOp::FillRRect { rect, radius, color } => to.fill_rrect(*rect, *radius, *color),
            DrawOp::StrokeRRect { rect, radius, width, color } => to.stroke_rrect(*rect, *radius, *width, *color),
            DrawOp::Text { text, rect, style, color, opts } => to.text(text, *rect, style, *color, *opts),
            DrawOp::Serif { text, rect, size, weight, color } => to.serif_text(text, *rect, *size, *weight, *color),
            DrawOp::Glyph { glyph, rect, size, color } => to.glyph(*glyph, *rect, *size, *color),
            DrawOp::Image { id, rect } => to.image(*id, *rect),
            DrawOp::Line { a, b, width, color } => to.line(*a, *b, *width, *color),
            DrawOp::Arc { center, radius, start, sweep, width, color } => {
                to.arc(*center, *radius, *start, *sweep, *width, *color)
            }
            DrawOp::Path { d, rect, color } => to.path(d, *rect, *color),
            DrawOp::PushClip { rect, radius } => to.push_clip(*rect, *radius),
            DrawOp::PopClip => to.pop_clip(),
            DrawOp::PushOpacity(o) => to.push_opacity(*o),
            DrawOp::PopOpacity => to.pop_opacity(),
            DrawOp::Blur { rect, sigma } => to.blur_behind(*rect, *sigma),
            DrawOp::Math { text, origin, size, y_scale, color } => to.math_text(text, *origin, *size, *y_scale, *color),
            DrawOp::Shadow { rect, radius, dy, blur, color } => {
                to.shadow(*rect, *radius, &echo_ui::Shadow { dy: *dy, blur: *blur, color: *color })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::RecordingCanvas;

    #[test]
    fn serif_measurement_tracks_wrapping_and_caps_headlines_at_two_lines() {
        let gfx = echo_gfx::Gfx::new().expect("gfx");
        let mut canvas = MeasuredCanvas::new(&gfx);
        let short = canvas.measure_serif("Short", 180.0, 17.0, 700);
        let wrapped = canvas.measure_serif("A new observatory opens its doors", 180.0, 17.0, 700);
        let long = canvas.measure_serif(&"A long headline ".repeat(20), 180.0, 17.0, 700);
        assert!(short.y > 0.0);
        assert!((wrapped.y - short.y * 2.0).abs() < 0.1);
        assert!((long.y - wrapped.y).abs() < 0.1);
    }

    #[test]
    fn replay_keeps_every_op_in_order() {
        let mut a = RecordingCanvas::new();
        let r = Rect::new(1.0, 2.0, 30.0, 10.0);
        let c = Color::rgba(1.0, 0.0, 0.0, 0.5);
        a.push_opacity(0.5);
        a.fill_rrect(r, 4.0, c);
        a.text("x", r, &TextStyle::new(14.0, 400), c, TextOpts::default());
        a.path("M0 0L24 0L12 24Z", r, c);
        a.serif_text("headline", r, 14.0, 700, c);
        a.glyph('\u{E767}', r, 16.0, c);
        a.pop_opacity();
        let mut b = RecordingCanvas::new();
        replay(&a.ops, &mut b);
        assert_eq!(a.ops, b.ops);
    }
}

#[cfg(test)]
mod raster_tests {
    use super::*;
    use echo_ui::RecordingCanvas;
    #[test]
    fn adapter_matches_painter_for_text_images_clips_lines_and_arc_angles() {
        let image =
            echo_gfx::Image::from_pbgra(2, 2, vec![0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255]);
        let images = std::collections::HashMap::from([(ImageId(7), image.clone())]);
        let c = Color::rgba(0.8, 0.4, 0.2, 1.0);
        let gfx = echo_gfx::Color::rgba(c.r, c.g, c.b, c.a);
        let style = TextStyle { size: 14.0, weight: 700, mono: true };
        let opts = TextOpts { align: TextAlign::End, ellipsis: true };
        let actual = echo_gfx::render_raster(180.0, 100.0, 1.0, None, |p| {
            let expected = p.measure_text("Measured", &text_style(&style, TextAlign::Start), None)?;
            let mut canvas = PainterCanvas::new(p).with_images(&images);
            let measured = canvas.measure_text("Measured", &style);
            assert_eq!(measured, Point::new(expected.width, expected.height));
            canvas.push_clip(Rect::new(3.0, 3.0, 170.0, 90.0), 5.0);
            canvas.text("A long trimmed label", Rect::new(5.0, 5.0, 100.0, 24.0), &style, c, opts);
            canvas.line(Point::new(10.0, 40.0), Point::new(60.0, 50.0), 2.0, c);
            canvas.arc(Point::new(90.0, 65.0), 15.0, 0.0, 120.0, 3.0, c);
            canvas.image(ImageId(7), Rect::new(120.0, 40.0, 30.0, 30.0));
            canvas.pop_clip();
            canvas.error.map_or(Ok(()), Err)
        })
        .unwrap();
        let expected = echo_gfx::render_raster(180.0, 100.0, 1.0, None, |p| {
            p.push_rounded_clip(echo_gfx::Rect::new(3.0, 3.0, 170.0, 90.0), 5.0)?;
            p.draw_text(
                "A long trimmed label",
                echo_gfx::Rect::new(5.0, 5.0, 100.0, 24.0),
                &text_style(&style, TextAlign::End),
                gfx,
            )?;
            p.draw_line((10.0, 40.0), (60.0, 50.0), 2.0, gfx, true)?;
            p.stroke_arc((90.0, 65.0), 15.0, 90.0, 120.0, 3.0, gfx, true)?;
            p.draw_image(&image, echo_gfx::Rect::new(120.0, 40.0, 30.0, 30.0), 1.0)?;
            p.pop_clip();
            Ok(())
        })
        .unwrap();
        assert_eq!(actual.pbgra, expected.pbgra);
    }

    #[test]
    fn measured_canvas_counts_trailing_spaces_and_keeps_empty_height() {
        let gfx = echo_gfx::Gfx::new().expect("gfx");
        let mut canvas = MeasuredCanvas::new(&gfx);
        let style = TextStyle::new(14.0, 400);
        assert!(canvas.measure_text("", &style).y > 0.0);
        assert!(canvas.measure_text("hello ", &style).x > canvas.measure_text("hello", &style).x);
    }

    #[test]
    fn measured_canvas_forwards_every_recorded_op() {
        let gfx = echo_gfx::Gfx::new().expect("gfx");
        let r = Rect::new(1.0, 2.0, 30.0, 10.0);
        let c = Color::rgba(1.0, 0.0, 0.0, 0.5);
        let shadow = echo_ui::Shadow { dy: 2.0, blur: 6.0, color: c };
        let draw = |canvas: &mut dyn Canvas| {
            canvas.fill_rrect(r, 4.0, c);
            canvas.stroke_rrect(r, 4.0, 1.0, c);
            canvas.text("x", r, &TextStyle::new(14.0, 400), c, TextOpts::default());
            canvas.glyph('\u{E767}', r, 16.0, c);
            canvas.image(ImageId(3), r);
            canvas.line(Point::new(0.0, 0.0), Point::new(5.0, 5.0), 1.0, c);
            canvas.arc(Point::new(5.0, 5.0), 4.0, 0.0, 90.0, 1.0, c);
            canvas.path("M0 0L1 1", r, c);
            canvas.serif_text("headline", r, 14.0, 700, c);
            canvas.push_clip(r, 2.0);
            canvas.push_opacity(0.5);
            canvas.shadow(r, 4.0, &shadow);
            canvas.blur_behind(r, 8.0);
            canvas.math_text("x", Point::new(1.0, 2.0), 14.0, 1.0, c);
            canvas.pop_opacity();
            canvas.pop_clip();
        };
        let mut expected = RecordingCanvas::new();
        draw(&mut expected);
        let mut actual = MeasuredCanvas::new(&gfx);
        draw(&mut actual);
        assert_eq!(actual.rec.ops, expected.ops);
    }
}

/// Measure the same font and wrapping used by serif drawing, capped at two lines.
pub fn measure_serif(
    dwrite: &echo_gfx::windows::Win32::Graphics::DirectWrite::IDWriteFactory,
    text: &str,
    width: f32,
    size: f32,
    weight: u16,
) -> echo_gfx::windows::core::Result<Point> {
    let style =
        GfxText { family: "Georgia", size, weight, max_lines: 0, valign: echo_gfx::VAlign::Top, ..GfxText::default() };
    let m = echo_gfx::measure_text(dwrite, text, &style, Some(width))?;
    Ok(Point::new(m.width, m.height / m.lines.max(1) as f32 * m.lines.min(2) as f32))
}
