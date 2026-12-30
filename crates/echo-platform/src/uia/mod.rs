//! Windows UI Automation (UIA) server-side provider over [`echo_ui::A11yTree`].

mod patterns;
mod provider;

use std::sync::Arc;

use echo_ui::{
    A11yDiff, A11yItem, A11yTree, Point, PropertyChangeKind, Rect, StructureChangeKind, WidgetId, ROOT_ID,
};
use windows::core::{Result, BSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    IRawElementProviderSimple, StructureChangeType_ChildAdded, StructureChangeType_ChildRemoved,
    StructureChangeType_ChildrenInvalidated, StructureChangeType_ChildrenReordered, UiaClientsAreListening,
    UiaRaiseAutomationEvent, UiaRaiseAutomationPropertyChangedEvent, UiaRaiseStructureChangedEvent,
    UiaReturnRawElementProvider, UiaRootObjectId, UIA_AutomationFocusChangedEventId, UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId, UIA_NamePropertyId, UIA_RangeValueValuePropertyId,
    UIA_SelectionItemIsSelectedPropertyId, UIA_SelectionItem_ElementSelectedEventId,
    UIA_ToggleToggleStatePropertyId, UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_ValueValuePropertyId,
};

use patterns::{to_expand_state, to_toggle_state};
use provider::{provider_for_index, runtime_id_array, RootProvider};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollDelta {
    LargeDecrement,
    SmallDecrement,
    NoAmount,
    LargeIncrement,
    SmallIncrement,
}

#[derive(Clone, Debug, PartialEq)]
pub enum UiaAction {
    Invoke(WidgetId),
    Toggle(WidgetId),
    SetValue(WidgetId, String),
    SetRangeValue(WidgetId, f64),
    Expand(WidgetId),
    Collapse(WidgetId),
    Select(WidgetId),
    Scroll { id: WidgetId, horizontal: ScrollDelta, vertical: ScrollDelta },
    SetScrollPercent { id: WidgetId, horizontal: Option<f64>, vertical: Option<f64> },
    SetFocus(WidgetId),
}

pub trait UiaSource: Send + Sync {
    fn tree(&self) -> Arc<A11yTree>;
    fn client_to_screen(&self, logical: Rect) -> ScreenRect;
    fn screen_to_logical(&self, x: f64, y: f64) -> Point;
    fn dispatch(&self, action: UiaAction);
}

pub fn window_client_to_screen(hwnd: HWND, logical: Rect, scale: f32) -> ScreenRect {
    let scale = f64::from(if scale > 0.0 { scale } else { 1.0 });
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: `hwnd` is a valid window handle and `origin` is a valid out pointer.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut origin);
    }
    ScreenRect {
        left: f64::from(origin.x) + f64::from(logical.x) * scale,
        top: f64::from(origin.y) + f64::from(logical.y) * scale,
        width: f64::from(logical.w.max(0.0)) * scale,
        height: f64::from(logical.h.max(0.0)) * scale,
    }
}

pub fn window_screen_to_logical(hwnd: HWND, x: f64, y: f64, scale: f32) -> Point {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let mut pt = POINT { x: x.round() as i32, y: y.round() as i32 };
    // SAFETY: `hwnd` is a valid window handle and `pt` is a valid in/out pointer.
    unsafe {
        let _ = ScreenToClient(hwnd, &mut pt);
    }
    Point::new(pt.x as f32 / scale, pt.y as f32 / scale)
}

pub struct UiaWindow {
    hwnd: isize,
    source: Arc<dyn UiaSource>,
    root: IRawElementProviderSimple,
    last_tree: Arc<A11yTree>,
}

impl UiaWindow {
    pub fn new(hwnd: HWND, source: Arc<dyn UiaSource>) -> Self {
        let last_tree = source.tree();
        let hwnd_raw = hwnd.0 as isize;
        let root = IRawElementProviderSimple::from(RootProvider::new(source.clone(), hwnd_raw));
        UiaWindow { hwnd: hwnd_raw, source, root, last_tree }
    }

    pub fn root_provider(&self) -> &IRawElementProviderSimple {
        &self.root
    }

    /// Handles `WM_GETOBJECT` when `lparam` asks for the UIA root provider.
    pub fn on_get_object(&self, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        #[allow(clippy::unnecessary_cast)]
        let root_id = UiaRootObjectId as i32;
        if lparam.0 as i32 != root_id {
            return None;
        }
        // SAFETY: `self.hwnd` is the window receiving `WM_GETOBJECT` and `self.root` is a valid COM provider.
        let res = unsafe {
            UiaReturnRawElementProvider(HWND(self.hwnd as *mut _), wparam, lparam, Some(&self.root))
        };
        Some(res)
    }

    /// Releases UIA's cached provider references when the window is destroyed (`WM_DESTROY`).
    pub fn on_destroy(&self) {
        if self.hwnd == 0 {
            return;
        }
        // SAFETY: UIA contract requires calling `UiaReturnRawElementProvider(..., 0, 0, None)` on `WM_DESTROY`.
        unsafe {
            let _ = UiaReturnRawElementProvider(HWND(self.hwnd as *mut _), WPARAM(0), LPARAM(0), None);
        }
    }

    pub fn publish(&mut self, next_tree: Arc<A11yTree>) -> A11yDiff {
        let diff = A11yDiff::between(&self.last_tree, &next_tree);
        self.last_tree = next_tree;
        if !diff.is_empty() && clients_are_listening() {
            let _ = raise_events_from_diff(self.hwnd, &self.source, &self.last_tree, &diff);
        }
        diff
    }
}

pub fn clients_are_listening() -> bool {
    // SAFETY: plain query with no parameters.
    unsafe { UiaClientsAreListening().as_bool() }
}

fn provider_for_id(
    source: &Arc<dyn UiaSource>,
    hwnd: isize,
    tree: &A11yTree,
    id: WidgetId,
) -> Option<IRawElementProviderSimple> {
    let idx = tree.index_of(id)?;
    Some(provider_for_index(source, hwnd, tree, idx))
}

pub fn raise_events_from_diff(
    hwnd: isize,
    source: &Arc<dyn UiaSource>,
    tree: &A11yTree,
    diff: &A11yDiff,
) -> Result<()> {
    for sc in &diff.structure_changes {
        let Some(parent_provider) = provider_for_id(source, hwnd, tree, sc.parent) else {
            continue;
        };
        match sc.kind {
            StructureChangeKind::ChildAdded { .. } => {
                // SAFETY: `parent_provider` is valid and a null pointer with length 0 is permitted when no runtime ID is passed.
                unsafe {
                    UiaRaiseStructureChangedEvent(
                        Some(&parent_provider),
                        StructureChangeType_ChildAdded,
                        std::ptr::null_mut(),
                        0,
                    )?
                };
            }
            StructureChangeKind::ChildRemoved { child } => {
                let mut rid = runtime_id_array(child);
                // SAFETY: `parent_provider` and `rid` are valid for the duration of the call.
                unsafe {
                    UiaRaiseStructureChangedEvent(
                        Some(&parent_provider),
                        StructureChangeType_ChildRemoved,
                        rid.as_mut_ptr(),
                        rid.len() as i32,
                    )?
                };
            }
            StructureChangeKind::ChildrenInvalidated => {
                // SAFETY: `parent_provider` is valid and a null pointer with length 0 is permitted when no runtime ID is passed.
                unsafe {
                    UiaRaiseStructureChangedEvent(
                        Some(&parent_provider),
                        StructureChangeType_ChildrenInvalidated,
                        std::ptr::null_mut(),
                        0,
                    )?
                };
            }
            StructureChangeKind::ChildrenReordered => {
                // SAFETY: `parent_provider` is valid and a null pointer with length 0 is permitted when no runtime ID is passed.
                unsafe {
                    UiaRaiseStructureChangedEvent(
                        Some(&parent_provider),
                        StructureChangeType_ChildrenReordered,
                        std::ptr::null_mut(),
                        0,
                    )?
                };
            }
        }
    }

    for pc in &diff.property_changes {
        let Some(item) = tree.get(pc.id) else {
            continue;
        };
        let Some(provider) = provider_for_id(source, hwnd, tree, pc.id) else {
            continue;
        };
        raise_property_change(&provider, item, pc)?;
    }

    if let Some(focus) = diff.focus_changed {
        let target_id = focus.unwrap_or(ROOT_ID);
        if let Some(provider) = provider_for_id(source, hwnd, tree, target_id) {
            // SAFETY: `provider` is valid for the duration of the call.
            unsafe { UiaRaiseAutomationEvent(Some(&provider), UIA_AutomationFocusChangedEventId)? };
        }
    }

    Ok(())
}

fn raise_property_change(
    provider: &IRawElementProviderSimple,
    item: &A11yItem,
    pc: &echo_ui::PropertyChange,
) -> Result<()> {
    match &pc.kind {
        PropertyChangeKind::Name { old, new } => {
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_NamePropertyId,
                    &VARIANT::from(BSTR::from(old.as_str())),
                    &VARIANT::from(BSTR::from(new.as_str())),
                )?;
            }
        }
        PropertyChangeKind::Value { old, new } if item.supports_value() => {
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_ValueValuePropertyId,
                    &VARIANT::from(BSTR::from(old.as_deref().unwrap_or(""))),
                    &VARIANT::from(BSTR::from(new.as_deref().unwrap_or(""))),
                )?;
            }
        }
        PropertyChangeKind::Enabled { old, new } => {
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_IsEnabledPropertyId,
                    &VARIANT::from(*old),
                    &VARIANT::from(*new),
                )?;
            }
        }
        PropertyChangeKind::ToggleState { old, new } if item.supports_toggle() => {
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_ToggleToggleStatePropertyId,
                    &VARIANT::from(to_toggle_state(*old).0),
                    &VARIANT::from(to_toggle_state(*new).0),
                )?;
            }
        }
        PropertyChangeKind::Selected { old, new } if item.supports_selection_item() => {
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_SelectionItemIsSelectedPropertyId,
                    &VARIANT::from(*old),
                    &VARIANT::from(*new),
                )?;
                if *new && !*old {
                    UiaRaiseAutomationEvent(Some(provider), UIA_SelectionItem_ElementSelectedEventId)?;
                }
            }
        }
        PropertyChangeKind::Expanded { old, new } if item.supports_expand_collapse() => {
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_ExpandCollapseExpandCollapseStatePropertyId,
                    &VARIANT::from(to_expand_state(*old).0),
                    &VARIANT::from(to_expand_state(*new).0),
                )?;
            }
        }
        PropertyChangeKind::RangeValue { old, new } if item.supports_range_value() => {
            let old_v = old.map_or(VARIANT::default(), |(_, _, v)| VARIANT::from(f64::from(v)));
            let new_v = new.map_or(VARIANT::default(), |(_, _, v)| VARIANT::from(f64::from(v)));
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_RangeValueValuePropertyId,
                    &old_v,
                    &new_v,
                )?;
            }
        }
        PropertyChangeKind::Offscreen { old, new } => {
            // SAFETY: `provider` and both `VARIANT` values live for the duration of the call.
            unsafe {
                UiaRaiseAutomationPropertyChangedEvent(
                    Some(provider),
                    UIA_IsOffscreenPropertyId,
                    &VARIANT::from(*old),
                    &VARIANT::from(*new),
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::provider::NodeProvider;
    use super::*;
    use echo_core::textbox::TextBox;
    use echo_ui::{
        Input, ListState, RecordingCanvas, SelectState, Session, Size, SliderSpec, Theme, Ui,
    };
    use std::sync::Mutex;
    use windows::core::{w, Interface};
    use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement};
    use windows::Win32::UI::Accessibility::{
        ExpandCollapseState_Collapsed, IExpandCollapseProvider, IInvokeProvider, IRangeValueProvider,
        IRawElementProviderFragment, IRawElementProviderFragmentRoot, IScrollProvider, ISelectionItemProvider,
        IToggleProvider, IValueProvider, NavigateDirection_FirstChild, NavigateDirection_LastChild,
        NavigateDirection_NextSibling, NavigateDirection_Parent, ScrollAmount_LargeIncrement,
        ScrollAmount_NoAmount, ToggleState_On, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
        UIA_ControlTypePropertyId, UIA_ExpandCollapsePatternId, UIA_InvokePatternId, UIA_NamePropertyId,
        UIA_RangeValuePatternId, UIA_ScrollPatternId, UIA_SelectionItemPatternId, UIA_SliderControlTypeId,
        UIA_TogglePatternId, UIA_ValuePatternId,
    };

    struct MockSource {
        tree: Mutex<Arc<A11yTree>>,
        actions: Mutex<Vec<UiaAction>>,
        offset: (f64, f64),
        scale: f32,
    }

    impl MockSource {
        fn new(tree: A11yTree) -> Self {
            MockSource {
                tree: Mutex::new(Arc::new(tree)),
                actions: Mutex::new(Vec::new()),
                offset: (100.0, 50.0),
                scale: 2.0,
            }
        }

        fn set_tree(&self, tree: A11yTree) {
            *self.tree.lock().unwrap() = Arc::new(tree);
        }

        fn take_actions(&self) -> Vec<UiaAction> {
            std::mem::take(&mut *self.actions.lock().unwrap())
        }
    }

    impl UiaSource for MockSource {
        fn tree(&self) -> Arc<A11yTree> {
            self.tree.lock().unwrap().clone()
        }

        fn client_to_screen(&self, logical: Rect) -> ScreenRect {
            let s = f64::from(self.scale);
            ScreenRect {
                left: self.offset.0 + f64::from(logical.x) * s,
                top: self.offset.1 + f64::from(logical.y) * s,
                width: f64::from(logical.w) * s,
                height: f64::from(logical.h) * s,
            }
        }

        fn screen_to_logical(&self, x: f64, y: f64) -> Point {
            let s = f64::from(self.scale);
            Point::new(((x - self.offset.0) / s) as f32, ((y - self.offset.1) / s) as f32)
        }

        fn dispatch(&self, action: UiaAction) {
            self.actions.lock().unwrap().push(action);
        }
    }

    fn build_sample_tree() -> (A11yTree, WidgetId) {
        let mut s = Session::new();
        let mut canvas = RecordingCanvas::new();
        let mut tb = TextBox::from_text("Echo");
        let mut sel = SelectState::default();
        let mut list = ListState { selected: Some(0), ..ListState::default() };
        let bounds = Rect::new(0.0, 0.0, 400.0, 400.0);

        let view = |ui: &mut Ui<'_, ()>| {
            ui.button("Save", ());
            ui.toggle("Auto", true, ());
            ui.slider("Volume", 40.0, SliderSpec::PERCENT);
            ui.text_field("Prompt", &mut tb, "Ask");
            ui.select("Language", &["English", "Ukrainian"], 0, &mut sel);
            ui.radio_group("Speed", &["Slow", "Fast"], 1, |_| ());
            let area = ui.alloc(Size::FILL, Size::Fixed(80.0));
            ui.list("History", area, &mut list, 4, |i| format!("Chat {i}"));
        };

        s.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, view);
        let save_id = s.frame().hits.iter().find(|h| h.name == "Save").unwrap().id;
        s.interaction.set_focus(Some(save_id));
        let tree = A11yTree::build(s.frame(), s.interaction.focus(), "EchoWindow");
        (tree, save_id)
    }

    #[test]
    fn root_and_fragment_navigation_hit_test_and_focus_work_without_hwnd() {
        let (tree, save_id) = build_sample_tree();
        let save_rect = tree.get(save_id).unwrap().rect;
        let source: Arc<dyn UiaSource> = Arc::new(MockSource::new(tree));
        let root_simple = IRawElementProviderSimple::from(RootProvider::new(source.clone(), 0));
        let root_frag: IRawElementProviderFragment = root_simple.cast().unwrap();
        let root: IRawElementProviderFragmentRoot = root_simple.cast().unwrap();

        // SAFETY: calling our own in-process COM provider methods.
        unsafe {
            let name = root_simple.GetPropertyValue(UIA_NamePropertyId).unwrap();
            assert_eq!(BSTR::try_from(&name).unwrap().to_string(), "EchoWindow");

            let first = root_frag.Navigate(NavigateDirection_FirstChild).unwrap();
            let first_simple: IRawElementProviderSimple = first.cast().unwrap();
            assert_eq!(
                BSTR::try_from(&first_simple.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap().to_string(),
                "Save"
            );
            assert_eq!(
                i32::try_from(&first_simple.GetPropertyValue(UIA_ControlTypePropertyId).unwrap()).unwrap(),
                UIA_ButtonControlTypeId.0
            );

            let parent = first.Navigate(NavigateDirection_Parent).unwrap();
            let parent_simple: IRawElementProviderSimple = parent.cast().unwrap();
            assert_eq!(
                BSTR::try_from(&parent_simple.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap().to_string(),
                "EchoWindow"
            );

            let second = first.Navigate(NavigateDirection_NextSibling).unwrap();
            let second_simple: IRawElementProviderSimple = second.cast().unwrap();
            assert_eq!(
                BSTR::try_from(&second_simple.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap().to_string(),
                "Auto"
            );
            assert_eq!(
                i32::try_from(&second_simple.GetPropertyValue(UIA_ControlTypePropertyId).unwrap()).unwrap(),
                UIA_CheckBoxControlTypeId.0
            );

            let last = root_frag.Navigate(NavigateDirection_LastChild).unwrap();
            let last_simple: IRawElementProviderSimple = last.cast().unwrap();
            assert_eq!(
                BSTR::try_from(&last_simple.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap().to_string(),
                "History"
            );

            // RuntimeId SAFEARRAY contains [UiaAppendRuntimeId, hi, lo].
            let psa = first.GetRuntimeId().unwrap();
            assert!(!psa.is_null());
            let mut parts = [0i32; 3];
            for (i, slot) in parts.iter_mut().enumerate() {
                let idx = i as i32;
                SafeArrayGetElement(psa, &idx, (slot as *mut i32).cast()).unwrap();
            }
            SafeArrayDestroy(psa).unwrap();
            assert_eq!(parts, runtime_id_array(save_id));

            // Hit test with 2x scale + (100, 50) window offset.
            let cx = 100.0 + f64::from(save_rect.center().x) * 2.0;
            let cy = 50.0 + f64::from(save_rect.center().y) * 2.0;
            let hit_simple: IRawElementProviderSimple = root.ElementProviderFromPoint(cx, cy).unwrap().cast().unwrap();
            assert_eq!(
                BSTR::try_from(&hit_simple.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap().to_string(),
                "Save"
            );

            let focused_simple: IRawElementProviderSimple = root.GetFocus().unwrap().cast().unwrap();
            assert_eq!(
                BSTR::try_from(&focused_simple.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap().to_string(),
                "Save"
            );
        }
    }

    #[test]
    fn all_seven_patterns_dispatch_actions_and_report_state() {
        let (tree, save_id) = build_sample_tree();
        let find_id = |t: &A11yTree, name: &str| t.nodes.iter().find(|n| n.name == name).unwrap().id;
        let auto_id = find_id(&tree, "Auto");
        let vol_id = find_id(&tree, "Volume");
        let prompt_id = find_id(&tree, "Prompt");
        let lang_id = find_id(&tree, "Language");
        let slow_id = find_id(&tree, "Slow");
        let list_id = find_id(&tree, "History");

        let mock = Arc::new(MockSource::new(tree));
        let source: Arc<dyn UiaSource> = mock.clone();
        let node = |id: WidgetId| IRawElementProviderSimple::from(NodeProvider::new(source.clone(), 0, id));

        // SAFETY: exercising our own COM providers directly.
        unsafe {
            // 1. Invoke
            let save_p = node(save_id);
            let invoke: IInvokeProvider = save_p.GetPatternProvider(UIA_InvokePatternId).unwrap().cast().unwrap();
            invoke.Invoke().unwrap();
            assert!(save_p.GetPatternProvider(UIA_TogglePatternId).is_err());

            // 2. Toggle
            let auto_p = node(auto_id);
            let toggle: IToggleProvider = auto_p.GetPatternProvider(UIA_TogglePatternId).unwrap().cast().unwrap();
            assert_eq!(toggle.ToggleState().unwrap(), ToggleState_On);
            toggle.Toggle().unwrap();

            // 3. Value
            let prompt_p = node(prompt_id);
            let val_p: IValueProvider = prompt_p.GetPatternProvider(UIA_ValuePatternId).unwrap().cast().unwrap();
            assert_eq!(val_p.Value().unwrap().to_string(), "Echo");
            assert!(!val_p.IsReadOnly().unwrap().as_bool());
            val_p.SetValue(w!("Hello")).unwrap();

            // 4. RangeValue
            let vol_p = node(vol_id);
            assert_eq!(
                i32::try_from(&vol_p.GetPropertyValue(UIA_ControlTypePropertyId).unwrap()).unwrap(),
                UIA_SliderControlTypeId.0
            );
            let range_p: IRangeValueProvider = vol_p.GetPatternProvider(UIA_RangeValuePatternId).unwrap().cast().unwrap();
            assert_eq!(range_p.Minimum().unwrap(), 0.0);
            assert_eq!(range_p.Maximum().unwrap(), 100.0);
            assert_eq!(range_p.Value().unwrap(), 40.0);
            assert!(range_p.SetValue(150.0).is_err());
            range_p.SetValue(75.0).unwrap();

            // 5. ExpandCollapse
            let lang_p = node(lang_id);
            let exp_p: IExpandCollapseProvider =
                lang_p.GetPatternProvider(UIA_ExpandCollapsePatternId).unwrap().cast().unwrap();
            assert_eq!(exp_p.ExpandCollapseState().unwrap(), ExpandCollapseState_Collapsed);
            exp_p.Expand().unwrap();
            exp_p.Collapse().unwrap();

            // 6. SelectionItem
            let slow_p = node(slow_id);
            let sel_p: ISelectionItemProvider =
                slow_p.GetPatternProvider(UIA_SelectionItemPatternId).unwrap().cast().unwrap();
            assert!(!sel_p.IsSelected().unwrap().as_bool());
            let container = sel_p.SelectionContainer().unwrap();
            assert_eq!(
                BSTR::try_from(&container.GetPropertyValue(UIA_NamePropertyId).unwrap()).unwrap().to_string(),
                "Speed"
            );
            sel_p.Select().unwrap();

            // 7. Scroll
            let list_p = node(list_id);
            let scroll_p: IScrollProvider = list_p.GetPatternProvider(UIA_ScrollPatternId).unwrap().cast().unwrap();
            assert!(scroll_p.VerticallyScrollable().unwrap().as_bool());
            assert!(!scroll_p.HorizontallyScrollable().unwrap().as_bool());
            assert!(scroll_p.SetScrollPercent(50.0, 0.0).is_err());
            scroll_p.Scroll(ScrollAmount_NoAmount, ScrollAmount_LargeIncrement).unwrap();
            scroll_p.SetScrollPercent(-1.0, 50.0).unwrap();
        }

        assert_eq!(
            mock.take_actions(),
            vec![
                UiaAction::Invoke(save_id),
                UiaAction::Toggle(auto_id),
                UiaAction::SetValue(prompt_id, "Hello".to_string()),
                UiaAction::SetRangeValue(vol_id, 75.0),
                UiaAction::Expand(lang_id),
                UiaAction::Collapse(lang_id),
                UiaAction::Select(slow_id),
                UiaAction::Scroll {
                    id: list_id,
                    horizontal: ScrollDelta::NoAmount,
                    vertical: ScrollDelta::LargeIncrement,
                },
                UiaAction::SetScrollPercent { id: list_id, horizontal: None, vertical: Some(50.0) },
            ]
        );
    }

    #[test]
    fn publish_produces_empty_diff_when_unchanged_and_tracks_changes() {
        let (t1, save_id) = build_sample_tree();
        let mock = Arc::new(MockSource::new(t1.clone()));
        let mut win = UiaWindow::new(HWND::default(), mock.clone());

        assert!(win.publish(Arc::new(t1)).is_empty());

        let mut s = Session::new();
        let mut canvas = RecordingCanvas::new();
        let mut tb = TextBox::from_text("Echo");
        let mut sel = SelectState::default();
        let mut list = ListState { selected: Some(0), ..ListState::default() };
        let bounds = Rect::new(0.0, 0.0, 400.0, 400.0);
        s.paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], bounds, |ui| {
            ui.button("Save", ());
            ui.toggle("Auto", false, ());
            ui.slider("Volume", 40.0, SliderSpec::PERCENT);
            ui.text_field("Prompt", &mut tb, "Ask");
            ui.select("Language", &["English", "Ukrainian"], 0, &mut sel);
            ui.radio_group("Speed", &["Slow", "Fast"], 1, |_| ());
            let area = ui.alloc(Size::FILL, Size::Fixed(80.0));
            ui.list("History", area, &mut list, 4, |i| format!("Chat {i}"));
        });
        let auto_id = s.frame().hits.iter().find(|h| h.name == "Auto").unwrap().id;
        s.interaction.set_focus(Some(auto_id));
        let t2 = Arc::new(A11yTree::build(s.frame(), s.interaction.focus(), "EchoWindow"));
        mock.set_tree((*t2).clone());

        let diff = win.publish(t2);
        assert_eq!(diff.focus_changed, Some(Some(auto_id)));
        assert_ne!(save_id, auto_id);
        assert_eq!(diff.property_changes.len(), 1);
    }
}
