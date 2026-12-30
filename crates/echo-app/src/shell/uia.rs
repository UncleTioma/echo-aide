//! Gives our windows to screen readers: the last painted frame as a UI Automation tree.
//! Acting on an element is a click at its centre, so it goes the same way as the mouse.

use echo_gfx::windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::WindowsAndMessaging::{PostMessageW, WM_APP, WM_LBUTTONDOWN, WM_LBUTTONUP},
};
use echo_platform::uia::{
    window_client_to_screen, window_screen_to_logical, ScreenRect, UiaAction, UiaSource, UiaWindow,
};
use echo_ui::{A11yItem, A11yTree, Point, Rect, Role, Session, WidgetId};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

/// Posted to a window with a result list: make the row at this point the selected one.
pub const SELECT_ROW: u32 = WM_APP + 81;
const WM_MOUSELEAVE: u32 = 0x02a3;

/// What differs between the windows when a screen reader acts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Behaviour {
    /// The window tracks the pointer: tell it that it left again.
    pub leave: bool,
    /// Selecting a list row only selects it ([`SELECT_ROW`]).
    pub select_rows: bool,
    /// Focusing a text field clicks it, as the field takes the keyboard that way.
    pub focus_fields: bool,
}

/// What a request from a screen reader comes to; points are logical px.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Click(Point),
    Select(Point),
}

fn plan(action: &UiaAction, item: &A11yItem, how: Behaviour) -> Option<Act> {
    let rect = item.visible_rect();
    if item.offscreen || !item.enabled {
        return None;
    }
    let centre = Point::new(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    let row = how.select_rows && item.role == Role::ListItem;
    match action {
        UiaAction::Invoke(_) | UiaAction::Toggle(_) => Some(Act::Click(centre)),
        UiaAction::Select(_) if row => Some(Act::Select(centre)),
        UiaAction::Select(_) => Some(Act::Click(centre)),
        // Never close what is already as asked.
        UiaAction::Expand(_) => (item.expanded != Some(true)).then_some(Act::Click(centre)),
        UiaAction::Collapse(_) => (item.expanded != Some(false)).then_some(Act::Click(centre)),
        UiaAction::SetFocus(_) if row => Some(Act::Select(centre)),
        UiaAction::SetFocus(_) if how.focus_fields && item.role == Role::Edit => Some(Act::Click(centre)),
        // A slider takes the value of where it is clicked; its knob is 14 px wide.
        UiaAction::SetRangeValue(_, value) if item.role == Role::Slider => {
            let (min, max, _) = item.range?;
            let share = if max > min { ((*value as f32 - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 };
            Some(Act::Click(Point::new(item.rect.x + 7.0 + share * (item.rect.w - 14.0).max(0.0), centre.y)))
        }
        // Text and scrolling stay with the keyboard.
        _ => None,
    }
}

struct Source {
    hwnd: isize,
    how: Behaviour,
    /// The tree of the last paint and the window's scale.
    state: Mutex<(Arc<A11yTree>, f32)>,
}

impl Source {
    fn state(&self) -> (Arc<A11yTree>, f32) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        (state.0.clone(), state.1)
    }

    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn post(&self, message: u32, at: LPARAM) {
        // SAFETY: posting to our own window; a destroyed handle only makes the call fail.
        let _ = unsafe { PostMessageW(Some(self.hwnd()), message, WPARAM(0), at) };
    }
}

/// Client pixels of a logical point, packed as a mouse message wants them.
fn click_point(at: Point, scale: f32) -> LPARAM {
    let x = (at.x * scale).round() as i32;
    let y = (at.y * scale).round() as i32;
    LPARAM(((y as u32) << 16 | (x as u32 & 0xffff)) as isize)
}

impl UiaSource for Source {
    fn tree(&self) -> Arc<A11yTree> {
        self.state().0
    }

    fn client_to_screen(&self, logical: Rect) -> ScreenRect {
        window_client_to_screen(self.hwnd(), logical, self.state().1)
    }

    fn screen_to_logical(&self, x: f64, y: f64) -> Point {
        window_screen_to_logical(self.hwnd(), x, y, self.state().1)
    }

    fn dispatch(&self, action: UiaAction) {
        let id: WidgetId = match &action {
            UiaAction::Invoke(id)
            | UiaAction::Toggle(id)
            | UiaAction::Select(id)
            | UiaAction::Expand(id)
            | UiaAction::Collapse(id)
            | UiaAction::SetFocus(id)
            | UiaAction::SetValue(id, _)
            | UiaAction::SetRangeValue(id, _)
            | UiaAction::Scroll { id, .. }
            | UiaAction::SetScrollPercent { id, .. } => *id,
        };
        let (tree, scale) = self.state();
        match tree.get(id).and_then(|item| plan(&action, item, self.how)) {
            Some(Act::Click(at)) => {
                self.post(WM_LBUTTONDOWN, click_point(at, scale));
                self.post(WM_LBUTTONUP, click_point(at, scale));
                if self.how.leave {
                    self.post(WM_MOUSELEAVE, LPARAM(0));
                }
            }
            Some(Act::Select(at)) => self.post(SELECT_ROW, click_point(at, scale)),
            None => {}
        }
    }
}

struct Attached {
    source: Arc<Source>,
    window: UiaWindow,
}

thread_local! {
    static WINDOWS: RefCell<HashMap<isize, Rc<RefCell<Attached>>>> = RefCell::new(HashMap::new());
}

fn attached(hwnd: HWND) -> Option<Rc<RefCell<Attached>>> {
    WINDOWS.with(|w| w.borrow().get(&(hwnd.0 as isize)).cloned())
}

/// Call after each paint of the window `hwnd`.
pub fn publish<A: Clone>(hwnd: HWND, session: &Session<A>, scale: f32, name: &str) {
    let tree = A11yTree::build(session.frame(), session.interaction.focus(), name);
    publish_tree(hwnd, tree, scale, Behaviour::default());
}

/// Whether there is anything new to tell.
fn changed(old: (&A11yTree, f32), new: (&A11yTree, f32)) -> bool {
    old.1 != new.1 || old.0 != new.0
}

/// The same for a window made of several pictures.
pub fn publish_tree(hwnd: HWND, tree: A11yTree, scale: f32, how: Behaviour) {
    let tree = Arc::new(tree);
    let key = hwnd.0 as isize;
    let entry = attached(hwnd).unwrap_or_else(|| {
        echo_platform::overlay::set_uia(get_object, remove);
        let source = Arc::new(Source { hwnd: key, how, state: Mutex::new((tree.clone(), scale)) });
        let window = UiaWindow::new(hwnd, source.clone());
        let entry = Rc::new(RefCell::new(Attached { source, window }));
        WINDOWS.with(|w| w.borrow_mut().insert(key, entry.clone()));
        entry
    });
    // A reader may call back into the window while events are raised: skip, never panic.
    if let Ok(mut a) = entry.try_borrow_mut() {
        let (old, old_scale) = a.source.state();
        if changed((&old, old_scale), (&tree, scale)) {
            *a.source.state.lock().unwrap_or_else(PoisonError::into_inner) = (tree.clone(), scale);
            a.window.publish(tree);
        }
    };
}

/// For `WM_GETOBJECT`.
pub fn get_object(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let entry = attached(hwnd)?;
    let window = entry.try_borrow().ok()?;
    let result = window.window.on_get_object(wp, lp);
    drop(window);
    result
}

/// For `WM_DESTROY`.
pub fn remove(hwnd: HWND) {
    let Some(entry) = WINDOWS.with(|w| w.borrow_mut().remove(&(hwnd.0 as isize))) else { return };
    if let Ok(a) = entry.try_borrow() {
        a.window.on_destroy();
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::Frame;

    #[test]
    fn the_click_lands_in_the_middle_in_window_pixels() {
        let mut item = slider();
        item.rect = Rect::new(10.0, 20.0, 20.0, 10.0);
        let Some(Act::Click(at)) = plan(&UiaAction::Invoke(item.id), &item, Behaviour::default()) else {
            panic!("no click");
        };
        assert_eq!(click_point(at, 2.0).0, (50 << 16) | 40);
    }

    fn slider() -> A11yItem {
        let mut frame = Frame::<()> { bounds: Rect::new(0.0, 0.0, 200.0, 100.0), ..Frame::default() };
        frame.a11y_nodes.push(echo_ui::A11yNode {
            id: WidgetId(7),
            parent: None,
            role: Role::Slider,
            name: "Volume".into(),
            value: Some("10".into()),
            rect: Rect::new(20.0, 10.0, 114.0, 20.0),
            focusable: true,
            enabled: true,
            checked: None,
            selected: false,
            expanded: None,
            range: Some((0.0, 100.0, 10.0)),
            password: false,
        });
        A11yTree::build(&frame, None, "").get(WidgetId(7)).cloned().expect("slider")
    }

    #[test]
    fn a_range_value_is_a_click_at_that_place() {
        let item = slider();
        let how = Behaviour::default();
        let at = |v| plan(&UiaAction::SetRangeValue(item.id, v), &item, how);
        assert_eq!(at(0.0), Some(Act::Click(Point::new(27.0, 20.0))));
        assert_eq!(at(50.0), Some(Act::Click(Point::new(77.0, 20.0))));
        assert_eq!(at(500.0), Some(Act::Click(Point::new(127.0, 20.0))));
    }

    #[test]
    fn expanding_an_open_popup_does_not_close_it() {
        let mut item = slider();
        item.expanded = Some(true);
        let how = Behaviour::default();
        assert_eq!(plan(&UiaAction::Expand(item.id), &item, how), None);
        assert!(plan(&UiaAction::Collapse(item.id), &item, how).is_some());
    }

    #[test]
    fn selecting_a_result_row_does_not_open_it() {
        let mut item = slider();
        item.role = Role::ListItem;
        let how = Behaviour { select_rows: true, ..Behaviour::default() };
        assert!(matches!(plan(&UiaAction::Select(item.id), &item, how), Some(Act::Select(_))));
        assert!(matches!(plan(&UiaAction::Invoke(item.id), &item, how), Some(Act::Click(_))));
    }

    #[test]
    fn the_same_tree_is_not_published_twice() {
        let a = A11yTree::empty(Rect::new(0.0, 0.0, 10.0, 10.0), "Echo");
        let b = A11yTree::empty(Rect::new(0.0, 0.0, 10.0, 10.0), "Echo bar");
        assert!(!changed((&a, 1.0), (&a.clone(), 1.0)));
        assert!(changed((&a, 1.0), (&b, 1.0)));
        assert!(changed((&a, 1.0), (&a, 2.0)));
    }
}
