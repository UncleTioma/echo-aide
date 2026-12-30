//! Slider: pure value math plus the control.

use crate::geom::Rect;
use crate::input::Key;
use crate::interact::Event;
use crate::layout::Size;
use crate::record::Role;
use crate::ui::{Response, Spec, Ui};

const TRACK_H: f32 = 4.0;
const KNOB: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SliderSpec {
    pub min: f32,
    pub max: f32,
    /// Keyboard and snapping step.
    pub step: f32,
}

impl SliderSpec {
    pub const PERCENT: SliderSpec = SliderSpec { min: 0.0, max: 100.0, step: 1.0 };

    /// Nearest step from `min`, inside the range.
    pub fn quantize(&self, v: f32) -> f32 {
        let v = if self.step > 0.0 { self.min + ((v - self.min) / self.step).round() * self.step } else { v };
        v.clamp(self.min, self.max)
    }
    pub fn frac(&self, v: f32) -> f32 {
        if self.max <= self.min {
            return 0.0;
        }
        ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
    /// Value under pointer `x` for a knob centre travelling from `x0` over `width`.
    pub fn value_at(&self, x: f32, x0: f32, width: f32) -> f32 {
        if width <= 0.0 {
            return self.min;
        }
        self.quantize(self.min + ((x - x0) / width).clamp(0.0, 1.0) * (self.max - self.min))
    }
    /// Arrows move one step, Page keys ten, Home/End go to the ends.
    pub fn key(&self, v: f32, key: Key) -> Option<f32> {
        let to = match key {
            Key::Left | Key::Down => v - self.step,
            Key::Right | Key::Up => v + self.step,
            Key::PageDown => v - 10.0 * self.step,
            Key::PageUp => v + 10.0 * self.step,
            Key::Home => self.min,
            Key::End => self.max,
            _ => return None,
        };
        Some(self.quantize(to))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SliderResponse {
    pub response: Response,
    pub value: f32,
    pub changed: bool,
}

impl<A: Clone> Ui<'_, A> {
    /// The caller owns the value and stores the returned one when `changed`.
    pub fn slider(&mut self, name: &str, value: f32, spec: SliderSpec) -> SliderResponse {
        let h = self.theme().control_h;
        let rect = self.alloc(Size::FILL, Size::Fixed(h));
        self.slider_at(rect, name, value, spec)
    }

    pub fn slider_at(&mut self, rect: Rect, name: &str, value: f32, spec: SliderSpec) -> SliderResponse {
        let id = self.make_id(name);
        let (x0, width) = (rect.x + KNOB / 2.0, (rect.w - KNOB).max(0.0));
        let mut v = spec.quantize(value);
        if !self.is_disabled() {
            for e in self.events() {
                match e {
                    Event::Key { id: k, key } if *k == Some(id) => v = spec.key(v, key.key).unwrap_or(v),
                    Event::Click { id: c, pos, keyboard: false, .. } if *c == id => v = spec.value_at(pos.x, x0, width),
                    Event::DragEnd { id: d, pos } if *d == id => v = spec.value_at(pos.x, x0, width),
                    _ => {}
                }
            }
            if self.interaction().press_origin(id).is_some() {
                if let Some(p) = self.input().pointer {
                    v = spec.value_at(p.x, x0, width);
                }
            }
        }
        let mut s: Spec<A> = Spec::focusable(Role::Slider, name);
        s.draggable = true;
        s.value = Some(format!("{v}"));
        s.range = Some((spec.min, spec.max, v));
        s.cursor = crate::record::Cursor::Hand;
        let r = self.widget(id, rect, s);
        let t = self.theme();
        let cy = rect.center().y;
        let kx = x0 + width * spec.frac(v);
        let track = Rect::new(rect.x, cy - TRACK_H / 2.0, rect.w, TRACK_H);
        self.fill(track, TRACK_H / 2.0, self.tint(t.track));
        self.fill(Rect::new(track.x, track.y, kx - track.x, TRACK_H), TRACK_H / 2.0, self.tint(t.accent));
        let grow = if r.hovered || r.pressed { 1.0 } else { 0.0 };
        let knob = Rect::new(kx - KNOB / 2.0, cy - KNOB / 2.0, KNOB, KNOB).inflate(grow);
        let c = if r.pressed { t.accent_pressed } else { t.accent };
        self.fill(knob, knob.w / 2.0, self.tint(c));
        self.focus_ring(&r, t.radius_sm);
        SliderResponse { response: r, value: v, changed: v != value }
    }
}
