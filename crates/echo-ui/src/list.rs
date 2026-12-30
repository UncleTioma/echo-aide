//! Virtualized list with a selection that follows the keyboard.

use crate::canvas::TextOpts;
use crate::geom::Rect;
use crate::input::Key;
use crate::interact::Event;
use crate::record::Role;
use crate::scroll::ScrollModel;
use crate::ui::{Spec, Ui};
use crate::vlist::VirtualList;

#[derive(Debug, Default)]
pub struct ListState {
    pub selected: Option<usize>,
    pub scroll: ScrollModel,
}

/// Selection after `key` in a list of `count` rows, `page` rows per screen; `None` when the key is not the list's.
pub fn list_key(selected: Option<usize>, key: Key, count: usize, page: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let to = match (key, selected) {
        (Key::Home, _) => 0,
        (Key::End, _) => last,
        (Key::Up | Key::Down | Key::PageUp | Key::PageDown, None) => 0,
        (Key::Up, Some(i)) => i.saturating_sub(1),
        (Key::Down, Some(i)) => i + 1,
        (Key::PageUp, Some(i)) => i.saturating_sub(page.max(1)),
        (Key::PageDown, Some(i)) => i + page.max(1),
        _ => return None,
    };
    Some(to.min(last))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ListResponse {
    pub selection_changed: bool,
    /// Clicked row, or Enter on the selection.
    pub activated: Option<usize>,
}

impl<A: Clone> Ui<'_, A> {
    /// The list is one tab stop; rows are reported as selected items, not focus stops. `label(i)` is row text.
    pub fn list(
        &mut self,
        name: &str,
        viewport: Rect,
        state: &mut ListState,
        count: usize,
        label: impl Fn(usize) -> String,
    ) -> ListResponse {
        let t = self.theme();
        let row_h = t.row_h;
        let id = self.make_id(name);
        let list = VirtualList::new(count, row_h);
        let mut out = ListResponse::default();
        state.selected = state.selected.filter(|&i| i < count);
        state.scroll.set_extent(list.content_height(), viewport.h);
        let mut reveal = false;
        if !self.is_disabled() {
            for e in self.events() {
                let Event::Key { id: k, key } = e else { continue };
                if *k != Some(id) {
                    continue;
                }
                if key.key == Key::Enter || key.key == Key::Space {
                    out.activated = state.selected;
                } else if let Some(to) = list_key(state.selected, key.key, count, (viewport.h / row_h) as usize) {
                    out.selection_changed |= state.selected != Some(to);
                    state.selected = Some(to);
                    reveal = true;
                }
            }
        }
        if let (true, Some(i)) = (reveal, state.selected) {
            let to = list.scroll_to_reveal(i, state.scroll.offset(), viewport.h);
            state.scroll.scroll_to(to);
        }
        // Keys were handled above; only wheel and drag reach the model here.
        self.scroll_events(id, viewport, &mut state.scroll, false);
        // Enter/Space on the focused list arrive as a keyboard click on the list itself.
        let mut spec: Spec<A> = Spec::focusable(Role::List, name);
        spec.scroll = true;
        spec.draggable = state.scroll.max() > 0.0;
        spec.value = state.selected.map(&label);
        let r = self.widget(id, viewport, spec);
        let entered = self.events().iter().any(|e| matches!(e, Event::Click { id: c, keyboard: true, .. } if *c == id));
        if entered {
            out.activated = state.selected;
        }
        let selected = state.selected;
        let mut picked = None;
        self.virtual_list(&list, viewport, state.scroll.offset(), |ui, i, rect| {
            let text = label(i);
            let row = ui.make_id("row");
            let mut spec: Spec<A> = Spec::new(Role::ListItem, text.clone());
            spec.selected = selected == Some(i);
            spec.focus_as = Some(id);
            let r = ui.widget(row, rect, spec);
            if selected == Some(i) {
                ui.fill(rect, t.radius_sm, t.selected);
            } else if r.hovered && r.enabled {
                ui.fill(rect, t.radius_sm, t.hover);
            }
            let inner = Rect::new(rect.x + t.pad_x, rect.y, (rect.w - 2.0 * t.pad_x).max(0.0), rect.h);
            let c = ui.tint(t.text);
            ui.draw_text(&text, inner, &t.font_body, c, TextOpts::default());
            if r.clicked {
                picked = Some(i);
            }
        });
        if let Some(i) = picked {
            out.selection_changed |= state.selected != Some(i);
            state.selected = Some(i);
            out.activated = Some(i);
        }
        self.scroll_thumb(id, viewport, &state.scroll);
        self.focus_ring(&r, t.radius_sm);
        out
    }
}
