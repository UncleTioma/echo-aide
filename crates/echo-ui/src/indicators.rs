//! Read-only indicators: badge, progress bar, ring, sparkline.

use crate::canvas::{TextAlign, TextOpts};
use crate::geom::{Color, Point, Rect};
use crate::layout::{Dir, Size};
use crate::record::{MotionKind, Role};
use crate::ui::Ui;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Ok,
    Warn,
    Danger,
}

const BADGE_H: f32 = 18.0;
const BAR_H: f32 = 4.0;

impl<A: Clone> Ui<'_, A> {
    fn tone_color(&self, tone: Tone) -> Color {
        let t = self.theme();
        match tone {
            Tone::Neutral => t.text_dim,
            Tone::Accent => t.icon,
            Tone::Ok => t.ok,
            Tone::Warn => t.warn,
            Tone::Danger => t.danger,
        }
    }

    /// Outlined pill, as the web status chips.
    pub fn badge(&mut self, text: &str, tone: Tone) -> Rect {
        let t = self.theme();
        let w = (self.measure(text, &t.font_tiny).x + 16.0).max(BADGE_H);
        let h = match self.flow_dir() {
            Dir::Row => self.alloc(Size::Fixed(w), Size::Fixed(BADGE_H)),
            Dir::Column => self.alloc(Size::FILL, Size::Fixed(BADGE_H)),
        };
        let rect = Rect::new(h.x, h.y, w, BADGE_H);
        let c = self.tone_color(tone);
        let line = if tone == Tone::Neutral { t.line } else { c.mul_alpha(0.35) };
        self.stroke(rect, BADGE_H / 2.0, 1.0, self.tint(line));
        let c = self.tint(c);
        self.draw_text(text, rect, &t.font_tiny, c, TextOpts { align: TextAlign::Center, ellipsis: true });
        let id = self.make_id(text);
        self.a11y_text(id, Role::Text, text, rect);
        rect
    }

    /// `None` = indeterminate, animated by the compositor.
    pub fn progress_bar(&mut self, name: &str, value: Option<f32>) -> Rect {
        let rect = self.alloc(Size::FILL, Size::Fixed(BAR_H));
        let t = self.theme();
        let id = self.make_id(name);
        let v = value.map(|v| v.clamp(0.0, 1.0));
        let text = v.map(|v| format!("{:.0}%", v * 100.0));
        self.a11y_value(id, Role::ProgressBar, name, text, v.map(|v| (0.0, 100.0, v * 100.0)), rect);
        self.fill(rect, BAR_H / 2.0, t.track);
        match v {
            Some(v) if v > 0.0 => {
                self.fill(Rect::new(rect.x, rect.y, rect.w * v, rect.h), BAR_H / 2.0, self.tint(t.accent))
            }
            Some(_) => {}
            None => self.motion(id, rect, MotionKind::Progress { value: None }),
        }
        rect
    }

    /// Percent arc starting at 12 o'clock, with the number inside when there is room.
    pub fn ring(&mut self, name: &str, rect: Rect, value: f32, tone: Tone) {
        let t = self.theme();
        let v = value.clamp(0.0, 1.0);
        let text = format!("{:.0}%", v * 100.0);
        let id = self.make_id(name);
        self.a11y_value(id, Role::ProgressBar, name, Some(text), Some((0.0, 100.0, v * 100.0)), rect);
        let size = rect.w.min(rect.h);
        let width = (size / 10.0).clamp(2.0, 6.0);
        let radius = (size - width) / 2.0;
        self.arc(rect.center(), radius, 0.0, 360.0, width, t.track);
        let c = self.tone_color(tone);
        if v > 0.0 {
            self.arc(rect.center(), radius, -90.0, 360.0 * v, width, self.tint(c));
        }
        if size >= 36.0 {
            let ink = self.tint(t.text);
            let opts = TextOpts { align: TextAlign::Center, ellipsis: false };
            self.draw_text(&format!("{:.0}", v * 100.0), rect, &t.font_tiny, ink, opts);
        }
    }

    /// Line chart of the latest samples on a `0..=max` scale; the last value is what accessibility reads.
    pub fn sparkline(&mut self, name: &str, rect: Rect, values: &[f32], max: f32, tone: Tone) {
        let id = self.make_id(name);
        let last = values.last().map(|v| format!("{v:.0}"));
        self.a11y_value(id, Role::Image, name, last, None, rect);
        if values.len() < 2 || max <= 0.0 {
            return;
        }
        let c = self.tint(self.tone_color(tone));
        let step = rect.w / (values.len() - 1) as f32;
        let at = |i: usize| {
            let v = (values[i] / max).clamp(0.0, 1.0);
            Point::new(rect.x + step * i as f32, rect.bottom() - v * rect.h)
        };
        for i in 1..values.len() {
            self.line(at(i - 1), at(i), 1.5, c);
        }
    }
}
