//! Audio endpoint enumeration and change notifications (MMDevice API).

use std::sync::Arc;
use std::thread::JoinHandle;

use windows::core::{implement, Result, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eConsole, eRender, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, DEVICE_STATE, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};

use crate::capture::sys::{take_pwstr, ComGuard, Event};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Capture,
    Render,
}

impl DeviceKind {
    pub(crate) fn flow(self) -> EDataFlow {
        match self {
            DeviceKind::Capture => eCapture,
            DeviceKind::Render => eRender,
        }
    }

    fn from_flow(f: EDataFlow) -> Option<Self> {
        if f == eCapture {
            Some(Self::Capture)
        } else if f == eRender {
            Some(Self::Render)
        } else {
            None
        }
    }
}

/// Windows has two "default" roles; headsets switch between them (HFP profile).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Console,
    Communications,
}

impl Role {
    pub(crate) fn erole(self) -> ERole {
        match self {
            Role::Console => eConsole,
            Role::Communications => eCommunications,
        }
    }

    fn from_erole(r: ERole) -> Option<Self> {
        if r == eConsole {
            Some(Self::Console)
        } else if r == eCommunications {
            Some(Self::Communications)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    /// Default for the Console role (what apps use unless they ask for communications).
    pub is_default: bool,
    pub is_default_communications: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    /// `id` is `None` when no device is left for that role.
    DefaultChanged {
        kind: DeviceKind,
        role: Role,
        id: Option<String>,
    },
    Added {
        id: String,
    },
    Removed {
        id: String,
    },
    StateChanged {
        id: String,
        state: u32,
    },
}

pub(crate) fn new_enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: standard activation of the system enumerator; COM is initialised by the caller.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

pub(crate) fn device_id(device: &IMMDevice) -> Result<String> {
    // SAFETY: GetId returns a CoTaskMem string, freed in `take_pwstr`.
    Ok(take_pwstr(unsafe { device.GetId()? }))
}

pub(crate) fn device_name(device: &IMMDevice) -> String {
    let read = || -> Result<String> {
        // SAFETY: property store read of FriendlyName (VT_LPWSTR), cleared afterwards.
        unsafe {
            let store = device.OpenPropertyStore(STGM_READ)?;
            let mut v = store.GetValue(&PKEY_Device_FriendlyName)?;
            let s = PropVariantToStringAlloc(&v).map(take_pwstr);
            let _ = PropVariantClear(&mut v);
            s
        }
    };
    read().unwrap_or_default()
}

fn info_of(device: &IMMDevice, defaults: &[Option<String>; 2]) -> Result<DeviceInfo> {
    let id = device_id(device)?;
    let name = device_name(device);
    Ok(DeviceInfo {
        is_default: defaults[0].as_deref() == Some(id.as_str()),
        is_default_communications: defaults[1].as_deref() == Some(id.as_str()),
        name: if name.is_empty() { id.clone() } else { name },
        id,
    })
}

fn default_ids(e: &IMMDeviceEnumerator, kind: DeviceKind) -> [Option<String>; 2] {
    let get = |role: Role| {
        // SAFETY: plain query on a live enumerator.
        unsafe { e.GetDefaultAudioEndpoint(kind.flow(), role.erole()) }.ok().and_then(|d| device_id(&d).ok())
    };
    [get(Role::Console), get(Role::Communications)]
}

/// Active endpoints of one kind. Takes a few milliseconds; call from a worker thread.
pub fn list_devices(kind: DeviceKind) -> Result<Vec<DeviceInfo>> {
    let _com = ComGuard::init()?;
    let e = new_enumerator()?;
    let defaults = default_ids(&e, kind);
    // SAFETY: enumeration of a live enumerator; items are owned COM pointers.
    let (coll, count) = unsafe {
        let c = e.EnumAudioEndpoints(kind.flow(), DEVICE_STATE_ACTIVE)?;
        let n = c.GetCount()?;
        (c, n)
    };
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        // SAFETY: index below GetCount.
        if let Ok(d) = unsafe { coll.Item(i) } {
            if let Ok(info) = info_of(&d, &defaults) {
                out.push(info);
            }
        }
    }
    Ok(out)
}

/// The default endpoint for a role, if any.
pub fn default_device(kind: DeviceKind, role: Role) -> Result<DeviceInfo> {
    let _com = ComGuard::init()?;
    let e = new_enumerator()?;
    // SAFETY: plain query.
    let d = unsafe { e.GetDefaultAudioEndpoint(kind.flow(), role.erole())? };
    info_of(&d, &default_ids(&e, kind))
}

fn pcwstr_string(p: &PCWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the notification passes a valid NUL-terminated string for the call duration.
    unsafe { p.to_string() }.unwrap_or_default()
}

type Handler = Arc<dyn Fn(DeviceEvent) + Send + Sync>;

#[implement(IMMNotificationClient)]
struct Client {
    handler: Handler,
}

impl IMMNotificationClient_Impl for Client_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> Result<()> {
        (self.handler)(DeviceEvent::StateChanged { id: pcwstr_string(id), state: state.0 });
        Ok(())
    }

    fn OnDeviceAdded(&self, id: &PCWSTR) -> Result<()> {
        (self.handler)(DeviceEvent::Added { id: pcwstr_string(id) });
        Ok(())
    }

    fn OnDeviceRemoved(&self, id: &PCWSTR) -> Result<()> {
        (self.handler)(DeviceEvent::Removed { id: pcwstr_string(id) });
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, id: &PCWSTR) -> Result<()> {
        if let (Some(kind), Some(role)) = (DeviceKind::from_flow(flow), Role::from_erole(role)) {
            let id = (!id.is_null()).then(|| pcwstr_string(id));
            (self.handler)(DeviceEvent::DefaultChanged { kind, role, id });
        }
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

/// Registered notification client; unregisters on drop. Callbacks arrive on MMDevice threads
/// and must be quick (set a flag, send a message).
pub(crate) struct Registration {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl Registration {
    pub(crate) fn new(enumerator: &IMMDeviceEnumerator, handler: Handler) -> Result<Self> {
        let client: IMMNotificationClient = Client { handler }.into();
        // SAFETY: client outlives the registration; unregistered in Drop.
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client)? };
        Ok(Self { enumerator: enumerator.clone(), client })
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        // SAFETY: matches the registration made in `new`.
        let _ = unsafe { self.enumerator.UnregisterEndpointNotificationCallback(&self.client) };
    }
}

/// Delivers [`DeviceEvent`]s to `handler` until dropped. Owns a thread that only waits.
pub struct DeviceMonitor {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl DeviceMonitor {
    pub fn start(handler: impl Fn(DeviceEvent) + Send + Sync + 'static) -> Result<Self> {
        let stop = Arc::new(Event::new(true)?);
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<()>>();
        let stop2 = stop.clone();
        let handler: Handler = Arc::new(handler);
        let thread = std::thread::Builder::new()
            .name("echo-device-monitor".into())
            .spawn(move || {
                // Tuple fields drop in order: unregister first, then leave the apartment.
                let setup = || -> Result<(Registration, ComGuard)> {
                    let com = ComGuard::init()?;
                    let e = new_enumerator()?;
                    Ok((Registration::new(&e, handler)?, com))
                };
                match setup() {
                    Ok(guard) => {
                        let _ = ready_tx.send(Ok(()));
                        // SAFETY: waiting on our own live event handle.
                        unsafe { WaitForSingleObject(stop2.handle(), INFINITE) };
                        drop(guard);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
            .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        ready_rx.recv().unwrap_or(Err(windows::Win32::Foundation::E_FAIL.into()))?;
        Ok(Self { stop, thread: Some(thread) })
    }
}

impl Drop for DeviceMonitor {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
