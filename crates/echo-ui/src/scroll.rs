//! Scroll position with inertia, as a pure model, and the scroll view around it.
//!
//! Sign: a positive offset / wheel delta moves towards the end of the content.

use crate::geom::Rect;
use crate::ids::WidgetId;
use crate::input::Key;
use crate::interact::Event;
use crate::layout::{CrossAlign, Dir};
use crate::record::{MotionKind, Role};
use crate::ui::{Spec, Ui};

/// Content px per wheel notch.
pub const WHEEL_STEP: f32 = 48.0;
/// Velocity decays as `exp(-DECAY * t)`, so a fling travels `velocity / DECAY`.
pub const DECAY: f32 = 10.0;
/// Furthest a drag can pull past either end.
pub const MAX_OVERSCROLL: f32 = 48.0;
/// Speed of the return from overscroll.
const SPRING: f32 = 15.0;
/// A drag that rested this long before release does not fling.
const REST_MS: u64 = 100;

const THUMB_W: f32 = 6.0;
const THUMB_MIN: f32 = 24.0;

#[derive(Clone, Copy, Debug, Default)]
pub struct ScrollModel {
    offset: f32,
    velocity: f32,
    max: f32,
    /// (pointer y, offset) at drag start.
    drag: Option<(f32, f32)>,
    last_drag: (f32, u64),
    thumb_start: f32,
    last_ms: u64,
}

impl ScrollModel {
    pub fn offset(&self) -> f32 {
        self.offset
    }
    pub fn velocity(&self) -> f32 {
        self.velocity
    }
    pub fn max(&self) -> f32 {
        self.max
    }
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn is_moving(&self) -> bool {
        self.drag.is_none() && (self.velocity != 0.0 || self.offset < 0.0 || self.offset > self.max)
    }

    pub fn set_extent(&mut self, content_h: f32, viewport_h: f32) {
        let inside = (0.0..=self.max).contains(&self.offset);
        self.max = (content_h - viewport_h).max(0.0);
        // Content shrank while at rest: no animation, just stay valid. A live overscroll is left alone.
        if inside && self.drag.is_none() && self.velocity == 0.0 {
            self.offset = self.offset.clamp(0.0, self.max);
        }
    }

    pub fn scroll_to(&mut self, offset: f32) {
        self.offset = offset.clamp(0.0, self.max);
        self.velocity = 0.0;
    }

    /// Wheel notches. The fling is cut so it ends at the content edge instead of bouncing.
    pub fn wheel(&mut self, notches: f32, now: u64) {
        if !self.is_moving() {
            self.last_ms = now;
        }
        let target = (self.offset + self.velocity / DECAY + notches * WHEEL_STEP).clamp(0.0, self.max);
        self.velocity = (target - self.offset) * DECAY;
    }

    pub fn drag_start(&mut self, y: f32, now: u64) {
        self.velocity = 0.0;
        self.drag = Some((y, self.offset));
        self.last_drag = (y, now);
    }

    /// Content follows the pointer; past an end it follows at half rate, up to `MAX_OVERSCROLL`.
    pub fn drag_to(&mut self, y: f32, now: u64) {
        let Some((y0, start)) = self.drag else { return };
        let raw = start - (y - y0);
        let past = |d: f32| (d * 0.5).min(MAX_OVERSCROLL);
        self.offset = if raw < 0.0 {
            -past(-raw)
        } else if raw > self.max {
            self.max + past(raw - self.max)
        } else {
            raw
        };
        let dt = now.saturating_sub(self.last_drag.1);
        if dt > 0 {
            self.velocity = (self.last_drag.0 - y) / (dt as f32 / 1000.0);
            self.last_drag = (y, now);
        }
    }

    pub fn drag_end(&mut self, now: u64) {
        if self.drag.take().is_none() {
            return;
        }
        if now.saturating_sub(self.last_drag.1) > REST_MS || self.offset < 0.0 || self.offset > self.max {
            self.velocity = 0.0;
        }
        self.last_ms = now;
    }

    /// Advances by `dt` seconds; true while another frame is needed.
    pub fn tick(&mut self, dt: f32) -> bool {
        if self.drag.is_some() {
            return false;
        }
        if self.offset < 0.0 || self.offset > self.max {
            let edge = self.offset.clamp(0.0, self.max);
            self.velocity = 0.0;
            self.offset = edge + (self.offset - edge) * (-SPRING * dt).exp();
            if (self.offset - edge).abs() < 0.5 {
                self.offset = edge;
            }
        } else if self.velocity != 0.0 {
            let k = (-DECAY * dt).exp();
            self.offset += self.velocity * (1.0 - k) / DECAY;
            self.velocity *= k;
            if self.velocity.abs() < 5.0 {
                self.offset += self.velocity / DECAY;
                self.velocity = 0.0;
            }
            // A drag fling may run into the end: clamp the overshoot.
            let lo = -MAX_OVERSCROLL;
            let hi = self.max + MAX_OVERSCROLL;
            if self.offset < 0.0 || self.offset > self.max {
                self.offset = self.offset.clamp(lo, hi);
                self.velocity = 0.0;
            }
        }
        self.is_moving()
    }

    /// `tick` from a wall clock in milliseconds.
    pub fn advance(&mut self, now: u64) -> bool {
        let dt = now.saturating_sub(self.last_ms).min(64) as f32 / 1000.0;
        self.last_ms = now;
        self.tick(dt)
    }

    pub fn key(&mut self, key: Key, viewport_h: f32) {
        let to = match key {
            Key::Up => self.offset - WHEEL_STEP,
            Key::Down => self.offset + WHEEL_STEP,
            Key::PageUp => self.offset - viewport_h,
            Key::PageDown => self.offset + viewport_h,
            Key::Home => 0.0,
            Key::End => self.max,
            _ => return,
        };
        self.scroll_to(to);
    }

    /// Scrollbar thumb inside `viewport`; `None` when everything fits.
    pub fn thumb(&self, viewport: Rect) -> Option<Rect> {
        if self.max <= 0.0 || viewport.h <= 0.0 {
            return None;
        }
        let h = (viewport.h * viewport.h / (viewport.h + self.max)).max(THUMB_MIN).min(viewport.h);
        let y = viewport.y + (viewport.h - h) * (self.offset / self.max).clamp(0.0, 1.0);
        Some(Rect::new(viewport.right() - THUMB_W, y, THUMB_W, h))
    }
}

impl<A: Clone> Ui<'_, A> {
    /// Applies this frame's wheel, drag and keys for scroll area `id`.
    pub fn scroll_events(&mut self, id: WidgetId, viewport: Rect, model: &mut ScrollModel, keys: bool) {
        let now = self.input().time_ms;
        let thumb_id = self.child_id(id, "thumb");
        for e in self.events() {
            match e {
                Event::Scroll { id: s, delta } if *s == id => model.wheel(delta.y, now),
                Event::DragStart { id: d, origin, .. } if *d == id => model.drag_start(origin.y, now),
                Event::DragMove { id: d, pos, .. } if *d == id => model.drag_to(pos.y, now),
                Event::DragEnd { id: d, .. } | Event::DragCancel { id: d } if *d == id => model.drag_end(now),
                Event::DragStart { id: d, .. } if *d == thumb_id => model.thumb_start = model.offset,
                Event::DragMove { id: d, delta, .. } if *d == thumb_id => {
                    let track = viewport.h - model.thumb(viewport).map_or(0.0, |t| t.h);
                    if track > 0.0 {
                        let to = model.thumb_start + delta.y * model.max / track;
                        model.scroll_to(to);
                    }
                }
                Event::Key { id: k, key } if keys && *k == Some(id) => model.key(key.key, viewport.h),
                _ => {}
            }
        }
        if model.advance(now) {
            self.motion(id, viewport, MotionKind::Scroll { velocity: model.velocity });
        }
    }

    /// Draggable thumb for a custom scroll area driven by `scroll_events`.
    pub fn scroll_thumb(&mut self, id: WidgetId, viewport: Rect, model: &ScrollModel) {
        let Some(thumb) = model.thumb(viewport) else { return };
        let thumb_id = self.child_id(id, "thumb");
        let mut spec: Spec<A> = Spec::new(Role::Pane, "");
        spec.draggable = true;
        let r = self.widget(thumb_id, thumb, spec);
        let t = self.theme();
        let hot = r.hovered || self.interaction().is_dragging(thumb_id);
        self.fill(thumb, thumb.w / 2.0, if hot { t.scroll_thumb_hover } else { t.scroll_thumb });
    }

    /// Clipped, scrollable column. `content_h` is the height of everything `f` lays out.
    pub fn scroll_view(
        &mut self,
        name: &str,
        viewport: Rect,
        model: &mut ScrollModel,
        content_h: f32,
        f: impl FnOnce(&mut Self),
    ) {
        let id = self.make_id(name);
        model.set_extent(content_h, viewport.h);
        self.scroll_events(id, viewport, model, true);
        let mut spec: Spec<A> = Spec::new(Role::Pane, name);
        spec.scroll = true;
        spec.draggable = model.max > 0.0;
        spec.focusable = model.max > 0.0;
        let r = self.widget(id, viewport, spec);
        let content = Rect::new(viewport.x, viewport.y - model.offset, viewport.w, content_h);
        self.clip(viewport, 0.0, |ui| {
            ui.with_id(name, |ui| ui.region(content, Dir::Column, 0.0, CrossAlign::Start, f));
        });
        self.scroll_thumb(id, viewport, model);
        if r.focus_visible {
            let c = self.theme().focus_ring;
            self.stroke(viewport, 0.0, 2.0, c);
        }
    }
}
