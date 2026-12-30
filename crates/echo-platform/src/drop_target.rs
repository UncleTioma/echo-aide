//! OLE drop target for files, so a window can show an overlay while they are dragged over it.

use std::path::PathBuf;
use windows::core::{implement, Ref, Result};
use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop, CF_HDROP,
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropEvent {
    /// Files are over the window.
    Enter,
    Leave,
    Files(Vec<PathBuf>),
}

#[implement(IDropTarget)]
struct Target {
    on: Box<dyn Fn(DropEvent)>,
    accepts: std::cell::Cell<bool>,
}

const FILES: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ptd: std::ptr::null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};

fn paths(data: &IDataObject) -> Vec<PathBuf> {
    // SAFETY: the medium from GetData is a HDROP we release after reading its names.
    unsafe {
        let Ok(mut medium) = data.GetData(&FILES) else { return Vec::new() };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let mut out = Vec::new();
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut name = vec![0u16; len + 1];
            let read = DragQueryFileW(drop, i, Some(&mut name)) as usize;
            out.push(PathBuf::from(String::from_utf16_lossy(&name[..read.min(len)])));
        }
        ReleaseStgMedium(&mut medium);
        out
    }
}

impl Target_Impl {
    fn set(&self, effect: *mut DROPEFFECT) {
        if !effect.is_null() {
            // SAFETY: OLE passes a valid in/out effect pointer.
            unsafe { *effect = if self.accepts.get() { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<'_, IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // SAFETY: only asks whether the format is offered.
        self.accepts.set(data.as_ref().is_some_and(|d| unsafe { d.QueryGetData(&FILES) }.is_ok()));
        self.set(effect);
        if self.accepts.get() {
            (self.on)(DropEvent::Enter);
        }
        Ok(())
    }

    fn DragOver(&self, _keys: MODIFIERKEYS_FLAGS, _point: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.set(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if self.accepts.replace(false) {
            (self.on)(DropEvent::Leave);
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<'_, IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.set(effect);
        if self.accepts.replace(false) {
            (self.on)(DropEvent::Files(data.as_ref().map(paths).unwrap_or_default()));
        }
        Ok(())
    }
}

/// Unregisters when dropped; drop it before destroying the window, on the same thread.
pub struct DropTarget(HWND);

/// Registers `hwnd` of this (STA) thread for file drops.
pub fn register(hwnd: HWND, on: Box<dyn Fn(DropEvent)>) -> Result<DropTarget> {
    // SAFETY: initializes OLE on the UI thread (idempotent for an STA) and registers our own window.
    unsafe {
        OleInitialize(None)?;
        let target: IDropTarget = Target { on, accepts: Default::default() }.into();
        RegisterDragDrop(hwnd, &target)?;
    }
    Ok(DropTarget(hwnd))
}

impl Drop for DropTarget {
    fn drop(&mut self) {
        // SAFETY: matches the registration above.
        let _ = unsafe { RevokeDragDrop(self.0) };
    }
}
