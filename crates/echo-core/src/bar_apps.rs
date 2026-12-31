//! App buttons of the bar: pins and their order, reorder math, hover timing and popup sizes.

use crate::app_menu::{
    bar_pin_id, is_hidden_in_layout, merge_pins, pin_to_bar, pinned_apps_from_layout, unpin_from_bar, AppMenuItem,
    PinTarget,
};
use crate::apps::{same_app, Identity, MiddleClick, PinnedApp};
use crate::settings::{BarEntry, BarLayout, Settings};
use serde_json::Value;
use std::collections::HashMap;

/// `items["pinned"]` of the layout, the same place the old Echo used: `order`, `apps`, `middle_click`.
const PINNED: &str = "pinned";

fn pinned_item<'a>(layout: &'a BarLayout, key: &str) -> Option<&'a Value> {
    layout.items.get(PINNED).and_then(|m| m.get(key))
}

/// Order key of a button.
pub fn order_key(identity: &Identity) -> String {
    format!("app:{}", identity.key())
}

/// Apps the old Echo pinned itself (`pinned.apps: [{key, name}]`).
fn legacy_pins(layout: &BarLayout) -> Vec<PinnedApp> {
    let mut tmp = BarLayout::default();
    tmp.entries.clear();
    tmp.items.clear();
    for app in pinned_item(layout, "apps").and_then(Value::as_array).into_iter().flatten() {
        let Some(key) = app.get("key").and_then(Value::as_str) else { continue };
        let id = format!("app:{key}");
        let meta = tmp.items.entry(id.clone()).or_default();
        if let Some(name) = app.get("name") {
            meta.insert("name".into(), name.clone());
        }
        tmp.entries.push(BarEntry { id, r#type: "app".into(), ..BarEntry::default() });
    }
    pinned_apps_from_layout(&tmp)
}

/// The pinned buttons as the bar shows them: Windows pins and Echo pins, minus the hidden ones,
/// in the saved order (unknown ones follow in their default order).
pub fn pins(windows_pins: &[PinnedApp], layout: &BarLayout) -> Vec<PinnedApp> {
    let mut out = merge_pins(windows_pins, layout);
    for pin in legacy_pins(layout) {
        let hidden = is_hidden_in_layout(layout, &pin.identity);
        if !hidden
            && !out.iter().any(|p| p.identity.key() == pin.identity.key() || same_app(&p.identity, &pin.identity))
        {
            out.push(pin);
        }
    }
    let order: HashMap<&str, usize> = pinned_item(layout, "order")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    let after = order.len();
    out.sort_by_key(|p| order.get(order_key(&p.identity).as_str()).copied().unwrap_or(after)); // stable
    out
}

/// Unpins for good: also from the old Echo list, and hides a Windows taskbar pin of the same app.
pub fn unpin(settings: &mut Settings, identity: &Identity) {
    let key = identity.key();
    if let Some(Value::Array(apps)) = settings.bar_layout.items.get_mut(PINNED).and_then(|m| m.get_mut("apps")) {
        apps.retain(|a| a.get("key").and_then(Value::as_str) != Some(key.as_str()));
    }
    unpin_from_bar(settings, identity, true);
}

pub fn is_pinned(windows_pins: &[PinnedApp], layout: &BarLayout, identity: &Identity) -> bool {
    !identity.key().is_empty() && pins(windows_pins, layout).iter().any(|p| same_app(&p.identity, identity))
}

/// Pins `target` when not already on the bar; clears any hidden override on matching Windows pins.
pub fn pin_app(settings: &mut Settings, windows_pins: &[PinnedApp], target: &PinTarget) -> bool {
    if is_pinned(windows_pins, &settings.bar_layout, &target.identity) {
        return false;
    }
    if let Some(win) = windows_pins.iter().find(|p| same_app(&p.identity, &target.identity)) {
        if let Some(id) = bar_pin_id(&win.identity) {
            if let Some(meta) = settings.bar_layout.items.get_mut(&id) {
                meta.remove("hidden");
                if meta.is_empty() {
                    settings.bar_layout.items.remove(&id);
                }
            }
        }
        return true;
    }
    pin_to_bar(settings, target)
}

/// Unpins `identity` and any matching Windows taskbar pin or Echo entry.
pub fn unpin_app(settings: &mut Settings, windows_pins: &[PinnedApp], identity: &Identity) -> bool {
    if identity.key().is_empty() {
        return false;
    }
    let mut extra: Vec<Identity> =
        windows_pins.iter().filter(|p| same_app(&p.identity, identity)).map(|p| p.identity.clone()).collect();
    for p in pinned_apps_from_layout(&settings.bar_layout) {
        if same_app(&p.identity, identity) {
            extra.push(p.identity);
        }
    }
    unpin(settings, identity);
    for id in &extra {
        unpin(settings, id);
    }
    true
}

/// Moves `from` to where `to` is: after it when moving right, before it when moving left.
pub fn move_item<T>(list: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from == to || from >= list.len() || to >= list.len() {
        return false;
    }
    let item = list.remove(from);
    list.insert(to, item);
    true
}

pub fn set_order(layout: &mut BarLayout, keys: Vec<String>) {
    let item = layout.items.entry(PINNED.into()).or_default();
    item.insert("order".into(), Value::Array(keys.into_iter().map(Value::String).collect()));
}

/// Pins `targets` sequentially starting at `at`, or appends new ones at the end when `at` is `None`.
pub fn pin_at(settings: &mut Settings, windows_pins: &[PinnedApp], targets: &[PinTarget], at: Option<usize>) -> bool {
    let mut unique: Vec<PinTarget> = Vec::new();
    for t in targets {
        if t.identity.key().is_empty() {
            continue;
        }
        if !unique.iter().any(|u| same_app(&u.identity, &t.identity)) {
            unique.push(t.clone());
        }
    }
    if unique.is_empty() {
        return false;
    }
    let before = settings.bar_layout.clone();
    let Some(pos) = at else {
        let mut changed = false;
        for target in &unique {
            changed |= pin_app(settings, windows_pins, target);
        }
        return changed || settings.bar_layout != before;
    };
    let mut keys: Vec<String> =
        pins(windows_pins, &settings.bar_layout).into_iter().map(|p| order_key(&p.identity)).collect();
    let mut insert_at = pos.min(keys.len());
    for target in &unique {
        pin_app(settings, windows_pins, target);
        let current = pins(windows_pins, &settings.bar_layout);
        let Some(key) =
            current.iter().find(|p| same_app(&p.identity, &target.identity)).map(|p| order_key(&p.identity))
        else {
            continue;
        };
        if let Some(old) = keys.iter().position(|k| k == &key) {
            keys.remove(old);
            if old < insert_at {
                insert_at -= 1;
            }
        }
        keys.insert(insert_at, key);
        insert_at += 1;
    }
    set_order(&mut settings.bar_layout, keys);
    settings.bar_layout != before
}

pub fn middle_click(layout: &BarLayout) -> MiddleClick {
    MiddleClick::parse(pinned_item(layout, "middle_click").and_then(Value::as_str).unwrap_or(""))
}

// ---------------------------------------------------------------------------------------------
// Hover
// ---------------------------------------------------------------------------------------------

pub const HOVER_OPEN_MS: u64 = 400;
/// Delay when the previews are already up and the pointer moves to another button.
pub const HOVER_SWITCH_MS: u64 = 100;
/// Time to cross the gap between the bar and the popup.
pub const PREVIEW_GRACE_MS: u64 = 300;
pub const MENU_GRACE_MS: u64 = 1200;
pub const UNPIN_DISTANCE_DIP: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuEvent {
    PointerDown { inside_menu: bool },
    RightClickButton(usize),
    ItemClicked,
    Escape,
    FocusLost,
    HoverTimeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuDecision {
    Keep,
    Close,
    Open(usize),
}

pub fn menu_decision(open_button: usize, event: MenuEvent) -> MenuDecision {
    match event {
        MenuEvent::PointerDown { inside_menu: true } => MenuDecision::Keep,
        MenuEvent::PointerDown { inside_menu: false }
        | MenuEvent::ItemClicked
        | MenuEvent::Escape
        | MenuEvent::FocusLost
        | MenuEvent::HoverTimeout => MenuDecision::Close,
        MenuEvent::RightClickButton(button) if button == open_button => MenuDecision::Close,
        MenuEvent::RightClickButton(button) => MenuDecision::Open(button),
    }
}

pub fn bar_distance_dip(x: f32, y: f32, w: f32, h: f32) -> f32 {
    let dx = (-x).max(x - w).max(0.0);
    let dy = (-y).max(y - h).max(0.0);
    dx.hypot(dy)
}

pub fn should_unpin_on_drop(x: f32, y: f32, w: f32, h: f32) -> bool {
    bar_distance_dip(x, y, w, h) > UNPIN_DISTANCE_DIP
}

pub const HYSTERESIS_DIP: f32 = 6.0;

pub fn drop_slot(slots: &[(f32, f32)], from: Option<usize>, pos: f32, prev: Option<usize>) -> Option<(usize, usize)> {
    let n = slots.len();
    if let Some(from) = from {
        if n <= 1 || from >= n {
            return None;
        }
    }
    let gap = slots
        .iter()
        .enumerate()
        .filter(|&(i, &(start, end))| {
            let mid = (start + end) * 0.5;
            let hyst = ((end - start).max(0.0) * 0.25).min(HYSTERESIS_DIP);
            let thresh = match prev {
                Some(g) if i < g => mid - hyst,
                Some(g) if i >= g => mid + hyst,
                _ => mid,
            };
            pos >= thresh
        })
        .count();
    if let Some(from) = from {
        if gap == from || gap == from + 1 {
            return None;
        }
        let to = if gap < from { gap } else { gap - 1 };
        Some((gap, to))
    } else {
        Some((gap, gap))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinnedDrop {
    None,
    Reorder { gap: usize, to: usize },
    Unpin,
}

pub fn pinned_drop(
    slots: &[(f32, f32)],
    from: usize,
    prev_gap: Option<usize>,
    bar_pos: (f32, f32),
    bar_size: (f32, f32),
    vertical: bool,
) -> PinnedDrop {
    if should_unpin_on_drop(bar_pos.0, bar_pos.1, bar_size.0, bar_size.1) {
        return PinnedDrop::Unpin;
    }
    let along = if vertical { bar_pos.1 } else { bar_pos.0 };
    match drop_slot(slots, Some(from), along, prev_gap) {
        Some((gap, to)) => PinnedDrop::Reorder { gap, to },
        None => PinnedDrop::None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    Button(usize),
    Popup,
    Away,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverChange {
    Open(usize),
    Close,
}

/// Delayed open and close of an app popup; only asks to be woken while something is pending.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hover {
    open: Option<(usize, u64)>,
    close: Option<u64>,
}

impl Hover {
    /// `shown` is the button whose popup is up now.
    pub fn pointer(&mut self, over: Over, shown: Option<usize>, grace_ms: u64, now: u64) {
        match over {
            Over::Popup => *self = Hover::default(),
            Over::Button(i) if shown == Some(i) => *self = Hover::default(),
            Over::Button(i) => {
                self.close = None;
                if self.open.is_none_or(|(at, _)| at != i) {
                    let delay = if shown.is_some() { HOVER_SWITCH_MS } else { HOVER_OPEN_MS };
                    self.open = Some((i, now + delay));
                }
            }
            Over::Away => {
                self.open = None;
                self.close = shown.map(|_| self.close.unwrap_or(now + grace_ms));
            }
        }
    }

    pub fn poll(&mut self, now: u64) -> Option<HoverChange> {
        if let Some((i, at)) = self.open {
            if now >= at {
                self.open = None;
                return Some(HoverChange::Open(i));
            }
        }
        if self.close.is_some_and(|at| now >= at) {
            self.close = None;
            return Some(HoverChange::Close);
        }
        None
    }

    /// Milliseconds until the next change, `None` when nothing is pending.
    pub fn wait(&self, now: u64) -> Option<u64> {
        [self.open.map(|(_, at)| at), self.close].into_iter().flatten().min().map(|at| at.saturating_sub(now).max(1))
    }

    pub fn cancel(&mut self) {
        *self = Hover::default();
    }
}

// ---------------------------------------------------------------------------------------------
// Popup sizes, DIPs
// ---------------------------------------------------------------------------------------------

pub const PREVIEW_MAX: usize = 5;
pub const PREVIEW_CARD: (f32, f32) = (208.0, 160.0);
pub const PREVIEW_TITLE: f32 = 28.0;
pub const PREVIEW_MEDIA_H: f32 = 30.0;
const PREVIEW_PAD: f32 = 12.0;
const PREVIEW_GAP: f32 = 8.0;
pub const MENU_WIDTH: f32 = 280.0;
const MENU_PAD: f32 = 8.0;

pub fn preview_size(windows: usize) -> (f32, f32) {
    let n = windows.clamp(1, PREVIEW_MAX) as f32;
    (2.0 * PREVIEW_PAD + n * PREVIEW_CARD.0 + (n - 1.0) * PREVIEW_GAP, 2.0 * PREVIEW_PAD + PREVIEW_CARD.1)
}

/// Top left of preview card `i` inside the popup.
pub fn preview_card(i: usize) -> (f32, f32) {
    (PREVIEW_PAD + i as f32 * (PREVIEW_CARD.0 + PREVIEW_GAP), PREVIEW_PAD)
}

/// Where the live picture of a card goes, relative to the card: x, y, width, height.
pub fn preview_thumb() -> (f32, f32, f32, f32) {
    preview_thumb_for(false)
}

pub fn preview_thumb_for(has_media: bool) -> (f32, f32, f32, f32) {
    let extra = if has_media { PREVIEW_MEDIA_H } else { 0.0 };
    (6.0, PREVIEW_TITLE + 4.0, PREVIEW_CARD.0 - 12.0, PREVIEW_CARD.1 - PREVIEW_TITLE - 10.0 - extra)
}

/// Height of the menu and the (y, height) of every row.
pub fn menu_rows(items: &[AppMenuItem]) -> (f32, Vec<(f32, f32)>) {
    let mut y = MENU_PAD;
    let rows = items
        .iter()
        .map(|item| {
            let h = match item {
                AppMenuItem::Item { .. } => 30.0,
                AppMenuItem::Header(_) => 22.0,
                AppMenuItem::Separator => 9.0,
            };
            y += h;
            (y - h, h)
        })
        .collect();
    (y + MENU_PAD, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pin(exe: &str) -> PinnedApp {
        PinnedApp {
            identity: Identity { exe_path: exe.into(), ..Default::default() },
            name: exe.into(),
            launch_target: exe.into(),
        }
    }

    fn names(pins: &[PinnedApp]) -> Vec<&str> {
        pins.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn saved_order_and_old_echo_pins() {
        let mut layout = BarLayout::default();
        let windows = [pin("c:\\a.exe"), pin("c:\\b.exe")];
        let c = pin("c:\\c.exe").identity.key();
        let item = layout.items.entry(PINNED.into()).or_default();
        item.insert("apps".into(), json!([{"key": c, "name": "C"}]));
        assert_eq!(names(&pins(&windows, &layout)), ["c:\\a.exe", "c:\\b.exe", "C"]);
        set_order(&mut layout, vec![format!("app:{c}"), order_key(&windows[1].identity)]);
        assert_eq!(names(&pins(&windows, &layout)), ["C", "c:\\b.exe", "c:\\a.exe"]);
    }

    #[test]
    fn unpin_removes_echo_and_windows_pins() {
        let mut s = Settings::default();
        let windows = [pin("c:\\a.exe")];
        let c = pin("c:\\c.exe").identity;
        s.bar_layout
            .items
            .entry(PINNED.into())
            .or_default()
            .insert("apps".into(), json!([{"key": c.key(), "name": "C"}]));
        unpin(&mut s, &c);
        unpin(&mut s, &windows[0].identity);
        assert!(pins(&windows, &s.bar_layout).is_empty());
    }

    #[test]
    fn move_item_goes_past_the_target() {
        let mut v = vec![1, 2, 3, 4];
        assert!(move_item(&mut v, 0, 2));
        assert_eq!(v, [2, 3, 1, 4]);
        assert!(move_item(&mut v, 3, 0));
        assert_eq!(v, [4, 2, 3, 1]);
        assert!(!move_item(&mut v, 1, 1));
        assert!(!move_item(&mut v, 9, 0));
    }

    #[test]
    fn hover_waits_then_opens_and_gives_time_to_cross() {
        let mut h = Hover::default();
        assert_eq!(h.wait(0), None);
        h.pointer(Over::Button(1), None, PREVIEW_GRACE_MS, 0);
        h.pointer(Over::Button(1), None, PREVIEW_GRACE_MS, 200);
        assert_eq!(h.poll(399), None);
        assert_eq!(h.poll(400), Some(HoverChange::Open(1)));
        assert_eq!(h.wait(400), None);
        h.pointer(Over::Away, Some(1), PREVIEW_GRACE_MS, 500);
        h.pointer(Over::Popup, Some(1), PREVIEW_GRACE_MS, 600);
        assert_eq!(h.poll(900), None);
        h.pointer(Over::Away, Some(1), PREVIEW_GRACE_MS, 1000);
        assert_eq!(h.poll(1300), Some(HoverChange::Close));
        h.pointer(Over::Button(2), Some(1), PREVIEW_GRACE_MS, 2000);
        assert_eq!(h.poll(2100), Some(HoverChange::Open(2)));
    }

    #[test]
    fn popup_sizes() {
        assert_eq!(preview_size(1), (232.0, 184.0));
        assert_eq!(preview_size(99), preview_size(PREVIEW_MAX));
        let items = [AppMenuItem::Header("h".into()), AppMenuItem::Separator];
        assert_eq!(menu_rows(&items), (47.0, vec![(8.0, 22.0), (30.0, 9.0)]));
        assert!(preview_thumb_for(true).3 < preview_thumb_for(false).3);
    }

    #[test]
    fn menu_close_rules_table() {
        assert_eq!(menu_decision(1, MenuEvent::PointerDown { inside_menu: true }), MenuDecision::Keep);
        assert_eq!(menu_decision(1, MenuEvent::PointerDown { inside_menu: false }), MenuDecision::Close);
        assert_eq!(menu_decision(1, MenuEvent::ItemClicked), MenuDecision::Close);
        assert_eq!(menu_decision(1, MenuEvent::Escape), MenuDecision::Close);
        assert_eq!(menu_decision(1, MenuEvent::FocusLost), MenuDecision::Close);
        assert_eq!(menu_decision(1, MenuEvent::HoverTimeout), MenuDecision::Close);
        assert_eq!(menu_decision(1, MenuEvent::RightClickButton(1)), MenuDecision::Close);
        assert_eq!(menu_decision(1, MenuEvent::RightClickButton(2)), MenuDecision::Open(2));
    }

    #[test]
    fn unpin_threshold_measures_distance_from_bar() {
        assert!(!should_unpin_on_drop(50.0, 20.0, 400.0, 40.0));
        assert!(!should_unpin_on_drop(50.0, -24.0, 400.0, 40.0));
        assert!(should_unpin_on_drop(50.0, -24.1, 400.0, 40.0));
        assert!(should_unpin_on_drop(50.0, 64.1, 400.0, 40.0));
        assert!(!should_unpin_on_drop(-24.0, 20.0, 400.0, 40.0));
        assert!(should_unpin_on_drop(-24.1, 20.0, 400.0, 40.0));
        assert!(!should_unpin_on_drop(-10.0, -10.0, 400.0, 40.0));
        assert!(should_unpin_on_drop(-18.0, -18.0, 400.0, 40.0));
    }

    #[test]
    fn drop_slot_and_unpin_on_pinned_drag() {
        let slots = [(10.0, 46.0), (49.0, 85.0), (88.0, 124.0), (127.0, 163.0)];
        assert_eq!(drop_slot(&slots, Some(0), 15.0, None), None);
        assert_eq!(drop_slot(&slots, Some(0), 40.0, None), None);
        assert_eq!(drop_slot(&slots, Some(0), 67.0, None), Some((2, 1)));
        assert_eq!(drop_slot(&slots, Some(0), 170.0, None), Some((4, 3)));
        assert_eq!(drop_slot(&slots, Some(3), 20.0, None), Some((0, 0)));
        assert_eq!(drop_slot(&slots, Some(3), 55.0, None), Some((1, 1)));
        assert_eq!(drop_slot(&slots, Some(2), 95.0, None), None);
        assert_eq!(drop_slot(&slots, Some(2), 110.0, None), None);
        assert_eq!(drop_slot(&[(0.0, 36.0)], Some(0), 50.0, None), None);

        assert_eq!(
            pinned_drop(&slots, 0, None, (67.0, 20.0), (400.0, 40.0), false),
            PinnedDrop::Reorder { gap: 2, to: 1 }
        );
        assert_eq!(pinned_drop(&slots, 0, None, (67.0, -25.0), (400.0, 40.0), false), PinnedDrop::Unpin);
        assert_eq!(pinned_drop(&[(0.0, 36.0)], 0, None, (20.0, -25.0), (400.0, 40.0), false), PinnedDrop::Unpin);
        assert_eq!(
            pinned_drop(&slots, 0, None, (20.0, 67.0), (40.0, 400.0), true),
            PinnedDrop::Reorder { gap: 2, to: 1 }
        );
    }

    #[test]
    fn drop_slot_external_handles_empty_edges_vertical_and_hysteresis() {
        assert_eq!(drop_slot(&[], None, 10.0, None), Some((0, 0)));
        let slots = [(10.0, 46.0), (49.0, 85.0), (88.0, 124.0)];
        assert_eq!(drop_slot(&slots, None, 5.0, None), Some((0, 0)));
        assert_eq!(drop_slot(&slots, None, 27.9, None), Some((0, 0)));
        assert_eq!(drop_slot(&slots, None, 28.0, None), Some((1, 1)));
        assert_eq!(drop_slot(&slots, None, 67.0, None), Some((2, 2)));
        assert_eq!(drop_slot(&slots, None, 106.0, None), Some((3, 3)));
        assert_eq!(drop_slot(&slots, None, 200.0, None), Some((3, 3)));

        // Hysteresis keeps current gap near boundary (mid 28.0 +/- 6.0).
        assert_eq!(drop_slot(&slots, None, 23.0, Some(1)), Some((1, 1)));
        assert_eq!(drop_slot(&slots, None, 21.9, Some(1)), Some((0, 0)));
        assert_eq!(drop_slot(&slots, None, 33.9, Some(0)), Some((0, 0)));
        assert_eq!(drop_slot(&slots, None, 34.0, Some(0)), Some((1, 1)));

        // Reorder hysteresis too.
        assert_eq!(drop_slot(&slots, Some(0), 62.0, Some(2)), Some((2, 1)));
        assert_eq!(drop_slot(&slots, Some(0), 60.0, Some(2)), None);

        // Vertical axis uses the exact same slot ranges along y.
        let v_slots = [(8.0, 44.0), (47.0, 83.0)];
        assert_eq!(drop_slot(&v_slots, None, 25.0, None), Some((0, 0)));
        assert_eq!(drop_slot(&v_slots, None, 60.0, None), Some((1, 1)));
        assert_eq!(drop_slot(&v_slots, None, 70.0, None), Some((2, 2)));
    }

    #[test]
    fn pin_at_inserts_moves_existing_and_appends_outside() {
        let target = |exe: &str| PinTarget {
            identity: Identity { exe_path: exe.into(), ..Default::default() },
            name: exe.into(),
            launch_target: exe.into(),
        };
        let win = [pin(r"C:\a.exe"), pin(r"C:\b.exe"), pin(r"C:\c.exe")];
        let mut s = Settings::default();

        // Insert multiple new files at position 1.
        assert!(pin_at(&mut s, &win, &[target(r"C:\x.exe"), target(r"C:\y.exe")], Some(1)));
        assert_eq!(
            names(&pins(&win, &s.bar_layout)),
            ["C:\\a.exe", "C:\\x.exe", "C:\\y.exe", "C:\\b.exe", "C:\\c.exe"]
        );

        // Dropping an already-pinned app moves it there without duplicating.
        assert!(pin_at(&mut s, &win, &[target(r"C:\a.exe")], Some(4)));
        assert_eq!(
            names(&pins(&win, &s.bar_layout)),
            ["C:\\x.exe", "C:\\y.exe", "C:\\b.exe", "C:\\a.exe", "C:\\c.exe"]
        );

        // Dropping outside the widget (`None`) appends at the end.
        assert!(pin_at(&mut s, &win, &[target(r"C:\z.exe")], None));
        assert_eq!(
            names(&pins(&win, &s.bar_layout)),
            ["C:\\x.exe", "C:\\y.exe", "C:\\b.exe", "C:\\a.exe", "C:\\c.exe", "C:\\z.exe"]
        );

        // Empty widget at slot 0.
        let mut empty = Settings::default();
        assert!(pin_at(&mut empty, &[], &[target(r"C:\m.exe"), target(r"C:\n.exe")], Some(0)));
        assert_eq!(names(&pins(&[], &empty.bar_layout)), ["C:\\m.exe", "C:\\n.exe"]);
    }

    #[test]
    fn pin_app_handles_already_pinned_and_hidden_windows_pins() {
        let win = pin(r"C:\a.exe");
        let windows = [win.clone()];
        let mut s = Settings::default();
        let target_a = PinTarget {
            identity: Identity { exe_path: r"C:\a.exe".into(), aumid: "A.Id".into(), ..Default::default() },
            name: "A".into(),
            launch_target: r"C:\a.lnk".into(),
        };
        assert!(!pin_app(&mut s, &windows, &target_a));
        assert_eq!(pins(&windows, &s.bar_layout).len(), 1);

        assert!(unpin_app(&mut s, &windows, &target_a.identity));
        assert!(!is_pinned(&windows, &s.bar_layout, &target_a.identity));
        assert!(pins(&windows, &s.bar_layout).is_empty());

        assert!(pin_app(&mut s, &windows, &target_a));
        assert!(is_pinned(&windows, &s.bar_layout, &target_a.identity));
        assert_eq!(pins(&windows, &s.bar_layout).len(), 1);
    }

    #[test]
    fn pin_app_supports_store_apps_and_repinning_after_unpin() {
        let mut s = Settings::default();
        let store = PinTarget {
            identity: Identity { aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(), ..Default::default() },
            name: "Calculator".into(),
            launch_target: r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(),
        };
        assert!(pin_app(&mut s, &[], &store));
        assert!(!pin_app(&mut s, &[], &store));
        assert!(is_pinned(&[], &s.bar_layout, &store.identity));
        assert_eq!(pins(&[], &s.bar_layout).len(), 1);

        assert!(unpin_app(&mut s, &[], &store.identity));
        assert!(!is_pinned(&[], &s.bar_layout, &store.identity));
        assert!(pins(&[], &s.bar_layout).is_empty());

        assert!(pin_app(&mut s, &[], &store));
        assert!(is_pinned(&[], &s.bar_layout, &store.identity));
        assert_eq!(pins(&[], &s.bar_layout).len(), 1);
    }
}
