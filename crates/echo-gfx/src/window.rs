use windows::core::{Interface, Result};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionTarget, ContainerVisual};

use crate::Gfx;

/// A window drawn by the compositor: target plus a root container.
/// The window must have `WS_EX_NOREDIRECTIONBITMAP`.
pub struct WindowTarget {
    target: DesktopWindowTarget,
    root: ContainerVisual,
}

impl WindowTarget {
    pub fn new(gfx: &Gfx, hwnd: HWND, topmost: bool) -> Result<WindowTarget> {
        let interop: ICompositorDesktopInterop = gfx.compositor().cast()?;
        // SAFETY: hwnd is a live window of this thread.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, topmost)? };
        let root = gfx.compositor().CreateContainerVisual()?;
        let ct: CompositionTarget = target.cast()?;
        ct.SetRoot(&root)?;
        Ok(WindowTarget { target, root })
    }

    pub fn root(&self) -> &ContainerVisual {
        &self.root
    }

    pub fn target(&self) -> &DesktopWindowTarget {
        &self.target
    }
}
