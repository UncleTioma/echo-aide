//! Context menu on glass: items, separators, submenus, checkmarks, shortcut text, keyboard navigation.

use crate::canvas::{TextAlign, TextOpts};
use crate::geom::{Point, Rect};
use crate::ids::WidgetId;
use crate::input::Key;
use crate::interact::Event;
use crate::popup::{place_popup, Side};
use crate::record::{Cursor, Role};
use crate::ui::{Spec, Ui};

const ROW_H: f32 = 30.0;
const SEP_H: f32 = 9.0;
const PAD: f32 = 4.0;
const MARK_W: f32 = 24.0;
const MIN_W: f32 = 180.0;
const CHECK: char = '\u{E73E}';
const CHEVRON: char = '\u{E76C}';

#[derive(Clone, Debug, PartialEq)]
pub enum MenuItem<A> {
    Item {
        label: String,
        action: A,
        shortcut: Option<String>,
        checked: Option<bool>,
        enabled: bool,
        glyph: Option<char>,
    },
    Submenu {
        label: String,
        items: Vec<MenuItem<A>>,
        enabled: bool,
        glyph: Option<char>,
    },
    Separator,
}

impl<A> MenuItem<A> {
    pub fn new(label: impl Into<String>, action: A) -> MenuItem<A> {
        MenuItem::Item { label: label.into(), action, shortcut: None, checked: None, enabled: true, glyph: None }
    }
    pub fn submenu(label: impl Into<String>, items: Vec<MenuItem<A>>) -> MenuItem<A> {
        MenuItem::Submenu { label: label.into(), items, enabled: true, glyph: None }
    }
    pub fn shortcut(mut self, text: impl Into<String>) -> Self {
        if let MenuItem::Item { shortcut, .. } = &mut self {
            *shortcut = Some(text.into());
        }
        self
    }
    pub fn checked(mut self, yes: bool) -> Self {
        if let MenuItem::Item { checked, .. } = &mut self {
            *checked = Some(yes);
        }
        self
    }
    pub fn glyph(mut self, g: char) -> Self {
        match &mut self {
            MenuItem::Item { glyph, .. } | MenuItem::Submenu { glyph, .. } => *glyph = Some(g),
            MenuItem::Separator => {}
        }
        self
    }
    pub fn disabled(mut self) -> Self {
        match &mut self {
            MenuItem::Item { enabled, .. } | MenuItem::Submenu { enabled, .. } => *enabled = false,
            MenuItem::Separator => {}
        }
        self
    }
    fn label(&self) -> &str {
        match self {
            MenuItem::Item { label, .. } | MenuItem::Submenu { label, .. } => label,
            MenuItem::Separator => "",
        }
    }
    fn selectable(&self) -> bool {
        match self {
            MenuItem::Item { enabled, .. } | MenuItem::Submenu { enabled, .. } => *enabled,
            MenuItem::Separator => false,
        }
    }
    fn children(&self) -> Option<&[MenuItem<A>]> {
        match self {
            MenuItem::Submenu { items, enabled: true, .. } => Some(items),
            _ => None,
        }
    }
    fn height(&self) -> f32 {
        if matches!(self, MenuItem::Separator) {
            SEP_H
        } else {
            ROW_H
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuOutcome<A> {
    None,
    Activate(A),
    /// Esc at the root or a click outside: the host closes the menu.
    Close,
}

/// Which submenus are open and what is highlighted in the deepest level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuState {
    pub open: Vec<usize>,
    pub highlight: Option<usize>,
}

impl MenuState {
    /// Items of level `depth` (0 = root) along the open path.
    pub fn level<'a, A>(&self, items: &'a [MenuItem<A>], depth: usize) -> Option<&'a [MenuItem<A>]> {
        self.open.iter().take(depth).try_fold(items, |l, &i| l.get(i)?.children())
    }

    fn current<'a, A>(&self, items: &'a [MenuItem<A>]) -> &'a [MenuItem<A>] {
        self.level(items, self.open.len()).unwrap_or(items)
    }

    /// Next selectable row from the highlight in direction `step`, wrapping.
    fn step<A>(level: &[MenuItem<A>], from: Option<usize>, step: isize) -> Option<usize> {
        let n = level.len() as isize;
        let start = from.map_or(if step > 0 { -1 } else { n }, |i| i as isize);
        (1..=n).map(|k| (start + step * k).rem_euclid(n.max(1)) as usize).find(|&i| level[i].selectable())
    }

    pub fn key<A: Clone>(&mut self, items: &[MenuItem<A>], key: Key) -> MenuOutcome<A> {
        let level = self.current(items);
        let here = self.highlight.and_then(|i| level.get(i).map(|it| (i, it)));
        match key {
            Key::Down => self.highlight = Self::step(level, self.highlight, 1),
            Key::Up => self.highlight = Self::step(level, self.highlight, -1),
            Key::Home => self.highlight = Self::step(level, None, 1),
            Key::End => self.highlight = Self::step(level, None, -1),
            Key::Right | Key::Enter | Key::Space => {
                if let Some((i, it)) = here {
                    if let Some(sub) = it.children() {
                        self.open.push(i);
                        self.highlight = Self::step(sub, None, 1);
                    } else if let MenuItem::Item { action, enabled: true, .. } = it {
                        if key != Key::Right {
                            return MenuOutcome::Activate(action.clone());
                        }
                    }
                }
            }
            Key::Left => {
                if let Some(parent) = self.open.pop() {
                    self.highlight = Some(parent);
                }
            }
            Key::Escape => match self.open.pop() {
                Some(parent) => self.highlight = Some(parent),
                None => return MenuOutcome::Close,
            },
            // First-letter jump, cycling among matches.
            Key::Char(c) => {
                let c = c.to_lowercase().to_string();
                let n = level.len();
                let from = self.highlight.map_or(0, |i| i + 1);
                let found = (0..n)
                    .map(|k| (from + k) % n)
                    .find(|&i| level[i].selectable() && level[i].label().to_lowercase().starts_with(&c));
                self.highlight = found.or(self.highlight);
            }
            _ => {}
        }
        MenuOutcome::None
    }
}

impl<A: Clone> Ui<'_, A> {
    fn menu_size(&mut self, items: &[MenuItem<A>]) -> Point {
        let t = self.theme();
        let mut w = MIN_W;
        for it in items {
            let mut need = self.measure(it.label(), &t.font_body).x + 2.0 * MARK_W + 2.0 * t.pad_x;
            if let MenuItem::Item { shortcut: Some(s), .. } = it {
                need += self.measure(s, &t.font_caption).x + t.space_lg;
            }
            w = w.max(need);
        }
        Point::new(w.ceil(), items.iter().map(|i| i.height()).sum::<f32>() + 2.0 * PAD)
    }

    /// Panel rects of the open levels: the root at `at`, each submenu beside its parent row.
    fn menu_panels(&mut self, items: &[MenuItem<A>], at: Point, bounds: Rect, state: &MenuState) -> Vec<Rect> {
        let size = self.menu_size(items);
        let fit = |v: f32, len: f32, lo: f32, hi: f32| v.min(hi - len).max(lo);
        // Flip above / left of the pointer when there is no room, as Windows menus do.
        let x = if at.x + size.x > bounds.right() { at.x - size.x } else { at.x };
        let y = if at.y + size.y > bounds.bottom() { at.y - size.y } else { at.y };
        let mut panels = vec![Rect::new(
            fit(x, size.x, bounds.x, bounds.right()),
            fit(y, size.y, bounds.y, bounds.bottom()),
            size.x,
            size.y,
        )];
        let mut level = items;
        for &i in &state.open {
            let Some(sub) = level.get(i).and_then(|it| it.children()) else { break };
            let parent = *panels.last().expect("root panel");
            let row_y = parent.y + level[..i].iter().map(|it| it.height()).sum::<f32>();
            let row = Rect::new(parent.x, row_y + PAD, parent.w, ROW_H);
            let size = self.menu_size(sub);
            let mut r = place_popup(row, size, bounds, Side::Right, 0.0);
            r.y = fit(row.y - PAD, size.y, bounds.y, bounds.bottom());
            panels.push(r);
            level = sub;
        }
        panels
    }

    fn menu_row_id(&self, menu: WidgetId, depth: usize, i: usize) -> WidgetId {
        self.child_id(menu, &(depth, i))
    }

    /// Pointer: hover moves the highlight and opens submenus; click activates.
    fn menu_pointer(&self, menu: WidgetId, items: &[MenuItem<A>], state: &mut MenuState) -> MenuOutcome<A> {
        for e in self.events() {
            let (id, click) = match e {
                Event::HoverChanged { to: Some(id), .. } => (*id, false),
                Event::Click { id, .. } => (*id, true),
                _ => continue,
            };
            for depth in 0..=state.open.len() {
                let Some(level) = state.level(items, depth) else { break };
                let Some(i) = (0..level.len()).find(|&i| self.menu_row_id(menu, depth, i) == id) else { continue };
                let it = &level[i];
                if !it.selectable() {
                    return MenuOutcome::None;
                }
                state.open.truncate(depth);
                state.highlight = Some(i);
                if it.children().is_some() {
                    state.open.push(i);
                    state.highlight = None;
                } else if let (MenuItem::Item { action, .. }, true) = (it, click) {
                    return MenuOutcome::Activate(action.clone());
                }
                return MenuOutcome::None;
            }
        }
        MenuOutcome::None
    }

    /// A modal menu at `at` inside `bounds`. Rows carry no action: the result is the returned outcome only.
    pub fn context_menu(
        &mut self,
        name: &str,
        at: Point,
        bounds: Rect,
        items: &[MenuItem<A>],
        state: &mut MenuState,
    ) -> MenuOutcome<A> {
        let t = self.theme();
        let menu = self.make_id(name);
        let scrim = self.child_id(menu, "outside");
        let mut out = self.menu_pointer(menu, items, state);
        for e in self.events() {
            let next = match e {
                Event::Click { id, .. } if *id == scrim => MenuOutcome::Close,
                Event::Key { key, .. } => state.key(items, key.key),
                Event::Escape => state.key(items, Key::Escape),
                _ => continue,
            };
            if !matches!(next, MenuOutcome::None) {
                out = next;
            }
        }

        // Scrim: swallows clicks and takes everything below out of keyboard reach.
        let mut spec: Spec<A> = Spec::new(Role::Pane, name);
        spec.opaque = true;
        self.modal(bounds, name);
        self.widget(scrim, bounds, spec);

        let panels = self.menu_panels(items, at, bounds, state);
        for (depth, panel) in panels.iter().copied().enumerate() {
            let Some(level) = state.level(items, depth) else { break };
            self.shadow(panel, t.radius_lg, &t.shadow_popup);
            self.block(panel, name);
            self.fill(panel, t.radius_lg, t.popup_bg);
            self.stroke(panel, t.radius_lg, 1.0, t.line);
            self.a11y_text(self.child_id(menu, &depth), Role::Menu, name, panel);
            let highlight = state.open.get(depth).copied().or(state.highlight);
            let mut y = panel.y + PAD;
            for (i, it) in level.iter().enumerate() {
                let row = Rect::new(panel.x + PAD, y, panel.w - 2.0 * PAD, it.height());
                y += row.h;
                if matches!(it, MenuItem::Separator) {
                    let ly = self.snap(row.y + row.h / 2.0);
                    self.fill(Rect::new(row.x + t.space_sm, ly, row.w - 2.0 * t.space_sm, 1.0), 0.0, t.line);
                    continue;
                }
                let id = self.menu_row_id(menu, depth, i);
                let mut spec: Spec<A> = Spec::new(Role::MenuItem, it.label());
                spec.cursor = Cursor::Arrow;
                spec.selected = highlight == Some(i);
                match it {
                    MenuItem::Item { checked, shortcut, .. } => {
                        spec.checked = *checked;
                        spec.value = shortcut.clone();
                    }
                    MenuItem::Submenu { .. } => spec.expanded = Some(state.open.get(depth) == Some(&i)),
                    MenuItem::Separator => {}
                }
                let mut r = Default::default();
                self.disabled(!it.selectable(), |ui| r = ui.widget(id, row, spec));
                let r: crate::ui::Response = r;
                if highlight == Some(i) && it.selectable() {
                    self.fill(row, t.radius_md, t.hover);
                }
                self.ripple(&r, t.radius_md);
                self.disabled(!it.selectable(), |ui| ui.menu_row(row, it));
            }
        }
        out
    }

    fn menu_row(&mut self, row: Rect, it: &MenuItem<A>) {
        let t = self.theme();
        let ink = self.tint(t.text);
        let dim = self.tint(t.text_dim);
        let mark = Rect::new(row.x, row.y, MARK_W, row.h);
        let text = Rect::new(row.x + MARK_W + 4.0, row.y, (row.w - 2.0 * MARK_W - 4.0).max(0.0), row.h);
        self.draw_text(it.label(), text, &t.font_body, ink, TextOpts::default());
        match it {
            MenuItem::Item { checked, shortcut, glyph, .. } => {
                if *checked == Some(true) {
                    let c = self.tint(t.icon);
                    self.glyph(CHECK, mark, c);
                } else if let Some(g) = glyph {
                    self.glyph(*g, mark, ink);
                }
                if let Some(s) = shortcut {
                    let r = Rect::new(row.x, row.y, row.w - t.space_sm, row.h);
                    let opts = TextOpts { align: TextAlign::End, ellipsis: false };
                    self.draw_text(s, r, &t.font_caption, dim, opts);
                }
            }
            MenuItem::Submenu { glyph, .. } => {
                if let Some(g) = glyph {
                    self.glyph(*g, mark, ink);
                }
                self.glyph(CHEVRON, Rect::new(row.right() - MARK_W, row.y, MARK_W, row.h), dim);
            }
            MenuItem::Separator => {}
        }
    }
}
