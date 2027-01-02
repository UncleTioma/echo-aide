//! Hub adaptation of the shared UI drag events and the bar's edge scrolling.
use super::*;
use echo_ui::{Event, WidgetId};

pub(in crate::shell::chat) struct Held {
    pub id: String,
    widget: WidgetId,
    order: hub::Reorder,
    pointer: Point,
    grab: Point,
    last_ms: u64,
}
#[derive(Clone, Debug)]
pub(in crate::shell::chat) struct Layer {
    pub id: String,
    pub rect: Rect,
    pub held: bool,
    pub record: Option<Rect>,
    pub spinning: bool,
}
impl State {
    pub(in crate::shell::chat) fn cancel_drag(&mut self) {
        self.drag = None;
        self.edge_tick = false;
    }
    pub(super) fn preview(&self) -> Vec<Card> {
        self.drag.as_ref().map_or_else(|| self.cards.clone(), |d| d.order.preview())
    }
    pub(super) fn floating(&self, id: &str, target: Rect) -> Rect {
        self.drag
            .as_ref()
            .filter(|d| d.id == id)
            .map_or(target, |d| Rect::new(d.pointer.x - d.grab.x, d.pointer.y - d.grab.y, target.w, target.h))
    }
    pub(super) fn drag_input(&mut self, ui: &Ui<'_, Msg>, columns: usize, cell: f32, grid: Point) {
        let mut finish = false;
        let mut cancel = false;
        for event in ui.events() {
            match event {
                Event::DragStart { id, origin, pos } => {
                    if let Some((card, rect)) = self.hits.get(id) {
                        if let Some(order) = hub::Reorder::new(&self.cards, card) {
                            self.drag = Some(Held {
                                id: card.clone(),
                                widget: *id,
                                order,
                                pointer: *pos,
                                grab: Point::new(origin.x - rect.x, origin.y - rect.y),
                                last_ms: ui.input().time_ms,
                            });
                        }
                    }
                }
                Event::DragMove { id, pos, .. } | Event::DragEnd { id, pos } => {
                    if let Some(d) = self.drag.as_mut().filter(|d| d.widget == *id) {
                        d.pointer = *pos;
                        finish |= matches!(event, Event::DragEnd { .. });
                    }
                }
                Event::DragCancel { id } => cancel |= self.drag.as_ref().is_some_and(|d| d.widget == *id),
                _ => {}
            }
        }
        self.edge_tick = false;
        if cancel {
            self.cancel_drag();
            return;
        }
        let Some(drag) = &mut self.drag else {
            return;
        };
        // Re-evaluate after a wheel step, even if the pointer itself stood still.
        if let Some(at) = ui.input().pointer {
            drag.pointer = at;
        }
        let at = drag.pointer;
        let dir = if ui.input().pointer.is_some() && at.x >= self.viewport.x && at.x <= self.viewport.right() {
            hub_edge(at.y - self.viewport.y, self.viewport.h)
        } else {
            0
        };
        let frames = (ui.input().time_ms.saturating_sub(drag.last_ms) as f32 / 16.0).min(3.0);
        drag.last_ms = ui.input().time_ms;
        if !finish {
            self.offset = echo_core::bar_edit::drag::edge_scroll(self.offset, self.max_scroll, dir, frames);
            self.edge_tick =
                echo_core::bar_edit::drag::edge_scroll(self.offset, self.max_scroll, dir, 1.0) != self.offset;
        }
        drag.order.aim(columns, cell, (at.x - grid.x, at.y - grid.y + self.offset));
        if finish {
            if self.viewport.contains(at) && drag.order.changed() {
                let cards = drag.order.preview();
                self.cards = cards.clone();
                self.pending_order = Some(cards);
            }
            self.cancel_drag();
        }
    }
}
fn hub_edge(pos: f32, length: f32) -> i8 {
    echo_core::bar_edit::drag::edge_direction(pos, length)
}
