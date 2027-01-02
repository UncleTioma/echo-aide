//! Pure input state machine: hover, press, click, drag with threshold, focus traversal, wheel, Esc.
//! It reads the *previous* frame's record (what the user saw) and this frame's input, and yields events.

use crate::geom::Point;
use crate::ids::WidgetId;
use crate::input::{Button, Ime, Input, Key, KeyPress};
use crate::record::{Cursor, Frame, Hit, Role};
use crate::topics::Topics;

/// Pointer travel (logical px) before a press on a draggable becomes a drag.
pub const DRAG_THRESHOLD: f32 = 4.0;

#[derive(Clone, PartialEq, Debug)]
pub enum Event<A> {
    HoverChanged {
        from: Option<WidgetId>,
        to: Option<WidgetId>,
    },
    FocusChanged {
        from: Option<WidgetId>,
        to: Option<WidgetId>,
    },
    /// Pointer release over the pressed widget, or Enter/Space on the focused one (`keyboard`).
    Click {
        id: WidgetId,
        action: Option<A>,
        button: Button,
        pos: Point,
        keyboard: bool,
    },
    DragStart {
        id: WidgetId,
        pos: Point,
        origin: Point,
    },
    DragMove {
        id: WidgetId,
        pos: Point,
        delta: Point,
    },
    DragEnd {
        id: WidgetId,
        pos: Point,
    },
    DragCancel {
        id: WidgetId,
    },
    Scroll {
        id: WidgetId,
        delta: Point,
    },
    /// A key that navigation did not consume, for the focused widget (`None`: nothing focused).
    Key {
        id: Option<WidgetId>,
        key: KeyPress,
    },
    /// Typed or pasted text for the focused widget.
    Text {
        id: WidgetId,
        text: String,
        paste: bool,
    },
    Ime {
        id: WidgetId,
        ime: Ime,
    },
    /// Esc nobody on this level consumed: bubble it to the parent surface.
    Escape,
}

#[derive(Clone, Copy, Debug)]
struct Press {
    id: WidgetId,
    button: Button,
    origin: Point,
    dragging: bool,
    last: Point,
}

#[derive(Default, Debug)]
pub struct Interaction {
    hovered: Option<WidgetId>,
    press: Option<Press>,
    focus: Option<WidgetId>,
    focus_visible: bool,
    cursor: Cursor,
    changed: bool,
    /// Counts presses so the compositor can tell two clicks at one point apart.
    serial: u32,
    /// Last focused member per group: Tab re-enters a group where the user left it.
    group_memory: Vec<(WidgetId, WidgetId)>,
}

impl Interaction {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn hovered(&self) -> Option<WidgetId> {
        self.hovered
    }
    pub fn is_hovered(&self, id: WidgetId) -> bool {
        self.hovered == Some(id)
    }
    /// Visually pressed: the left press started on `id` and the pointer is still over it (or it is being dragged).
    pub fn is_pressed(&self, id: WidgetId) -> bool {
        self.press.is_some_and(|p| p.id == id && (p.dragging || self.hovered == Some(id)))
    }
    /// Where the current press on `id` started, with the press number.
    pub fn press_origin(&self, id: WidgetId) -> Option<(Point, u32)> {
        self.press.filter(|p| p.id == id).map(|p| (p.origin, self.serial))
    }
    pub fn press_serial(&self) -> u32 {
        self.serial
    }
    pub fn is_dragging(&self, id: WidgetId) -> bool {
        self.press.is_some_and(|p| p.id == id && p.dragging)
    }
    pub fn focus(&self) -> Option<WidgetId> {
        self.focus
    }
    /// The ring is shown after keyboard navigation, hidden after a mouse press.
    pub fn focus_visible(&self) -> bool {
        self.focus_visible
    }
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }
    pub fn set_focus(&mut self, id: Option<WidgetId>) {
        if self.focus != id {
            self.focus = id;
            self.changed = true;
        }
    }
    /// Something outside the state machine (a tooltip timer) needs a repaint.
    pub fn mark_changed(&mut self) {
        self.changed = true;
    }
    /// Whether visuals changed since the last call; the host turns this into `Topics::INPUT`.
    pub fn take_changed(&mut self) -> Topics {
        if std::mem::take(&mut self.changed) {
            Topics::INPUT
        } else {
            Topics::NONE
        }
    }

    fn move_focus<A>(&mut self, to: Option<WidgetId>, visible: bool, ev: &mut Vec<Event<A>>) {
        if self.focus_visible != visible {
            self.focus_visible = visible;
            self.changed = true;
        }
        if self.focus != to {
            ev.push(Event::FocusChanged { from: self.focus, to });
            self.focus = to;
            self.changed = true;
        }
    }

    pub fn step<A: Clone>(&mut self, frame: &Frame<A>, input: &Input) -> Vec<Event<A>> {
        let mut ev = Vec::new();

        if let Some(f) = self.focus {
            if !frame.is_focusable(f) {
                self.move_focus(None, self.focus_visible, &mut ev);
            }
        }

        // Hover: topmost hit under the pointer.
        let target = input.pointer.and_then(|p| frame.hit_test(p));
        let new_hover = target.map(|h| h.id);
        if new_hover != self.hovered {
            ev.push(Event::HoverChanged { from: self.hovered, to: new_hover });
            self.hovered = new_hover;
            self.changed = true;
        }

        // Press.
        if self.press.is_none() {
            for b in Button::ALL {
                if !input.pressed(b) {
                    continue;
                }
                match (target, input.pointer) {
                    (Some(t), Some(p)) if t.enabled => {
                        self.press = Some(Press { id: t.id, button: b, origin: p, dragging: false, last: p });
                        self.serial = self.serial.wrapping_add(1);
                        self.changed = true;
                        if b == Button::Left {
                            let to = if t.focusable { Some(t.id) } else { t.focus_as };
                            self.move_focus(to, false, &mut ev);
                        }
                    }
                    _ if b == Button::Left => self.move_focus(None, false, &mut ev),
                    _ => {}
                }
                break;
            }
        }

        // Drag.
        if let Some(mut p) = self.press {
            match frame.hit(p.id) {
                None => {
                    if p.dragging {
                        ev.push(Event::DragCancel { id: p.id });
                    }
                    self.press = None;
                    self.changed = true;
                }
                Some(h) => {
                    if let Some(pos) = input.pointer {
                        if !p.dragging
                            && p.button == Button::Left
                            && h.draggable
                            && echo_core::bar_edit::drag::gallery_moved(
                                (p.origin.x, p.origin.y),
                                (pos.x, pos.y),
                                DRAG_THRESHOLD,
                            )
                        {
                            p.dragging = true;
                            ev.push(Event::DragStart { id: p.id, pos, origin: p.origin });
                            self.changed = true;
                        }
                        if p.dragging && (pos != p.last || ev.iter().any(|e| matches!(e, Event::DragStart { .. }))) {
                            ev.push(Event::DragMove {
                                id: p.id,
                                pos,
                                delta: Point::new(pos.x - p.origin.x, pos.y - p.origin.y),
                            });
                            p.last = pos;
                            self.changed = true;
                        }
                        self.press = Some(p);
                    }
                }
            }
        }

        // Release.
        if let Some(p) = self.press {
            if input.released(p.button) {
                self.press = None;
                self.changed = true;
                let pos = input.pointer.unwrap_or(p.last);
                if p.dragging {
                    ev.push(Event::DragEnd { id: p.id, pos });
                } else if new_hover == Some(p.id) {
                    let action = frame.hit(p.id).and_then(|h| h.action.clone());
                    ev.push(Event::Click { id: p.id, action, button: p.button, pos, keyboard: false });
                }
            }
        }

        // Wheel: topmost scrollable hit under the pointer, stopping at an opaque one.
        if input.wheel != Point::default() {
            if let Some(p) = input.pointer {
                for h in frame.hits.iter().rev().filter(|h| h.contains(p)) {
                    if h.scroll {
                        ev.push(Event::Scroll { id: h.id, delta: input.wheel });
                        self.changed = true;
                        break;
                    }
                    if h.opaque {
                        break;
                    }
                }
            }
        }

        for k in &input.keys {
            self.key(frame, *k, &mut ev);
        }
        if let Some(id) = self.focus {
            if !input.text.is_empty() {
                ev.push(Event::Text { id, text: input.text.clone(), paste: false });
                self.changed = true;
            }
            if let Some(text) = &input.paste {
                ev.push(Event::Text { id, text: text.clone(), paste: true });
                self.changed = true;
            }
            for ime in &input.ime {
                ev.push(Event::Ime { id, ime: ime.clone() });
                self.changed = true;
            }
        }
        if let Some((f, g)) = self.focus.and_then(|f| frame.hit(f).and_then(|h| h.group).map(|g| (f, g))) {
            match self.group_memory.iter_mut().find(|(gg, _)| *gg == g) {
                Some(e) => e.1 = f,
                None => self.group_memory.push((g, f)),
            }
        }
        self.cursor = self.hovered.and_then(|id| frame.hit(id)).map_or(Cursor::Arrow, |h| {
            if h.enabled {
                h.cursor
            } else {
                Cursor::Arrow
            }
        });
        ev
    }

    fn key<A: Clone>(&mut self, frame: &Frame<A>, press: KeyPress, ev: &mut Vec<Event<A>>) {
        let key = press.key;
        let focused = self.focus.and_then(|f| frame.hit(f));
        let role = focused.map(|h| h.role);
        match key {
            Key::Tab => {
                let stops = self.tab_stops(frame);
                if stops.is_empty() {
                    return;
                }
                let cur = self.focus.and_then(|f| stops.iter().position(|s| *s == f));
                let next = match (cur, press.mods.shift) {
                    (None, false) => 0,
                    (None, true) => stops.len() - 1,
                    (Some(i), false) => (i + 1) % stops.len(),
                    (Some(i), true) => (i + stops.len() - 1) % stops.len(),
                };
                self.move_focus(Some(stops[next]), true, ev);
                return;
            }
            // Text fields and sliders use the arrows themselves.
            Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End
                if !matches!(role, Some(Role::Edit | Role::Slider)) =>
            {
                if let Some((f, g)) = self.focus.zip(focused.and_then(|h| h.group)) {
                    let members: Vec<WidgetId> = frame
                        .focus_order
                        .iter()
                        .copied()
                        .filter(|id| frame.hit(*id).is_some_and(|h| h.group == Some(g)))
                        .collect();
                    let Some(i) = members.iter().position(|m| *m == f) else { return };
                    let to = match key {
                        Key::Down | Key::Right => (i + 1).min(members.len() - 1),
                        Key::Up | Key::Left => i.saturating_sub(1),
                        Key::Home => 0,
                        _ => members.len() - 1,
                    };
                    self.move_focus(Some(members[to]), true, ev);
                    // Windows radio buttons and tabs select as focus moves.
                    if to != i {
                        if let Some(h) = frame.hit(members[to]).filter(|h| matches!(h.role, Role::Radio | Role::Tab)) {
                            self.serial = self.serial.wrapping_add(1);
                            ev.push(Event::Click {
                                id: h.id,
                                action: h.action.clone(),
                                button: Button::Left,
                                pos: h.rect.center(),
                                keyboard: true,
                            });
                        }
                    }
                    return;
                }
            }
            Key::Enter | Key::Space if role != Some(Role::Edit) => {
                if let Some(h) = focused.filter(|h| h.enabled) {
                    self.serial = self.serial.wrapping_add(1);
                    self.changed = true;
                    ev.push(Event::Click {
                        id: h.id,
                        action: h.action.clone(),
                        button: Button::Left,
                        pos: h.rect.center(),
                        keyboard: true,
                    });
                    return;
                }
            }
            Key::Escape => {
                if let Some(p) = self.press.take() {
                    if p.dragging {
                        ev.push(Event::DragCancel { id: p.id });
                    }
                    self.changed = true;
                } else {
                    ev.push(Event::Escape);
                    self.changed = true;
                }
                return;
            }
            _ => {}
        }
        ev.push(Event::Key { id: self.focus, key: press });
        self.changed = true;
    }

    /// Tab stops: ungrouped focusables, and one stop per group (the focused member, else the first).
    fn tab_stops<A>(&self, frame: &Frame<A>) -> Vec<WidgetId> {
        let focus_group = self.focus.and_then(|f| frame.hit(f)).and_then(|h| h.group);
        let mut seen: Vec<WidgetId> = Vec::new();
        let mut out = Vec::new();
        for id in &frame.focus_order {
            let h: &Hit<A> = match frame.hit(*id) {
                Some(h) => h,
                None => continue,
            };
            match h.group {
                None => out.push(*id),
                Some(g) if Some(g) == focus_group => {
                    if Some(*id) == self.focus {
                        out.push(*id);
                    }
                }
                Some(g) => {
                    if !seen.contains(&g) {
                        seen.push(g);
                        // The remembered member if it is still there, else the first one.
                        let remembered = self
                            .group_memory
                            .iter()
                            .find(|(gg, _)| *gg == g)
                            .map(|(_, m)| *m)
                            .filter(|m| frame.is_focusable(*m));
                        out.push(remembered.unwrap_or(*id));
                    }
                }
            }
        }
        out
    }
}
