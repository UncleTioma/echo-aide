//! A recording canvas with real text measurement, for the live window.

use crate::shell::canvas::text_style;
use echo_gfx::windows::Win32::Graphics::DirectWrite::IDWriteFactory;
use echo_ui::{Canvas, Color, DrawOp, Point, RecordingCanvas, Rect, Shadow, TextAlign, TextOpts, TextStyle};
use std::collections::HashMap;

/// Measured sizes by text, size, weight and font.
pub type Widths = HashMap<(String, u32, u16, bool), Point>;

/// Records draw calls like `RecordingCanvas`, but measures text with DirectWrite so wrapping and
/// carets match what gets drawn. Widths repeat a lot while an answer streams, so they are cached.
pub struct MeasureCanvas<'a> {
    pub record: RecordingCanvas,
    pub dwrite: &'a IDWriteFactory,
    pub widths: &'a mut Widths,
}

impl Canvas for MeasureCanvas<'_> {
    fn fill_rrect(&mut self, rect: Rect, radius: f32, color: Color) {
        self.record.fill_rrect(rect, radius, color);
    }
    fn stroke_rrect(&mut self, rect: Rect, radius: f32, width: f32, color: Color) {
        self.record.stroke_rrect(rect, radius, width, color);
    }
    fn text(&mut self, text: &str, rect: Rect, style: &TextStyle, color: Color, opts: TextOpts) {
        self.record.text(text, rect, style, color, opts);
    }
    fn glyph(&mut self, glyph: char, rect: Rect, size: f32, color: Color) {
        self.record.glyph(glyph, rect, size, color);
    }
    fn image(&mut self, id: echo_ui::ImageId, rect: Rect) {
        self.record.image(id, rect);
    }
    fn line(&mut self, a: Point, b: Point, width: f32, color: Color) {
        self.record.line(a, b, width, color);
    }
    fn arc(&mut self, center: Point, radius: f32, start: f32, sweep: f32, width: f32, color: Color) {
        self.record.arc(center, radius, start, sweep, width, color);
    }
    fn push_clip(&mut self, rect: Rect, radius: f32) {
        self.record.push_clip(rect, radius);
    }
    fn pop_clip(&mut self) {
        self.record.pop_clip();
    }
    fn push_opacity(&mut self, opacity: f32) {
        self.record.push_opacity(opacity);
    }
    fn pop_opacity(&mut self) {
        self.record.pop_opacity();
    }
    fn shadow(&mut self, rect: Rect, radius: f32, shadow: &Shadow) {
        self.record.shadow(rect, radius, shadow);
    }
    fn blur_behind(&mut self, rect: Rect, sigma: f32) {
        self.record.blur_behind(rect, sigma);
    }
    fn math_text(&mut self, text: &str, origin: Point, size: f32, y_scale: f32, color: Color) {
        self.record.math_text(text, origin, size, y_scale, color);
    }
    fn measure_math(&mut self, text: &str, size: f32) -> echo_ui::MathMetrics {
        match echo_gfx::measure_math(self.dwrite, text, size) {
            Ok(m) => echo_ui::MathMetrics { width: m.width, ascent: m.ascent, descent: m.descent },
            Err(_) => self.record.measure_math(text, size),
        }
    }
    fn measure_text(&mut self, text: &str, style: &TextStyle) -> Point {
        let key = (text.to_owned(), style.size.to_bits(), style.weight, style.mono);
        if let Some(size) = self.widths.get(&key) {
            return *size;
        }
        let size = if text.is_empty() {
            self.record.measure_text(text, style)
        } else {
            echo_gfx::measure_text(self.dwrite, text, &text_style(style, TextAlign::Start), None)
                .map_or_else(|_| self.record.measure_text(text, style), |m| Point::new(m.width, m.height))
        };
        if self.widths.len() >= 4096 {
            self.widths.clear();
        }
        self.widths.insert(key, size);
        size
    }
}

/// Drops what lies outside its clip. A long answer records all of its lines; rasterising the
/// ones off screen costs CPU on every streamed update.
pub fn visible_ops(mut ops: Vec<DrawOp>) -> Vec<DrawOp> {
    let mut clips: Vec<Rect> = Vec::new();
    ops.retain(|op| {
        let rect = match op {
            DrawOp::PushClip { rect, .. } => {
                clips.push(*rect);
                return true;
            }
            DrawOp::PopClip => {
                clips.pop();
                return true;
            }
            DrawOp::FillRRect { rect, .. }
            | DrawOp::StrokeRRect { rect, .. }
            | DrawOp::Text { rect, .. }
            | DrawOp::Glyph { rect, .. } => *rect,
            _ => return true,
        };
        // One px of slack for strokes and glyph overhang.
        clips.iter().all(|c| {
            rect.bottom() >= c.y - 1.0
                && rect.y <= c.bottom() + 1.0
                && rect.right() >= c.x - 1.0
                && rect.x <= c.right() + 1.0
        })
    });
    ops
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn culling_keeps_clips_balanced_and_visible_ops() {
        let mut c = RecordingCanvas::new();
        let color = Color::rgba(0.0, 0.0, 0.0, 1.0);
        c.push_clip(Rect::new(0.0, 0.0, 100.0, 100.0), 0.0);
        c.fill_rrect(Rect::new(0.0, 50.0, 10.0, 10.0), 0.0, color);
        c.fill_rrect(Rect::new(0.0, 500.0, 10.0, 10.0), 0.0, color);
        c.pop_clip();
        c.fill_rrect(Rect::new(0.0, 500.0, 10.0, 10.0), 0.0, color);
        assert_eq!(visible_ops(c.ops).len(), 4);
    }

    #[test]
    fn measure_canvas_measures_trailing_whitespace_empty_height_and_style_keys() {
        let gfx = echo_gfx::Gfx::new().expect("gfx");
        let mut widths = Widths::new();
        let mut canvas = MeasureCanvas { record: RecordingCanvas::new(), dwrite: gfx.dwrite(), widths: &mut widths };
        let base = TextStyle::new(14.0, 400);
        assert!(canvas.measure_text("", &base).y > 0.0);
        let plain = canvas.measure_text("hello", &base).x;
        let spaced = canvas.measure_text("hello ", &base).x;
        assert!(spaced > plain);
        let bigger = canvas.measure_text("hello", &TextStyle::new(18.0, 400)).x;
        let bold = canvas.measure_text("hello", &TextStyle::new(14.0, 700)).x;
        let mono = canvas.measure_text("hello", &TextStyle { size: 14.0, weight: 400, mono: true }).x;
        assert!(bigger > plain);
        assert_ne!(mono, plain);
        assert!(bold >= plain);
    }
}
