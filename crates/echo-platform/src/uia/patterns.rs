//! UI Automation control pattern providers (`Invoke`, `Toggle`, `Value`, `RangeValue`,
//! `ExpandCollapse`, `SelectionItem`, `Scroll`).

use std::sync::Arc;

use echo_ui::{A11yItem, WidgetId};
use windows::core::{implement, Error, Result, BOOL, BSTR, PCWSTR};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};
use windows::Win32::UI::Accessibility::{
    ExpandCollapseState, ExpandCollapseState_Collapsed, ExpandCollapseState_Expanded, ExpandCollapseState_LeafNode,
    IExpandCollapseProvider, IExpandCollapseProvider_Impl, IInvokeProvider, IInvokeProvider_Impl, IRangeValueProvider,
    IRangeValueProvider_Impl, IRawElementProviderSimple, IScrollProvider, IScrollProvider_Impl, ISelectionItemProvider,
    ISelectionItemProvider_Impl, IToggleProvider, IToggleProvider_Impl, IValueProvider, IValueProvider_Impl,
    ScrollAmount, ScrollAmount_LargeDecrement, ScrollAmount_LargeIncrement, ScrollAmount_SmallDecrement,
    ScrollAmount_SmallIncrement, ToggleState, ToggleState_Indeterminate, ToggleState_Off, ToggleState_On,
};

use super::provider::{provider_for_index, UIA_ELEMENT_NOT_AVAILABLE};
use super::{ScrollDelta, UiaAction, UiaSource};

const NO_SCROLL: f64 = -1.0;

fn get_item(source: &Arc<dyn UiaSource>, id: WidgetId) -> Result<(Arc<echo_ui::A11yTree>, A11yItem)> {
    let tree = source.tree();
    let item = tree.get(id).cloned().ok_or_else(|| Error::from(UIA_ELEMENT_NOT_AVAILABLE))?;
    Ok((tree, item))
}

#[implement(IInvokeProvider)]
pub(crate) struct InvokePattern {
    pub source: Arc<dyn UiaSource>,
    pub id: WidgetId,
}

impl IInvokeProvider_Impl for InvokePattern_Impl {
    fn Invoke(&self) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.enabled || !item.supports_invoke() {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        self.source.dispatch(UiaAction::Invoke(self.id));
        Ok(())
    }
}

#[implement(IToggleProvider)]
pub(crate) struct TogglePattern {
    pub source: Arc<dyn UiaSource>,
    pub id: WidgetId,
}

pub(crate) fn to_toggle_state(checked: Option<bool>) -> ToggleState {
    match checked {
        Some(true) => ToggleState_On,
        Some(false) => ToggleState_Off,
        None => ToggleState_Indeterminate,
    }
}

impl IToggleProvider_Impl for TogglePattern_Impl {
    fn Toggle(&self) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.enabled || !item.supports_toggle() {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        self.source.dispatch(UiaAction::Toggle(self.id));
        Ok(())
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(to_toggle_state(item.checked))
    }
}

#[implement(IValueProvider)]
pub(crate) struct ValuePattern {
    pub source: Arc<dyn UiaSource>,
    pub id: WidgetId,
}

impl IValueProvider_Impl for ValuePattern_Impl {
    fn SetValue(&self, val: &PCWSTR) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if item.is_value_readonly() {
            return Err(Error::from(E_INVALIDARG));
        }
        // SAFETY: UIA passes a valid NUL-terminated wide string pointer (or null).
        let text = if val.is_null() {
            String::new()
        } else {
            unsafe { val.to_string() }.map_err(|_| Error::from(E_INVALIDARG))?
        };
        self.source.dispatch(UiaAction::SetValue(self.id, text));
        Ok(())
    }

    fn Value(&self) -> Result<BSTR> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(BSTR::from(item.value.as_deref().unwrap_or("")))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(BOOL::from(item.is_value_readonly()))
    }
}

#[implement(IRangeValueProvider)]
pub(crate) struct RangeValuePattern {
    pub source: Arc<dyn UiaSource>,
    pub id: WidgetId,
}

impl RangeValuePattern_Impl {
    fn range(&self) -> Result<(A11yItem, f64, f64, f64)> {
        let (_, item) = get_item(&self.source, self.id)?;
        let (min, max, now) = item.range.ok_or_else(|| Error::from(UIA_ELEMENT_NOT_AVAILABLE))?;
        Ok((item, f64::from(min), f64::from(max), f64::from(now)))
    }
}

impl IRangeValueProvider_Impl for RangeValuePattern_Impl {
    fn SetValue(&self, val: f64) -> Result<()> {
        let (item, min, max, _) = self.range()?;
        if item.is_range_readonly() || !val.is_finite() || val < min || val > max {
            return Err(Error::from(E_INVALIDARG));
        }
        self.source.dispatch(UiaAction::SetRangeValue(self.id, val));
        Ok(())
    }

    fn Value(&self) -> Result<f64> {
        Ok(self.range()?.3)
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(BOOL::from(item.is_range_readonly()))
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(self.range()?.2)
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(self.range()?.1)
    }

    fn LargeChange(&self) -> Result<f64> {
        let (_, min, max, _) = self.range()?;
        Ok(((max - min) / 10.0).max(0.0))
    }

    fn SmallChange(&self) -> Result<f64> {
        let (_, min, max, _) = self.range()?;
        Ok(((max - min) / 100.0).max(0.0))
    }
}

#[implement(IExpandCollapseProvider)]
pub(crate) struct ExpandCollapsePattern {
    pub source: Arc<dyn UiaSource>,
    pub id: WidgetId,
}

pub(crate) fn to_expand_state(expanded: Option<bool>) -> ExpandCollapseState {
    match expanded {
        Some(true) => ExpandCollapseState_Expanded,
        Some(false) => ExpandCollapseState_Collapsed,
        None => ExpandCollapseState_LeafNode,
    }
}

impl IExpandCollapseProvider_Impl for ExpandCollapsePattern_Impl {
    fn Expand(&self) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.enabled || !item.supports_expand_collapse() {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        self.source.dispatch(UiaAction::Expand(self.id));
        Ok(())
    }

    fn Collapse(&self) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.enabled || !item.supports_expand_collapse() {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        self.source.dispatch(UiaAction::Collapse(self.id));
        Ok(())
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(to_expand_state(item.expanded))
    }
}

#[implement(ISelectionItemProvider)]
pub(crate) struct SelectionItemPattern {
    pub source: Arc<dyn UiaSource>,
    pub hwnd: isize,
    pub id: WidgetId,
}

impl ISelectionItemProvider_Impl for SelectionItemPattern_Impl {
    fn Select(&self) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.enabled || !item.supports_selection_item() {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        self.source.dispatch(UiaAction::Select(self.id));
        Ok(())
    }

    fn AddToSelection(&self) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if item.selected {
            return Ok(());
        }
        self.Select()
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.selected {
            return Ok(());
        }
        Err(Error::from(E_NOTIMPL))
    }

    fn IsSelected(&self) -> Result<BOOL> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(BOOL::from(item.selected))
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let (tree, item) = get_item(&self.source, self.id)?;
        let parent_idx = item.parent.ok_or_else(Error::empty)?;
        Ok(provider_for_index(&self.source, self.hwnd, &tree, parent_idx))
    }
}

#[implement(IScrollProvider)]
pub(crate) struct ScrollPattern {
    pub source: Arc<dyn UiaSource>,
    pub id: WidgetId,
}

fn map_scroll_amount(amount: ScrollAmount) -> ScrollDelta {
    if amount == ScrollAmount_LargeDecrement {
        ScrollDelta::LargeDecrement
    } else if amount == ScrollAmount_SmallDecrement {
        ScrollDelta::SmallDecrement
    } else if amount == ScrollAmount_LargeIncrement {
        ScrollDelta::LargeIncrement
    } else if amount == ScrollAmount_SmallIncrement {
        ScrollDelta::SmallIncrement
    } else {
        ScrollDelta::NoAmount
    }
}

impl IScrollProvider_Impl for ScrollPattern_Impl {
    fn Scroll(&self, horizontalamount: ScrollAmount, verticalamount: ScrollAmount) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.supports_scroll() {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        self.source.dispatch(UiaAction::Scroll {
            id: self.id,
            horizontal: map_scroll_amount(horizontalamount),
            vertical: map_scroll_amount(verticalamount),
        });
        Ok(())
    }

    fn SetScrollPercent(&self, horizontalpercent: f64, verticalpercent: f64) -> Result<()> {
        let (_, item) = get_item(&self.source, self.id)?;
        if !item.supports_scroll() {
            return Err(Error::from(UIA_ELEMENT_NOT_AVAILABLE));
        }
        let parse = |pct: f64, supported: bool| -> Result<Option<f64>> {
            if (pct - NO_SCROLL).abs() < f64::EPSILON {
                return Ok(None);
            }
            if !supported || !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
                return Err(Error::from(E_INVALIDARG));
            }
            Ok(Some(pct))
        };
        let horizontal = parse(horizontalpercent, false)?;
        let vertical = parse(verticalpercent, true)?;
        self.source.dispatch(UiaAction::SetScrollPercent { id: self.id, horizontal, vertical });
        Ok(())
    }

    fn HorizontalScrollPercent(&self) -> Result<f64> {
        Ok(NO_SCROLL)
    }

    fn VerticalScrollPercent(&self) -> Result<f64> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(if item.scrollable { 0.0 } else { NO_SCROLL })
    }

    fn HorizontalViewSize(&self) -> Result<f64> {
        Ok(100.0)
    }

    fn VerticalViewSize(&self) -> Result<f64> {
        Ok(100.0)
    }

    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        Ok(BOOL::from(false))
    }

    fn VerticallyScrollable(&self) -> Result<BOOL> {
        let (_, item) = get_item(&self.source, self.id)?;
        Ok(BOOL::from(item.scrollable))
    }
}
