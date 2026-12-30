//! `IRawElementProviderSimple`, `IRawElementProviderFragment`, and `IRawElementProviderFragmentRoot`
//! over [`echo_ui::A11yTree`].

use std::sync::Arc;

use echo_ui::{A11yItem, A11yTree, Role, WidgetId, ROOT_ID};
use windows::core::{implement, Error, IUnknown, Interface, Result, BSTR, HRESULT};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::{
    IRawElementProviderFragment, IRawElementProviderFragmentRoot, IRawElementProviderFragmentRoot_Impl,
    IRawElementProviderFragment_Impl, IRawElementProviderSimple, IRawElementProviderSimple_Impl, NavigateDirection,
    NavigateDirection_FirstChild, NavigateDirection_LastChild, NavigateDirection_NextSibling, NavigateDirection_Parent,
    NavigateDirection_PreviousSibling, ProviderOptions, ProviderOptions_ServerSideProvider, UIA_AutomationIdPropertyId,
    UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_ExpandCollapseExpandCollapseStatePropertyId, UIA_ExpandCollapsePatternId,
    UIA_FrameworkIdPropertyId, UIA_GroupControlTypeId, UIA_HasKeyboardFocusPropertyId, UIA_HyperlinkControlTypeId,
    UIA_ImageControlTypeId, UIA_InvokePatternId, UIA_IsContentElementPropertyId, UIA_IsControlElementPropertyId,
    UIA_IsDialogPropertyId, UIA_IsEnabledPropertyId, UIA_IsKeyboardFocusablePropertyId, UIA_IsOffscreenPropertyId,
    UIA_IsPasswordPropertyId, UIA_ListControlTypeId, UIA_ListItemControlTypeId, UIA_MenuControlTypeId,
    UIA_MenuItemControlTypeId, UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_ProcessIdPropertyId,
    UIA_ProgressBarControlTypeId, UIA_RadioButtonControlTypeId, UIA_RangeValueIsReadOnlyPropertyId,
    UIA_RangeValueMaximumPropertyId, UIA_RangeValueMinimumPropertyId, UIA_RangeValuePatternId,
    UIA_RangeValueValuePropertyId, UIA_ScrollPatternId, UIA_SelectionItemIsSelectedPropertyId,
    UIA_SelectionItemPatternId, UIA_SliderControlTypeId, UIA_TabControlTypeId, UIA_TabItemControlTypeId,
    UIA_TextControlTypeId, UIA_TogglePatternId, UIA_ToggleToggleStatePropertyId, UIA_ToolTipControlTypeId,
    UIA_ValueIsReadOnlyPropertyId, UIA_ValuePatternId, UIA_ValueValuePropertyId, UiaAppendRuntimeId,
    UiaHostProviderFromHwnd, UiaRect, UIA_CONTROLTYPE_ID, UIA_PATTERN_ID, UIA_PROPERTY_ID,
};

use super::patterns::{
    to_expand_state, to_toggle_state, ExpandCollapsePattern, InvokePattern, RangeValuePattern, ScrollPattern,
    SelectionItemPattern, TogglePattern, ValuePattern,
};
use super::{UiaAction, UiaSource};

pub(crate) const UIA_ELEMENT_NOT_AVAILABLE: HRESULT = HRESULT(0x8004_0201_u32 as i32);

pub(crate) fn runtime_id_array(id: WidgetId) -> [i32; 3] {
    #[allow(clippy::unnecessary_cast)]
    let append = UiaAppendRuntimeId as i32;
    [append, (id.0 >> 32) as i32, id.0 as i32]
}

fn make_runtime_id(id: WidgetId) -> Result<*mut SAFEARRAY> {
    let parts = runtime_id_array(id);
    // SAFETY: allocates a 1D VT_I4 SAFEARRAY and writes `parts` into it; freed on error.
    unsafe {
        let psa = SafeArrayCreateVector(VT_I4, 0, parts.len() as u32);
        if psa.is_null() {
            return Err(Error::from_thread());
        }
        for (i, val) in parts.iter().enumerate() {
            let idx = i as i32;
            if let Err(e) = SafeArrayPutElement(psa, &idx, (val as *const i32).cast()) {
                let _ = SafeArrayDestroy(psa);
                return Err(e);
            }
        }
        Ok(psa)
    }
}

pub(crate) fn provider_for_index(
    source: &Arc<dyn UiaSource>,
    hwnd: isize,
    tree: &A11yTree,
    idx: usize,
) -> IRawElementProviderSimple {
    if idx == 0 {
        IRawElementProviderSimple::from(RootProvider { source: source.clone(), hwnd })
    } else {
        IRawElementProviderSimple::from(NodeProvider::new(source.clone(), hwnd, tree.nodes[idx].id))
    }
}

fn fragment_for_index(
    source: &Arc<dyn UiaSource>,
    hwnd: isize,
    tree: &A11yTree,
    idx: usize,
) -> IRawElementProviderFragment {
    if idx == 0 {
        IRawElementProviderFragment::from(RootProvider { source: source.clone(), hwnd })
    } else {
        IRawElementProviderFragment::from(NodeProvider::new(source.clone(), hwnd, tree.nodes[idx].id))
    }
}

fn control_type(tree: &A11yTree, item: &A11yItem) -> UIA_CONTROLTYPE_ID {
    match item.role {
        Role::Button => UIA_ButtonControlTypeId,
        Role::Switch | Role::CheckBox => UIA_CheckBoxControlTypeId,
        Role::Radio => UIA_RadioButtonControlTypeId,
        Role::Text => UIA_TextControlTypeId,
        Role::Link => UIA_HyperlinkControlTypeId,
        Role::Group => {
            let has_tabs = item.children.iter().any(|&c| tree.nodes[c].role == Role::Tab);
            if has_tabs {
                UIA_TabControlTypeId
            } else {
                UIA_GroupControlTypeId
            }
        }
        Role::List => UIA_ListControlTypeId,
        Role::ListItem => UIA_ListItemControlTypeId,
        Role::Slider => UIA_SliderControlTypeId,
        Role::Edit => UIA_EditControlTypeId,
        Role::Tab => UIA_TabItemControlTypeId,
        Role::Pane | Role::Dialog => UIA_PaneControlTypeId,
        Role::Image => UIA_ImageControlTypeId,
        Role::ProgressBar => UIA_ProgressBarControlTypeId,
        Role::Menu => UIA_MenuControlTypeId,
        Role::MenuItem => UIA_MenuItemControlTypeId,
        Role::ComboBox => UIA_ComboBoxControlTypeId,
        Role::ToolTip => UIA_ToolTipControlTypeId,
    }
}

fn pattern_provider(
    source: &Arc<dyn UiaSource>,
    hwnd: isize,
    item: &A11yItem,
    patternid: UIA_PATTERN_ID,
) -> Result<IUnknown> {
    let id = item.id;
    match patternid {
        p if p == UIA_InvokePatternId && item.supports_invoke() => {
            windows::Win32::UI::Accessibility::IInvokeProvider::from(InvokePattern { source: source.clone(), id })
                .cast()
        }
        p if p == UIA_TogglePatternId && item.supports_toggle() => {
            windows::Win32::UI::Accessibility::IToggleProvider::from(TogglePattern { source: source.clone(), id })
                .cast()
        }
        p if p == UIA_ValuePatternId && item.supports_value() => {
            windows::Win32::UI::Accessibility::IValueProvider::from(ValuePattern { source: source.clone(), id }).cast()
        }
        p if p == UIA_RangeValuePatternId && item.supports_range_value() => {
            windows::Win32::UI::Accessibility::IRangeValueProvider::from(RangeValuePattern {
                source: source.clone(),
                id,
            })
            .cast()
        }
        p if p == UIA_ExpandCollapsePatternId && item.supports_expand_collapse() => {
            windows::Win32::UI::Accessibility::IExpandCollapseProvider::from(ExpandCollapsePattern {
                source: source.clone(),
                id,
            })
            .cast()
        }
        p if p == UIA_SelectionItemPatternId && item.supports_selection_item() => {
            windows::Win32::UI::Accessibility::ISelectionItemProvider::from(SelectionItemPattern {
                source: source.clone(),
                hwnd,
                id,
            })
            .cast()
        }
        p if p == UIA_ScrollPatternId && item.supports_scroll() => {
            windows::Win32::UI::Accessibility::IScrollProvider::from(ScrollPattern { source: source.clone(), id })
                .cast()
        }
        _ => Err(Error::empty()),
    }
}

fn property_value(tree: &A11yTree, item: &A11yItem, propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
    match propertyid {
        p if p == UIA_ControlTypePropertyId => Ok(VARIANT::from(control_type(tree, item).0)),
        p if p == UIA_NamePropertyId => Ok(VARIANT::from(BSTR::from(item.name.as_str()))),
        p if p == UIA_AutomationIdPropertyId => Ok(VARIANT::from(BSTR::from(item.automation_id.as_str()))),
        p if p == UIA_IsEnabledPropertyId => Ok(VARIANT::from(item.enabled)),
        p if p == UIA_IsKeyboardFocusablePropertyId => Ok(VARIANT::from(item.focusable && item.enabled)),
        p if p == UIA_HasKeyboardFocusPropertyId => Ok(VARIANT::from(item.focused)),
        p if p == UIA_IsOffscreenPropertyId => Ok(VARIANT::from(item.offscreen)),
        p if p == UIA_IsPasswordPropertyId => Ok(VARIANT::from(item.password)),
        p if p == UIA_IsControlElementPropertyId => Ok(VARIANT::from(true)),
        p if p == UIA_IsContentElementPropertyId => Ok(VARIANT::from(item.role != Role::ToolTip)),
        p if p == UIA_ProcessIdPropertyId => Ok(VARIANT::from(std::process::id() as i32)),
        p if p == UIA_FrameworkIdPropertyId => Ok(VARIANT::from(BSTR::from("Echo"))),
        p if p == UIA_IsDialogPropertyId && item.role == Role::Dialog => Ok(VARIANT::from(true)),
        p if p == UIA_ValueValuePropertyId && item.supports_value() => {
            Ok(VARIANT::from(BSTR::from(item.value.as_deref().unwrap_or(""))))
        }
        p if p == UIA_ValueIsReadOnlyPropertyId && item.supports_value() => Ok(VARIANT::from(item.is_value_readonly())),
        p if p == UIA_RangeValueValuePropertyId => {
            if let Some((_, _, now)) = item.range {
                Ok(VARIANT::from(f64::from(now)))
            } else {
                Ok(VARIANT::default())
            }
        }
        p if p == UIA_RangeValueMinimumPropertyId => {
            if let Some((min, _, _)) = item.range {
                Ok(VARIANT::from(f64::from(min)))
            } else {
                Ok(VARIANT::default())
            }
        }
        p if p == UIA_RangeValueMaximumPropertyId => {
            if let Some((_, max, _)) = item.range {
                Ok(VARIANT::from(f64::from(max)))
            } else {
                Ok(VARIANT::default())
            }
        }
        p if p == UIA_RangeValueIsReadOnlyPropertyId && item.supports_range_value() => {
            Ok(VARIANT::from(item.is_range_readonly()))
        }
        p if p == UIA_ToggleToggleStatePropertyId && item.supports_toggle() => {
            Ok(VARIANT::from(to_toggle_state(item.checked).0))
        }
        p if p == UIA_ExpandCollapseExpandCollapseStatePropertyId && item.supports_expand_collapse() => {
            Ok(VARIANT::from(to_expand_state(item.expanded).0))
        }
        p if p == UIA_SelectionItemIsSelectedPropertyId && item.supports_selection_item() => {
            Ok(VARIANT::from(item.selected))
        }
        _ => Ok(VARIANT::default()),
    }
}

fn navigate_item(
    source: &Arc<dyn UiaSource>,
    hwnd: isize,
    tree: &A11yTree,
    item: &A11yItem,
    direction: NavigateDirection,
) -> Result<IRawElementProviderFragment> {
    let target = match direction {
        d if d == NavigateDirection_Parent => item.parent,
        d if d == NavigateDirection_FirstChild => item.children.first().copied(),
        d if d == NavigateDirection_LastChild => item.children.last().copied(),
        d if d == NavigateDirection_NextSibling => item.next_sibling,
        d if d == NavigateDirection_PreviousSibling => item.prev_sibling,
        _ => None,
    };
    match target {
        Some(idx) => Ok(fragment_for_index(source, hwnd, tree, idx)),
        None => Err(Error::empty()),
    }
}

fn bounding_rect(source: &Arc<dyn UiaSource>, item: &A11yItem) -> UiaRect {
    let r = source.client_to_screen(item.visible_rect());
    UiaRect { left: r.left, top: r.top, width: r.width, height: r.height }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment, IRawElementProviderFragmentRoot)]
pub(crate) struct RootProvider {
    pub source: Arc<dyn UiaSource>,
    pub hwnd: isize,
}

impl RootProvider {
    pub(crate) fn new(source: Arc<dyn UiaSource>, hwnd: isize) -> Self {
        RootProvider { source, hwnd }
    }
}

impl IRawElementProviderSimple_Impl for RootProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
        let tree = self.source.tree();
        pattern_provider(&self.source, self.hwnd, tree.root(), patternid)
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let tree = self.source.tree();
        property_value(&tree, tree.root(), propertyid)
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        if self.hwnd == 0 {
            return Err(Error::empty());
        }
        // SAFETY: `self.hwnd` is a live window handle supplied by the caller.
        unsafe { UiaHostProviderFromHwnd(HWND(self.hwnd as *mut _)) }
    }
}

impl IRawElementProviderFragment_Impl for RootProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let tree = self.source.tree();
        navigate_item(&self.source, self.hwnd, &tree, tree.root(), direction)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        if self.hwnd != 0 {
            Ok(std::ptr::null_mut())
        } else {
            make_runtime_id(ROOT_ID)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let tree = self.source.tree();
        Ok(bounding_rect(&self.source, tree.root()))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(IRawElementProviderFragmentRoot::from(RootProvider::new(self.source.clone(), self.hwnd)))
    }
}

impl IRawElementProviderFragmentRoot_Impl for RootProvider_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let tree = self.source.tree();
        let pt = self.source.screen_to_logical(x, y);
        let Some(hit) = tree.hit_test(pt) else {
            return Err(Error::empty());
        };
        let idx = tree.index_of(hit.id).unwrap_or(0);
        Ok(fragment_for_index(&self.source, self.hwnd, &tree, idx))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let tree = self.source.tree();
        let Some(fid) = tree.focused else {
            return Err(Error::empty());
        };
        let Some(idx) = tree.index_of(fid) else {
            return Err(Error::empty());
        };
        Ok(fragment_for_index(&self.source, self.hwnd, &tree, idx))
    }
}

#[implement(IRawElementProviderSimple, IRawElementProviderFragment)]
pub(crate) struct NodeProvider {
    pub source: Arc<dyn UiaSource>,
    pub hwnd: isize,
    pub id: WidgetId,
}

impl NodeProvider {
    pub(crate) fn new(source: Arc<dyn UiaSource>, hwnd: isize, id: WidgetId) -> Self {
        NodeProvider { source, hwnd, id }
    }
}

impl IRawElementProviderSimple_Impl for NodeProvider_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, patternid: UIA_PATTERN_ID) -> Result<IUnknown> {
        let tree = self.source.tree();
        let item = tree.get(self.id).ok_or_else(|| Error::from(UIA_ELEMENT_NOT_AVAILABLE))?;
        pattern_provider(&self.source, self.hwnd, item, patternid)
    }

    fn GetPropertyValue(&self, propertyid: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let tree = self.source.tree();
        let item = tree.get(self.id).ok_or_else(|| Error::from(UIA_ELEMENT_NOT_AVAILABLE))?;
        property_value(&tree, item, propertyid)
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}

impl IRawElementProviderFragment_Impl for NodeProvider_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let tree = self.source.tree();
        let item = tree.get(self.id).ok_or_else(|| Error::from(UIA_ELEMENT_NOT_AVAILABLE))?;
        navigate_item(&self.source, self.hwnd, &tree, item, direction)
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        make_runtime_id(self.id)
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let tree = self.source.tree();
        let item = tree.get(self.id).ok_or_else(|| Error::from(UIA_ELEMENT_NOT_AVAILABLE))?;
        Ok(bounding_rect(&self.source, item))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        let tree = self.source.tree();
        let item = tree.get(self.id).ok_or_else(|| Error::from(UIA_ELEMENT_NOT_AVAILABLE))?;
        if !item.focusable || !item.enabled {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        self.source.dispatch(UiaAction::SetFocus(self.id));
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(IRawElementProviderFragmentRoot::from(RootProvider::new(self.source.clone(), self.hwnd)))
    }
}
