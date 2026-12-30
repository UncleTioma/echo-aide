use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::{Interface, Result};
use windows::Foundation::TypedEventHandler;
use windows::System::DispatcherQueueController;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Device, ID2D1Factory1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIDevice3};
use windows::Win32::System::WinRT::Composition::{ICompositionGraphicsDeviceInterop, ICompositorInterop};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_STA, DQTYPE_THREAD_CURRENT,
};
use windows::UI::Composition::{CompositionGraphicsDevice, Compositor};

/// Which kind of D3D11 device is in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GfxKind {
    Warp,
    Hardware,
}

struct Devices {
    d3d: ID3D11Device,
    d2d: ID2D1Device,
    kind: GfxKind,
}

/// Compositor plus the devices that paint into it. Lives on the UI thread.
///
/// Field order matters: the dispatcher queue controller is dropped last.
pub struct Gfx {
    compositor: Compositor,
    graphics_device: CompositionGraphicsDevice,
    devices: RefCell<Devices>,
    dwrite: IDWriteFactory,
    d2d_factory: ID2D1Factory1,
    replaced: Arc<AtomicBool>,
    event_token: i64,
    generation: std::cell::Cell<u64>,
    _dq: DispatcherQueueController,
}

impl Gfx {
    /// Creates everything on the calling thread. Call once per UI thread.
    /// `ECHO_GFX_HW=1` tries the hardware driver before WARP.
    pub fn new() -> Result<Gfx> {
        // SAFETY: plain COM/WinRT factory calls on this thread; arguments are valid.
        unsafe {
            let dq = CreateDispatcherQueueController(DispatcherQueueOptions {
                dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
                threadType: DQTYPE_THREAD_CURRENT,
                apartmentType: DQTAT_COM_STA,
            })?;
            let compositor = Compositor::new()?;
            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let devices = create_devices(&d2d_factory)?;
            let interop: ICompositorInterop = compositor.cast()?;
            let graphics_device = interop.CreateGraphicsDevice(&devices.d2d)?;

            let replaced = Arc::new(AtomicBool::new(false));
            let flag = replaced.clone();
            let event_token = graphics_device.RenderingDeviceReplaced(&TypedEventHandler::new(move |_, _| {
                flag.store(true, Ordering::Release);
                Ok(())
            }))?;

            Ok(Gfx {
                compositor,
                graphics_device,
                devices: RefCell::new(devices),
                dwrite,
                d2d_factory,
                replaced,
                event_token,
                generation: std::cell::Cell::new(0),
                _dq: dq,
            })
        }
    }

    pub fn compositor(&self) -> &Compositor {
        &self.compositor
    }

    pub(crate) fn graphics_device(&self) -> &CompositionGraphicsDevice {
        &self.graphics_device
    }

    /// Text metrics for views that are laid out before there is a surface to paint.
    pub fn measure_text(&self, text: &str, style: &crate::TextStyle) -> Result<crate::TextMetrics> {
        crate::measure_text(&self.dwrite, text, style, None)
    }

    /// Factory for measuring text outside a paint.
    pub fn dwrite(&self) -> &IDWriteFactory {
        &self.dwrite
    }

    /// WARP or hardware, for the current device.
    pub fn kind(&self) -> GfxKind {
        self.devices.borrow().kind
    }

    /// Bumped every time the devices were rebuilt; surfaces repaint when it changes.
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// True when the devices were lost or replaced since the last call and everything
    /// drawn must be painted again. Rebuilds the devices itself when they were removed.
    /// Call it from the UI thread after messages that may follow a loss (and on a
    /// compositor wake-up); it costs two cheap calls.
    pub fn handle_device_loss(&self) -> Result<bool> {
        let removed = {
            let d = self.devices.borrow();
            // SAFETY: simple getter on a live device.
            unsafe { d.d3d.GetDeviceRemovedReason() }.is_err()
        };
        let replaced = self.replaced.swap(false, Ordering::AcqRel);
        if removed {
            self.rebuild_devices()?;
        }
        if replaced && !removed {
            self.generation.set(self.generation.get() + 1);
        }
        Ok(removed || replaced)
    }

    /// Gives back memory the devices keep between paints (D2D caches, D3D/DXGI staging
    /// buffers, which grow with colour glyphs). The next paint allocates them again, so
    /// call it when painting has settled, not per frame.
    pub fn trim(&self) {
        let d = self.devices.borrow();
        // SAFETY: calls on live devices from the thread that owns them; no draw is open.
        unsafe {
            d.d2d.ClearResources(0);
            if let Ok(ctx) = d.d3d.GetImmediateContext() {
                ctx.ClearState();
                ctx.Flush();
            }
            if let Ok(dxgi) = d.d3d.cast::<IDXGIDevice3>() {
                dxgi.Trim();
            }
        }
    }

    /// Creates new D3D11/D2D devices and hands them to the existing
    /// `CompositionGraphicsDevice`; existing surfaces stay valid but their pixels are
    /// undefined, so callers repaint (see `Surface::repaint`).
    pub fn rebuild_devices(&self) -> Result<()> {
        let devices = create_devices(&self.d2d_factory)?;
        // SAFETY: the interop is implemented by the graphics device; the argument is a live D2D device.
        unsafe {
            let interop: ICompositionGraphicsDeviceInterop = self.graphics_device.cast()?;
            interop.SetRenderingDevice(&devices.d2d)?;
        }
        *self.devices.borrow_mut() = devices;
        self.replaced.store(false, Ordering::Release);
        self.generation.set(self.generation.get() + 1);
        Ok(())
    }
}

impl Drop for Gfx {
    fn drop(&mut self) {
        let _ = self.graphics_device.RemoveRenderingDeviceReplaced(self.event_token);
    }
}

fn create_devices(factory: &ID2D1Factory1) -> Result<Devices> {
    let hw_first = std::env::var("ECHO_GFX_HW").is_ok_and(|v| v == "1");
    let order = if hw_first {
        [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP]
    } else {
        [D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE]
    };
    let mut last = None;
    for ty in order {
        match create_d3d(ty) {
            Ok(d3d) => {
                let kind = if ty == D3D_DRIVER_TYPE_WARP { GfxKind::Warp } else { GfxKind::Hardware };
                let dxgi: IDXGIDevice = d3d.cast()?;
                // SAFETY: the DXGI device belongs to the D3D device we just made.
                let d2d = unsafe { factory.CreateDevice(&dxgi)? };
                return Ok(Devices { d3d, d2d, kind });
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.expect("two drivers tried"))
}

fn create_d3d(ty: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut device = None;
    // WARP's worker threads cost several times the CPU and ~25 MB for pictures as small as ours.
    let flags = if ty == D3D_DRIVER_TYPE_WARP {
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS
    } else {
        D3D11_CREATE_DEVICE_BGRA_SUPPORT
    };
    // SAFETY: out-pointer is a valid Option; no software module is passed for WARP/HARDWARE.
    unsafe {
        D3D11CreateDevice(None, ty, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
    }
    device.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}
