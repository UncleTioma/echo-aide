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
    fn serif_text(&mut self, text: &str, rect: Rect, size: f32, weight: u16, color: Color) {
        self.record.serif_text(text, rect, size, weight, color);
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
    fn path(&mut self, d: &'static str, rect: Rect, color: Color) {
        self.record.path(d, rect, color);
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
    fn measure_serif(&mut self, text: &str, width: f32, size: f32, weight: u16) -> Point {
        crate::shell::canvas::measure_serif(self.dwrite, text, width, size, weight)
            .unwrap_or_else(|_| self.record.measure_serif(text, width, size, weight))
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
            | DrawOp::Serif { rect, .. }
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
    fn live_paths_survive_record_cull_damage_and_composition_surface_replay() {
        use crate::shell::{
            canvas::{replay, PainterCanvas},
            damage::{Drawn, Repaint},
        };
        let gfx = echo_gfx::Gfx::new().unwrap();
        let mut widths = Widths::new();
        let mut live = MeasureCanvas { record: RecordingCanvas::new(), dwrite: gfx.dwrite(), widths: &mut widths };
        let r = Rect::new(10.0, 10.0, 80.0, 60.0);
        let color = Color::rgba(1.0, 0.5, 0.2, 1.0);
        let draw = |canvas: &mut dyn Canvas| {
            canvas.push_clip(Rect::new(0.0, 0.0, 120.0, 100.0), 12.0);
            canvas.path("M0 24 L12 0 L24 24 Z", r, color);
            canvas.pop_clip();
        };
        draw(&mut live);
        let ops = visible_ops(live.record.ops);
        assert!(ops.iter().any(|op| matches!(op, DrawOp::Path { .. })), "the live recorder must forward filled paths");
        let mut expected = RecordingCanvas::new();
        draw(&mut expected);
        assert_eq!(ops, expected.ops);
        let mut surface = echo_gfx::Surface::new(&gfx, 120.0, 100.0, 1.5).unwrap();
        let mut drawn = Drawn::default();
        assert_eq!(
            drawn.paint(&gfx, &mut surface, (120.0, 100.0), ops.clone(), &HashMap::new(), true).unwrap(),
            Repaint::Full
        );
        let mut changed = ops.clone();
        if let DrawOp::Path { color, .. } = &mut changed[1] {
            color.g = 0.8;
        }
        assert!(matches!(
            drawn.paint(&gfx, &mut surface, (120.0, 100.0), changed, &HashMap::new(), false).unwrap(),
            Repaint::Partial(_)
        ));
        let actual = echo_gfx::render_raster(120.0, 100.0, 1.5, None, |p| {
            let mut canvas = PainterCanvas::new(p);
            replay(&ops, &mut canvas);
            canvas.error.map_or(Ok(()), Err)
        })
        .unwrap();
        let expected = echo_gfx::render_raster(120.0, 100.0, 1.5, None, |p| {
            let mut canvas = PainterCanvas::new(p);
            draw(&mut canvas);
            canvas.error.map_or(Ok(()), Err)
        })
        .unwrap();
        assert_eq!(actual.pbgra, expected.pbgra);
        assert!(actual.pbgra.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0));
    }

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
