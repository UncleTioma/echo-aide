//! Stable accessibility tree built from a [`Frame`] and frame-to-frame diff for UIA events.

use crate::geom::{Point, Rect};
use crate::ids::{hash_with, WidgetId};
use crate::record::{Frame, Role};
use std::collections::{HashMap, HashSet};

pub const ROOT_ID: WidgetId = WidgetId(0);

#[derive(Clone, Debug, PartialEq)]
pub struct A11yItem {
    pub id: WidgetId,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub prev_sibling: Option<usize>,
    pub next_sibling: Option<usize>,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub rect: Rect,
    pub clip: Option<Rect>,
    pub offscreen: bool,
    pub focusable: bool,
    pub focused: bool,
    pub enabled: bool,
    pub invokable: bool,
    pub scrollable: bool,
    pub checked: Option<bool>,
    pub selected: bool,
    pub expanded: Option<bool>,
    pub range: Option<(f32, f32, f32)>,
    pub automation_id: String,
    pub password: bool,
}

impl A11yItem {
    pub fn runtime_id_parts(&self) -> [i32; 2] {
        [(self.id.0 >> 32) as i32, self.id.0 as i32]
    }

    pub fn visible_rect(&self) -> Rect {
        self.clip.map_or(self.rect, |c| self.rect.intersect(&c))
    }

    pub fn supports_toggle(&self) -> bool {
        self.checked.is_some() && matches!(self.role, Role::Switch | Role::CheckBox | Role::MenuItem)
    }

    pub fn supports_expand_collapse(&self) -> bool {
        self.expanded.is_some()
    }

    pub fn supports_selection_item(&self) -> bool {
        matches!(self.role, Role::Radio | Role::Tab | Role::ListItem)
    }

    pub fn supports_invoke(&self) -> bool {
        self.invokable
            && !self.supports_toggle()
            // A button that opens a popup is still a button.
            && (!self.supports_expand_collapse() || self.role == Role::Button)
            && !matches!(self.role, Role::Radio | Role::Tab)
    }

    pub fn supports_value(&self) -> bool {
        matches!(self.role, Role::Edit | Role::ComboBox)
            || (self.role == Role::ProgressBar && self.value.is_some())
    }

    pub fn is_value_readonly(&self) -> bool {
        self.role != Role::Edit || !self.enabled
    }

    pub fn supports_range_value(&self) -> bool {
        self.range.is_some()
    }

    pub fn is_range_readonly(&self) -> bool {
        self.role != Role::Slider || !self.enabled
    }

    pub fn supports_scroll(&self) -> bool {
        self.scrollable
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct A11yTree {
    pub bounds: Rect,
    pub nodes: Vec<A11yItem>,
    pub focused: Option<WidgetId>,
    index_by_id: HashMap<WidgetId, usize>,
}

struct HitMeta {
    has_action: bool,
    scroll: bool,
    clip: Option<Rect>,
    focus_as: Option<WidgetId>,
}

impl A11yTree {
    pub fn empty(bounds: Rect, root_name: impl Into<String>) -> Self {
        let name = root_name.into();
        let root = A11yItem {
            id: ROOT_ID,
            parent: None,
            children: Vec::new(),
            prev_sibling: None,
            next_sibling: None,
            role: Role::Pane,
            name: if name.is_empty() { "Echo".to_string() } else { name },
            value: None,
            rect: bounds,
            clip: None,
            offscreen: false,
            focusable: false,
            focused: false,
            enabled: true,
            invokable: false,
            scrollable: false,
            checked: None,
            selected: false,
            expanded: None,
            range: None,
            automation_id: "0000000000000000".to_string(),
            password: false,
        };
        let mut index_by_id = HashMap::new();
        index_by_id.insert(ROOT_ID, 0);
        A11yTree { bounds, nodes: vec![root], focused: None, index_by_id }
    }

    pub fn build<A>(frame: &Frame<A>, focus: Option<WidgetId>, root_name: impl Into<String>) -> Self {
        let mut hit_map: HashMap<WidgetId, HitMeta> = HashMap::with_capacity(frame.hits.len());
        for h in &frame.hits {
            hit_map.insert(
                h.id,
                HitMeta {
                    has_action: h.action.is_some(),
                    scroll: h.scroll,
                    clip: h.clip,
                    focus_as: h.focus_as,
                },
            );
        }

        let explicit_parents: HashSet<WidgetId> = frame.a11y_nodes.iter().filter_map(|n| n.parent).collect();

        let mut nodes = Vec::with_capacity(frame.a11y_nodes.len() + 1);
        let root_name = root_name.into();
        nodes.push(A11yItem {
            id: ROOT_ID,
            parent: None,
            children: Vec::new(),
            prev_sibling: None,
            next_sibling: None,
            role: Role::Pane,
            name: if root_name.is_empty() { "Echo".to_string() } else { root_name },
            value: None,
            rect: frame.bounds,
            clip: None,
            offscreen: false,
            focusable: false,
            focused: false,
            enabled: true,
            invokable: false,
            scrollable: false,
            checked: None,
            selected: false,
            expanded: None,
            range: None,
            automation_id: "0000000000000000".to_string(),
            password: false,
        });

        let mut seen_ids: HashMap<WidgetId, u32> = HashMap::new();
        seen_ids.insert(ROOT_ID, 1);
        let mut index_by_id: HashMap<WidgetId, usize> = HashMap::with_capacity(frame.a11y_nodes.len() + 1);
        index_by_id.insert(ROOT_ID, 0);

        struct RawNode {
            explicit_parent: Option<WidgetId>,
            focus_as: Option<WidgetId>,
        }
        let mut raw_meta: Vec<RawNode> = Vec::with_capacity(frame.a11y_nodes.len() + 1);
        raw_meta.push(RawNode { explicit_parent: None, focus_as: None });

        for n in &frame.a11y_nodes {
            let meta = hit_map.get(&n.id);
            let has_action = meta.is_some_and(|m| m.has_action);
            let scroll = meta.is_some_and(|m| m.scroll);
            let clip = meta.and_then(|m| m.clip);
            let focus_as = meta.and_then(|m| m.focus_as);

            let decorative_pane = n.role == Role::Pane
                && n.name.is_empty()
                && !n.focusable
                && n.value.is_none()
                && n.range.is_none()
                && n.checked.is_none()
                && n.expanded.is_none()
                && !has_action
                && !scroll
                && !explicit_parents.contains(&n.id);
            if decorative_pane {
                continue;
            }

            let mut count = seen_ids.get(&n.id).copied().unwrap_or(0);
            let id = if count == 0 {
                n.id
            } else {
                let mut candidate = WidgetId(hash_with(n.id.0, &count));
                while seen_ids.contains_key(&candidate) {
                    count += 1;
                    candidate = WidgetId(hash_with(n.id.0, &count));
                }
                seen_ids.insert(candidate, 1);
                candidate
            };
            seen_ids.insert(n.id, count + 1);

            let visible = clip.map_or(n.rect, |c| n.rect.intersect(&c));
            let offscreen = visible.is_empty() || (!frame.bounds.is_empty() && visible.intersect(&frame.bounds).is_empty());
            let invokable = has_action || n.role == Role::Button || (n.role == Role::MenuItem && n.expanded.is_none());

            let idx = nodes.len();
            index_by_id.insert(id, idx);
            nodes.push(A11yItem {
                id,
                parent: None,
                children: Vec::new(),
                prev_sibling: None,
                next_sibling: None,
                role: n.role,
                name: n.name.clone(),
                value: n.value.clone().filter(|_| !n.password),
                rect: n.rect,
                clip,
                offscreen,
                focusable: n.focusable && n.enabled,
                focused: false,
                enabled: n.enabled,
                invokable,
                scrollable: scroll,
                checked: n.checked,
                selected: n.selected,
                expanded: n.expanded,
                range: n.range,
                automation_id: format!("{:016x}", id.0),
                password: n.password,
            });
            raw_meta.push(RawNode { explicit_parent: n.parent, focus_as });
        }

        let mut active_list_by_scope: HashMap<Option<WidgetId>, usize> = HashMap::new();
        let mut menus_by_scope: HashMap<Option<WidgetId>, Vec<usize>> = HashMap::new();

        for i in 1..nodes.len() {
            let explicit = raw_meta[i].explicit_parent.filter(|p| *p != nodes[i].id && index_by_id.contains_key(p));
            let role = nodes[i].role;
            let parent_idx = if role == Role::ListItem {
                let list_idx = active_list_by_scope.get(&explicit).copied().filter(|&li| {
                    let list_node = &nodes[li];
                    raw_meta[i].focus_as == Some(list_node.id)
                        || (nodes[i].rect.x < list_node.rect.right() && nodes[i].rect.right() > list_node.rect.x)
                });
                list_idx.unwrap_or_else(|| explicit.map_or(0, |pid| index_by_id[&pid]))
            } else if role == Role::MenuItem {
                let center = nodes[i].rect.center();
                menus_by_scope
                    .get(&explicit)
                    .and_then(|ms| ms.iter().rev().copied().find(|&mi| nodes[mi].rect.contains(center)))
                    .unwrap_or_else(|| explicit.map_or(0, |pid| index_by_id[&pid]))
            } else {
                explicit.map_or(0, |pid| index_by_id[&pid])
            };

            if role == Role::List {
                active_list_by_scope.insert(explicit, i);
            } else if role == Role::Menu {
                menus_by_scope.entry(explicit).or_default().push(i);
            } else if role != Role::ListItem {
                active_list_by_scope.remove(&explicit);
            }

            nodes[i].parent = Some(parent_idx);
            nodes[parent_idx].children.push(i);
        }

        for i in 0..nodes.len() {
            let children = nodes[i].children.clone();
            for (pos, &child_idx) in children.iter().enumerate() {
                nodes[child_idx].prev_sibling = pos.checked_sub(1).map(|p| children[p]);
                nodes[child_idx].next_sibling = children.get(pos + 1).copied();
            }
        }

        let resolved_focus = focus.filter(|id| *id != ROOT_ID && index_by_id.contains_key(id));
        if let Some(idx) = resolved_focus.and_then(|fid| index_by_id.get(&fid)).copied() {
            nodes[idx].focused = true;
        }

        A11yTree { bounds: frame.bounds, nodes, focused: resolved_focus, index_by_id }
    }

    pub fn root(&self) -> &A11yItem {
        &self.nodes[0]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn get(&self, id: WidgetId) -> Option<&A11yItem> {
        self.index_by_id.get(&id).map(|&i| &self.nodes[i])
    }

    pub fn index_of(&self, id: WidgetId) -> Option<usize> {
        self.index_by_id.get(&id).copied()
    }

    pub fn focused_item(&self) -> Option<&A11yItem> {
        self.focused.and_then(|id| self.get(id))
    }

    pub fn hit_test(&self, pt: Point) -> Option<&A11yItem> {
        if !self.bounds.contains(pt) {
            return None;
        }
        Some(self.hit_node(0, pt))
    }

    fn hit_node(&self, idx: usize, pt: Point) -> &A11yItem {
        for &child in self.nodes[idx].children.iter().rev() {
            let item = &self.nodes[child];
            if !item.offscreen && item.visible_rect().contains(pt) {
                return self.hit_node(child, pt);
            }
        }
        &self.nodes[idx]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StructureChangeKind {
    ChildAdded { child: WidgetId },
    ChildRemoved { child: WidgetId },
    ChildrenInvalidated,
    ChildrenReordered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StructureChange {
    pub parent: WidgetId,
    pub kind: StructureChangeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PropertyChangeKind {
    Name { old: String, new: String },
    Value { old: Option<String>, new: Option<String> },
    Enabled { old: bool, new: bool },
    ToggleState { old: Option<bool>, new: Option<bool> },
    Selected { old: bool, new: bool },
    Expanded { old: Option<bool>, new: Option<bool> },
    RangeValue { old: Option<(f32, f32, f32)>, new: Option<(f32, f32, f32)> },
    Offscreen { old: bool, new: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropertyChange {
    pub id: WidgetId,
    pub kind: PropertyChangeKind,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct A11yDiff {
    pub focus_changed: Option<Option<WidgetId>>,
    pub structure_changes: Vec<StructureChange>,
    pub property_changes: Vec<PropertyChange>,
}

impl A11yDiff {
    pub fn is_empty(&self) -> bool {
        self.focus_changed.is_none() && self.structure_changes.is_empty() && self.property_changes.is_empty()
    }

    pub fn between(old: &A11yTree, new: &A11yTree) -> Self {
        let mut diff = A11yDiff::default();
        if old.focused != new.focused {
            diff.focus_changed = Some(new.focused);
        }

        for new_item in &new.nodes {
            let Some(old_item) = old.get(new_item.id) else { continue };
            diff_children(old, old_item, new, new_item, &mut diff.structure_changes);
            diff_properties(old_item, new_item, &mut diff.property_changes);
        }
        diff
    }
}

fn diff_children(
    old: &A11yTree,
    old_parent: &A11yItem,
    new: &A11yTree,
    new_parent: &A11yItem,
    out: &mut Vec<StructureChange>,
) {
    let old_ids: Vec<WidgetId> = old_parent.children.iter().map(|&i| old.nodes[i].id).collect();
    let new_ids: Vec<WidgetId> = new_parent.children.iter().map(|&i| new.nodes[i].id).collect();
    if old_ids == new_ids {
        return;
    }

    let old_set: HashSet<WidgetId> = old_ids.iter().copied().collect();
    let new_set: HashSet<WidgetId> = new_ids.iter().copied().collect();
    let added: Vec<WidgetId> = new_ids.iter().copied().filter(|id| !old_set.contains(id)).collect();
    let removed: Vec<WidgetId> = old_ids.iter().copied().filter(|id| !new_set.contains(id)).collect();

    let kind = if added.len() == 1 && removed.is_empty() {
        StructureChangeKind::ChildAdded { child: added[0] }
    } else if removed.len() == 1 && added.is_empty() {
        StructureChangeKind::ChildRemoved { child: removed[0] }
    } else if added.is_empty() && removed.is_empty() {
        StructureChangeKind::ChildrenReordered
    } else {
        StructureChangeKind::ChildrenInvalidated
    };
    out.push(StructureChange { parent: new_parent.id, kind });
}

fn diff_properties(old: &A11yItem, new: &A11yItem, out: &mut Vec<PropertyChange>) {
    let id = new.id;
    if old.name != new.name {
        out.push(PropertyChange { id, kind: PropertyChangeKind::Name { old: old.name.clone(), new: new.name.clone() } });
    }
    if old.value != new.value && (old.supports_value() || new.supports_value()) {
        out.push(PropertyChange {
            id,
            kind: PropertyChangeKind::Value { old: old.value.clone(), new: new.value.clone() },
        });
    }
    if old.enabled != new.enabled {
        out.push(PropertyChange { id, kind: PropertyChangeKind::Enabled { old: old.enabled, new: new.enabled } });
    }
    if old.checked != new.checked && (old.supports_toggle() || new.supports_toggle()) {
        out.push(PropertyChange { id, kind: PropertyChangeKind::ToggleState { old: old.checked, new: new.checked } });
    }
    if old.selected != new.selected && (old.supports_selection_item() || new.supports_selection_item()) {
        out.push(PropertyChange { id, kind: PropertyChangeKind::Selected { old: old.selected, new: new.selected } });
    }
    if old.expanded != new.expanded && (old.supports_expand_collapse() || new.supports_expand_collapse()) {
        out.push(PropertyChange { id, kind: PropertyChangeKind::Expanded { old: old.expanded, new: new.expanded } });
    }
    if old.range != new.range && (old.supports_range_value() || new.supports_range_value()) {
        out.push(PropertyChange { id, kind: PropertyChangeKind::RangeValue { old: old.range, new: new.range } });
    }
    if old.offscreen != new.offscreen {
        out.push(PropertyChange { id, kind: PropertyChangeKind::Offscreen { old: old.offscreen, new: new.offscreen } });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::RecordingCanvas;
    use crate::gallery::{controls_gallery, GALLERY_SIZE};
    use crate::input::{Input, Key, KeyPress};
    use crate::layout::Size;
    use crate::list::ListState;
    use crate::menu::{MenuItem, MenuState};
    use crate::select::SelectState;
    use crate::slider::SliderSpec;
    use crate::theme::Theme;
    use crate::ui::{Session, Ui};
    use echo_core::textbox::TextBox;

    const BOUNDS: Rect = Rect::new(0.0, 0.0, 400.0, 320.0);

    fn paint_tree(
        session: &mut Session<()>,
        bounds: Rect,
        view: impl FnOnce(&mut Ui<'_, ()>),
    ) -> A11yTree {
        let mut canvas = RecordingCanvas::new();
        session.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, view);
        A11yTree::build(session.frame(), session.interaction.focus(), "TestWindow")
    }

    #[test]
    fn stable_ids_and_empty_diff_across_repaints() {
        let bounds = Rect::new(0.0, 0.0, GALLERY_SIZE.x, GALLERY_SIZE.y);
        let mut s1 = Session::new();
        let mut s2 = Session::new();
        let t1 = paint_tree(&mut s1, bounds, controls_gallery);
        let t2 = paint_tree(&mut s2, bounds, controls_gallery);

        assert_eq!(t1.nodes.len(), t2.nodes.len());
        for (a, b) in t1.nodes.iter().zip(&t2.nodes) {
            assert_eq!(a.id, b.id);
            assert_eq!(a.automation_id, b.automation_id);
            assert_eq!(a.role, b.role);
            assert_eq!(a.name, b.name);
        }
        assert!(A11yDiff::between(&t1, &t2).is_empty());
    }

    #[test]
    fn parent_child_links_and_sibling_order_for_groups_lists_and_menus() {
        let mut s = Session::new();
        let mut list = ListState { selected: Some(1), ..ListState::default() };
        let mut menu = MenuState::default();
        let items = vec![MenuItem::new("Open", ()), MenuItem::new("Quit", ())];
        let tree = paint_tree(&mut s, BOUNDS, |ui| {
            ui.radio_group("Speed", &["Slow", "Fast"], 0, |_| ());
            let area = ui.alloc(Size::FILL, Size::Fixed(80.0));
            ui.list("Items", area, &mut list, 3, |i| format!("Row {i}"));
            ui.context_menu("Menu", Point::new(10.0, 10.0), BOUNDS, &items, &mut menu);
        });

        let speed = tree.nodes.iter().find(|n| n.role == Role::Group && n.name == "Speed").unwrap();
        assert_eq!(speed.children.len(), 2);
        let r0 = &tree.nodes[speed.children[0]];
        let r1 = &tree.nodes[speed.children[1]];
        assert_eq!(r0.name, "Slow");
        assert!(r0.selected);
        assert_eq!(r0.next_sibling, Some(speed.children[1]));
        assert_eq!(r1.prev_sibling, Some(speed.children[0]));
        assert!(!r1.selected);

        let list_node = tree.nodes.iter().find(|n| n.role == Role::List && n.name == "Items").unwrap();
        assert_eq!(list_node.children.len(), 3);
        assert!(list_node.supports_scroll());
        assert_eq!(tree.nodes[list_node.children[1]].name, "Row 1");
        assert!(tree.nodes[list_node.children[1]].selected);

        let menu_node = tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap();
        assert_eq!(menu_node.children.len(), 2);
        assert_eq!(tree.nodes[menu_node.children[0]].name, "Open");
        assert_eq!(tree.nodes[menu_node.children[1]].name, "Quit");

        assert!(!tree.nodes.iter().any(|n| n.role == Role::Pane && n.name.is_empty()));
    }

    #[test]
    fn pattern_capabilities_match_control_roles() {
        let mut s = Session::new();
        let mut tb = TextBox::from_text("hello");
        let mut sel = SelectState::default();
        let tree = paint_tree(&mut s, BOUNDS, |ui| {
            ui.button("Save", ());
            ui.toggle("Auto", true, ());
            ui.slider("Vol", 40.0, SliderSpec::PERCENT);
            ui.text_field("Query", &mut tb, "Search");
            ui.select("Lang", &["En", "Uk"], 1, &mut sel);
            ui.progress_bar("Prog", Some(0.5));
        });

        let btn = tree.nodes.iter().find(|n| n.name == "Save").unwrap();
        assert!(btn.supports_invoke());
        assert!(!btn.supports_toggle());

        let sw = tree.nodes.iter().find(|n| n.name == "Auto").unwrap();
        assert!(sw.supports_toggle());
        assert_eq!(sw.checked, Some(true));
        assert!(!sw.supports_invoke());

        let slider = tree.nodes.iter().find(|n| n.name == "Vol").unwrap();
        assert!(slider.supports_range_value());
        assert!(!slider.is_range_readonly());
        assert_eq!(slider.range, Some((0.0, 100.0, 40.0)));

        let edit = tree.nodes.iter().find(|n| n.name == "Query").unwrap();
        assert!(edit.supports_value());
        assert!(!edit.is_value_readonly());
        assert_eq!(edit.value.as_deref(), Some("hello"));

        let combo = tree.nodes.iter().find(|n| n.name == "Lang").unwrap();
        assert!(combo.supports_expand_collapse());
        assert_eq!(combo.expanded, Some(false));
        assert!(combo.supports_value());
        assert!(combo.is_value_readonly());

        let prog = tree.nodes.iter().find(|n| n.name == "Prog").unwrap();
        assert!(prog.supports_range_value());
        assert!(prog.is_range_readonly());
    }

    #[test]
    fn focus_and_property_diffs_fire_only_for_changes() {
        let mut s = Session::new();
        let mut on = false;
        let mut vol = 25.0;
        let view = |ui: &mut Ui<'_, ()>, on: bool, vol: f32| {
            ui.button("First", ());
            ui.toggle("Mute", on, ());
            ui.slider("Volume", vol, SliderSpec::PERCENT);
        };

        let t1 = paint_tree(&mut s, BOUNDS, |ui| view(ui, on, vol));
        assert_eq!(t1.focused, None);

        let mut canvas = RecordingCanvas::new();
        let tab = Input::default().with_key(KeyPress::plain(Key::Tab));
        s.run(&mut canvas, &Theme::dark(), 1.0, &tab, BOUNDS, |ui| view(ui, on, vol));
        let t2 = A11yTree::build(s.frame(), s.interaction.focus(), "TestWindow");
        let diff_focus = A11yDiff::between(&t1, &t2);
        let first_id = t2.nodes.iter().find(|n| n.name == "First").unwrap().id;
        assert_eq!(diff_focus.focus_changed, Some(Some(first_id)));
        assert!(diff_focus.structure_changes.is_empty());
        assert!(diff_focus.property_changes.is_empty());
        assert_eq!(t2.hit_test(t2.get(first_id).unwrap().rect.center()).unwrap().id, first_id);

        on = true;
        vol = 75.0;
        let t3 = paint_tree(&mut s, BOUNDS, |ui| view(ui, on, vol));
        let diff_props = A11yDiff::between(&t2, &t3);
        assert_eq!(diff_props.focus_changed, None);
        assert!(diff_props.structure_changes.is_empty());
        let mute_id = t3.nodes.iter().find(|n| n.name == "Mute").unwrap().id;
        let vol_id = t3.nodes.iter().find(|n| n.name == "Volume").unwrap().id;
        assert_eq!(
            diff_props.property_changes,
            vec![
                PropertyChange { id: mute_id, kind: PropertyChangeKind::ToggleState { old: Some(false), new: Some(true) } },
                PropertyChange {
                    id: vol_id,
                    kind: PropertyChangeKind::RangeValue {
                        old: Some((0.0, 100.0, 25.0)),
                        new: Some((0.0, 100.0, 75.0)),
                    },
                },
            ]
        );
    }

    #[test]
    fn structure_diff_tracks_add_remove_and_reorder() {
        let mut s1 = Session::new();
        let t1 = paint_tree(&mut s1, BOUNDS, |ui| {
            ui.button("Alpha", ());
            ui.button("Beta", ());
        });

        let mut s2 = Session::new();
        let t2 = paint_tree(&mut s2, BOUNDS, |ui| {
            ui.button("Alpha", ());
            ui.button("Beta", ());
            ui.button("Gamma", ());
        });
        let gamma_id = t2.nodes.iter().find(|n| n.name == "Gamma").unwrap().id;
        let add_diff = A11yDiff::between(&t1, &t2);
        assert_eq!(
            add_diff.structure_changes,
            vec![StructureChange { parent: ROOT_ID, kind: StructureChangeKind::ChildAdded { child: gamma_id } }]
        );

        let rm_diff = A11yDiff::between(&t2, &t1);
        assert_eq!(
            rm_diff.structure_changes,
            vec![StructureChange { parent: ROOT_ID, kind: StructureChangeKind::ChildRemoved { child: gamma_id } }]
        );

        let mut s3 = Session::new();
        let t3 = paint_tree(&mut s3, BOUNDS, |ui| {
            ui.button("Beta", ());
            ui.button("Alpha", ());
        });
        let reorder_diff = A11yDiff::between(&t1, &t3);
        assert_eq!(
            reorder_diff.structure_changes,
            vec![StructureChange { parent: ROOT_ID, kind: StructureChangeKind::ChildrenReordered }]
        );
    }
}
