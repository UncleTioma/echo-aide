//! Drop-down with search: pure filtering and keyboard model, the closed control and the popup content.

use crate::canvas::{TextAlign, TextOpts};
use crate::geom::{Point, Rect};
use crate::ids::WidgetId;
use crate::input::Key;
use crate::interact::Event;
use crate::layout::Size;
use crate::record::{PopupKind, PopupRequest, Role};
use crate::scroll::ScrollModel;
use crate::ui::{Response, Spec, Ui};
use crate::vlist::VirtualList;
use echo_core::i18n::tr;
use echo_core::textbox::TextBox;

const ROW_H: f32 = 32.0;
const MAX_ROWS: usize = 8;
const PAD: f32 = 6.0;
const CHEVRON: char = '\u{E70D}';
const CHECK: char = '\u{E73E}';

/// Indices of options containing `query` (any case); those starting with it come first.
pub fn filter<S: AsRef<str>>(options: &[S], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let lower: Vec<String> = options.iter().map(|o| o.as_ref().to_lowercase()).collect();
    let starts = (0..lower.len()).filter(|&i| lower[i].starts_with(&q));
    let inside = (0..lower.len()).filter(|&i| !lower[i].starts_with(&q) && lower[i].contains(&q));
    starts.chain(inside).collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SelectKey {
    None,
    /// Position in the filtered list.
    Choose(usize),
    Close,
}

#[derive(Debug, Default)]
pub struct SelectState {
    pub open: bool,
    pub query: TextBox,
    /// Position in the filtered list.
    pub highlighted: usize,
    scroll: ScrollModel,
    reveal: bool,
}

impl SelectState {
    pub fn open_at(&mut self, selected: usize) {
        self.open = true;
        self.query = TextBox::new();
        self.highlighted = selected;
        self.scroll = ScrollModel::default();
        self.reveal = true;
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    /// List navigation over `count` filtered rows.
    pub fn key(&mut self, key: Key, count: usize) -> SelectKey {
        let last = count.saturating_sub(1);
        let to = match key {
            Key::Up => self.highlighted.saturating_sub(1),
            Key::Down => (self.highlighted + 1).min(last),
            Key::PageUp => self.highlighted.saturating_sub(MAX_ROWS),
            Key::PageDown => (self.highlighted + MAX_ROWS).min(last),
            Key::Enter if count > 0 => return SelectKey::Choose(self.highlighted.min(last)),
            Key::Escape | Key::Tab => return SelectKey::Close,
            _ => return SelectKey::None,
        };
        self.highlighted = to;
        self.reveal = true;
        SelectKey::None
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SelectResponse {
    pub response: Response,
    /// Where the host places the popup; present while open.
    pub popup: Option<PopupRequest>,
}

impl<A: Clone> Ui<'_, A> {
    /// The closed control. While `state.open` it asks the host for a popup; paint `select_popup` there.
    pub fn select<S: AsRef<str>>(
        &mut self,
        name: &str,
        options: &[S],
        selected: usize,
        state: &mut SelectState,
    ) -> SelectResponse {
        let h = self.theme().control_h;
        let rect = self.alloc(Size::FILL, Size::Fixed(h));
        self.select_at(rect, name, options, selected, state)
    }

    pub fn select_at<S: AsRef<str>>(
        &mut self,
        rect: Rect,
        name: &str,
        options: &[S],
        selected: usize,
        state: &mut SelectState,
    ) -> SelectResponse {
        let t = self.theme();
        let id = self.make_id(name);
        let opens = self.events().iter().any(|e| match e {
            Event::Click { id: c, .. } => *c == id,
            Event::Key { id: k, key } => *k == Some(id) && key.key == Key::Down,
            _ => false,
        });
        if opens && !self.is_disabled() {
            if state.open {
                state.close();
            } else {
                state.open_at(selected);
            }
        }
        let current = options.get(selected).map_or("", |s| s.as_ref());
        let mut spec: Spec<A> = Spec::focusable(Role::ComboBox, name);
        spec.value = Some(current.to_string());
        spec.expanded = Some(state.open);
        spec.cursor = crate::record::Cursor::Hand;
        let r = self.widget(id, rect, spec);
        let look = t.field.look(r.enabled, r.pressed, r.hovered, r.focus_visible);
        self.fill(rect, t.radius_md, look.fill);
        self.stroke(rect, t.radius_md, 1.0, look.border);
        let text = Rect::new(rect.x + t.pad_x, rect.y, (rect.w - 2.0 * t.pad_x - rect.h).max(0.0), rect.h);
        self.draw_text(current, text, &self.field_font(), look.text, TextOpts::default());
        let c = self.tint(t.text_dim);
        self.glyph(CHEVRON, Rect::new(rect.right() - rect.h, rect.y, rect.h, rect.h), c);
        self.ripple(&r, t.radius_md);
        self.focus_ring(&r, t.radius_md);
        let popup = state.open.then(|| {
            let rows = options.len().clamp(1, MAX_ROWS) as f32;
            let size = Point::new(rect.w.max(200.0), 3.0 * PAD + t.control_h + rows * ROW_H);
            PopupRequest { id, kind: PopupKind::Select, anchor: rect, size }
        });
        if let Some(p) = popup {
            self.request_popup(p);
        }
        SelectResponse { response: r, popup }
    }

    /// Popup content (search field and matching options). Returns the chosen option index.
    pub fn select_popup<S: AsRef<str>>(
        &mut self,
        rect: Rect,
        options: &[S],
        selected: usize,
        state: &mut SelectState,
    ) -> Option<usize> {
        if !state.open {
            return None;
        }
        let t = self.theme();
        self.shadow(rect, t.radius_lg, &t.shadow_popup);
        self.modal(rect, "select popup");
        self.fill(rect, t.radius_lg, t.popup_bg);
        self.stroke(rect, t.radius_lg, 1.0, t.line);

        let search = Rect::new(rect.x + PAD, rect.y + PAD, rect.w - 2.0 * PAD, t.control_h);
        let before = state.query.text().to_string();
        let field = self.text_field_at(search, tr("Search"), &mut state.query, tr("Search"));
        if let Some(id) = field.response.id {
            self.request_focus(id);
        }
        if state.query.text() != before {
            state.highlighted = 0;
            state.reveal = true;
        }
        let matches = filter(options, state.query.text());
        state.highlighted = state.highlighted.min(matches.len().saturating_sub(1));

        let mut chosen = None;
        for e in self.events() {
            let key = match e {
                Event::Key { key, .. } => key.key,
                Event::Escape => Key::Escape,
                _ => continue,
            };
            match state.key(key, matches.len()) {
                SelectKey::Choose(i) => chosen = matches.get(i).copied(),
                SelectKey::Close => state.close(),
                SelectKey::None => {}
            }
        }

        let top = search.bottom() + PAD;
        let view = Rect::new(rect.x + PAD, top, rect.w - 2.0 * PAD, (rect.bottom() - PAD - top).max(0.0));
        if matches.is_empty() {
            let c = t.text_dim;
            let row = Rect::new(view.x, view.y, view.w, ROW_H);
            let id = self.make_id("no results");
            self.a11y_text(id, Role::Text, tr("No results"), row);
            self.draw_text(
                tr("No results"),
                row,
                &t.font_body,
                c,
                TextOpts { align: TextAlign::Center, ellipsis: true },
            );
            return chosen;
        }
        let list = VirtualList::new(matches.len(), ROW_H);
        let list_id: WidgetId = self.make_id("options");
        state.scroll.set_extent(list.content_height(), view.h);
        if std::mem::take(&mut state.reveal) {
            let to = list.scroll_to_reveal(state.highlighted, state.scroll.offset(), view.h);
            state.scroll.scroll_to(to);
        }
        self.scroll_events(list_id, view, &mut state.scroll, false);
        let mut spec: Spec<A> = Spec::new(Role::List, tr("Options"));
        spec.scroll = true;
        self.widget(list_id, view, spec);
        let highlighted = state.highlighted;
        self.virtual_list(&list, view, state.scroll.offset(), |ui, i, row| {
            let option = matches[i];
            let label = options[option].as_ref();
            let id = ui.make_id(label);
            let mut spec: Spec<A> = Spec::new(Role::ListItem, label);
            spec.selected = i == highlighted;
            spec.checked = (option == selected).then_some(true);
            spec.focus_as = field.response.id;
            let r = ui.widget(id, row, spec);
            if i == highlighted {
                ui.fill(row, t.radius_sm, t.selected);
            } else if r.hovered {
                ui.fill(row, t.radius_sm, t.hover);
            }
            let text = Rect::new(row.x + t.pad_x, row.y, (row.w - 2.0 * t.pad_x - 20.0).max(0.0), row.h);
            ui.draw_text(label, text, &t.font_body, t.text, TextOpts::default());
            if option == selected {
                ui.glyph(CHECK, Rect::new(row.right() - t.pad_x - 16.0, row.y, 16.0, row.h), t.icon);
            }
            if r.clicked {
                chosen = Some(option);
            }
        });
        self.scroll_thumb(list_id, view, &state.scroll);
        if chosen.is_some() {
            state.close();
        }
        chosen
    }
}
