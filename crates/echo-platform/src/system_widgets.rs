//! Event-driven system widget services. Callbacks only wake the UI; reads happen on its thread.
use crate::uiloop::{post, Event};
use windows::core::{implement, Result, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, PROPERTYKEY};
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl,
    MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, FreeMibTable, GetIfTable2, NotifyIpInterfaceChange, MIB_IF_TABLE2, MIB_IPINTERFACE_ROW,
    MIB_NOTIFICATION_TYPE,
};
use windows::Win32::Networking::WinSock::AF_UNSPEC;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO, SW_SHOWNORMAL,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub volume: Option<f32>,
    pub muted: bool,
    pub battery: Option<u8>,
    pub charging: bool,
    pub battery_state: Option<echo_core::battery::BatteryStatus>,
    pub network: bool,
    pub wifi: bool,
    pub layout: String,
    pub layouts: Vec<(u64, String)>,
    pub date: (u16, u16, u16, u16),
}

impl Snapshot {
    /// Full battery status, falling back to `battery` and `charging` when `battery_state` is unset.
    pub fn battery_status(&self) -> echo_core::battery::BatteryStatus {
        use echo_core::battery::{BatteryStatus, PowerKind};
        match self.battery_state {
            Some(status) if status.has_battery && self.battery.is_none() => BatteryStatus::default(),
            Some(status) => status,
            None => match self.battery {
                Some(percent) => {
                    let percent = percent.min(100);
                    let charging = self.charging && percent < 100;
                    BatteryStatus {
                        percent,
                        charging,
                        discharging: !self.charging,
                        ac_line: self.charging,
                        has_battery: true,
                        saver: false,
                        lifetime_seconds: None,
                        kind: if charging {
                            PowerKind::Charging
                        } else if self.charging {
                            PowerKind::AcNotCharging
                        } else {
                            PowerKind::Discharging
                        },
                        available: true,
                    }
                }
                None => BatteryStatus::default(),
            },
        }
    }
}

fn changed() {
    post(Event::SystemChanged);
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback;
impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        changed();
        Ok(())
    }
}
#[implement(IMMNotificationClient)]
struct DeviceCallback;
impl IMMNotificationClient_Impl for DeviceCallback_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            post(Event::AudioDeviceChanged);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}
unsafe extern "system" fn network_changed(
    _: *const core::ffi::c_void,
    _: *const MIB_IPINTERFACE_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    changed();
}

pub struct Services {
    enumerator: Option<IMMDeviceEnumerator>,
    device_callback: IMMNotificationClient,
    volume: Option<IAudioEndpointVolume>,
    volume_callback: IAudioEndpointVolumeCallback,
    network_handle: HANDLE,
}
impl Default for Services {
    fn default() -> Self {
        Self::new()
    }
}
impl Services {
    pub fn new() -> Self {
        crate::windows::ensure_com();
        // SAFETY: COM is initialized on this thread; no aggregation.
        let enumerator =
            unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        let device_callback: IMMNotificationClient = DeviceCallback.into();
        if let Some(e) = &enumerator {
            // SAFETY: callback stays owned until after unregistration in Drop.
            if let Err(err) = unsafe { e.RegisterEndpointNotificationCallback(&device_callback) } {
                crate::warn!("audio notifications: {err}");
            }
        }
        let mut services = Self {
            enumerator,
            device_callback,
            volume: None,
            volume_callback: VolumeCallback.into(),
            network_handle: HANDLE::default(),
        };
        services.rebind_audio();
        // SAFETY: static callback, no caller context, handle released in Drop.
        let status = unsafe {
            NotifyIpInterfaceChange(AF_UNSPEC, Some(network_changed), None, false, &mut services.network_handle)
        };
        if status.0 != 0 {
            crate::warn!("network notifications: {}", status.0);
        }
        services
    }
    pub fn rebind_audio(&mut self) {
        if let Some(v) = self.volume.take() {
            // SAFETY: matching registered callback; outside the callback itself.
            let _ = unsafe { v.UnregisterControlChangeNotify(&self.volume_callback) };
        }
        self.volume = self.enumerator.as_ref().and_then(|e| {
            // SAFETY: live enumerator and endpoint, COM initialized.
            unsafe {
                e.GetDefaultAudioEndpoint(eRender, eConsole)
                    .and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None))
            }
            .ok()
        });
        if let Some(v) = &self.volume {
            // SAFETY: callback lives as long as the registration.
            if let Err(err) = unsafe { v.RegisterControlChangeNotify(&self.volume_callback) } {
                crate::warn!("volume notifications: {err}");
            }
        }
    }
    pub fn set_volume(&self, value: f32) -> Result<()> {
        if crate::quiet::quiet() {
            crate::quiet::blocked("volume", &value.to_string(), "");
            return Ok(());
        }
        if let Some(v) = &self.volume {
            // SAFETY: live endpoint, null event context allowed.
            unsafe {
                v.SetMasterVolumeLevelScalar(value.clamp(0.0, 1.0), core::ptr::null())?;
            }
        }
        Ok(())
    }
    pub fn set_mute(&self, muted: bool) -> Result<()> {
        if crate::quiet::quiet() {
            crate::quiet::blocked("mute", &muted.to_string(), "");
            return Ok(());
        }
        if let Some(v) = &self.volume {
            // SAFETY: live endpoint, null event context allowed.
            unsafe { v.SetMute(muted, core::ptr::null())? };
        }
        Ok(())
    }
    /// One press of a volume key; `(level, muted)` as set, `None` without an output device.
    pub fn volume_key(&self, key: echo_core::volume_keys::VolumeKey) -> Result<Option<(f32, bool)>> {
        let Some(v) = &self.volume else { return Ok(None) };
        if crate::quiet::quiet() {
            crate::quiet::blocked("volume-key", &format!("{key:?}"), "");
            return Ok(None);
        }
        // SAFETY: live endpoint, null event context allowed.
        unsafe {
            let muted = v.GetMute()?.as_bool();
            let (level, mute) = echo_core::volume_keys::step(v.GetMasterVolumeLevelScalar()?, muted, key);
            if key != echo_core::volume_keys::VolumeKey::Mute {
                v.SetMasterVolumeLevelScalar(level, core::ptr::null())?;
            }
            if mute != muted {
                v.SetMute(mute, core::ptr::null())?;
            }
            Ok(Some((level, mute)))
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        let mut s = Snapshot::default();
        if let Some(v) = &self.volume {
            // SAFETY: live endpoint getters.
            unsafe {
                s.volume = v.GetMasterVolumeLevelScalar().ok();
                s.muted = v.GetMute().is_ok_and(|b| b.as_bool());
            }
        }
        let mut power = SYSTEM_POWER_STATUS::default();
        // SAFETY: valid output buffer.
        if unsafe { GetSystemPowerStatus(&mut power) }.is_ok() {
            let status = echo_core::battery::from_power_status(
                power.ACLineStatus,
                power.BatteryFlag,
                power.BatteryLifePercent,
                power.SystemStatusFlag,
                power.BatteryLifeTime,
            );
            s.battery = (status.available && status.has_battery).then_some(status.percent);
            s.charging = status.charging;
            s.battery_state = Some(status);
        } else {
            s.battery_state = Some(echo_core::battery::BatteryStatus::default());
        }
        let mut table: *mut MIB_IF_TABLE2 = core::ptr::null_mut();
        // SAFETY: API allocates a counted table; slice is used only until FreeMibTable.
        unsafe {
            if GetIfTable2(&mut table).0 == 0 && !table.is_null() {
                let rows = core::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
                for row in rows {
                    if row.OperStatus.0 == 1 && row.Type != 24 {
                        s.network = true;
                        s.wifi |= row.Type == 71;
                    }
                }
                FreeMibTable(table.cast());
            }
            s.layout = current_layout().unwrap_or_default();
            s.date = local_date();
        }
        s.layouts = keyboard_layouts();
        s
    }
}
impl Drop for Services {
    fn drop(&mut self) {
        // SAFETY: callbacks are removed before their COM references are released. Cancellation waits for callbacks.
        unsafe {
            if let Some(v) = &self.volume {
                let _ = v.UnregisterControlChangeNotify(&self.volume_callback);
            }
            if let Some(e) = &self.enumerator {
                let _ = e.UnregisterEndpointNotificationCallback(&self.device_callback);
            }
            if !self.network_handle.is_invalid() {
                let _ = CancelMibChangeNotify2(self.network_handle);
            }
        }
    }
}

/// Open a pinned launch target using the shell's registered handler.
pub fn launch(target: &str) -> bool {
    if crate::quiet::quiet() {
        crate::quiet::blocked("open", target, "");
        return true;
    }
    let wide: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
    // SAFETY: NUL-terminated target; ShellExecute copies it during the call.
    unsafe {
        ShellExecuteW(None, windows::core::w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL).0 as isize > 32
    }
}

/// Local calendar date: year, month, day, weekday (Sunday = zero).
pub fn local_date() -> (u16, u16, u16, u16) {
    // SAFETY: returns a plain struct.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (t.wYear, t.wMonth, t.wDay, t.wDayOfWeek)
}

fn focused_thread(fg: HWND, fg_thread: u32) -> u32 {
    if crate::windows::info::class_name(crate::windows::info::id_of(fg)) != "ApplicationFrameWindow" {
        return fg_thread;
    }
    let mut info = GUITHREADINFO { cbSize: core::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: valid sized GUITHREADINFO out buffer.
    let mut ok = unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok() && !info.hwndFocus.0.is_null();
    if !ok {
        info = GUITHREADINFO { cbSize: core::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        // SAFETY: valid sized GUITHREADINFO out buffer.
        ok = unsafe { GetGUIThreadInfo(fg_thread, &mut info) }.is_ok() && !info.hwndFocus.0.is_null();
    }
    if ok {
        // SAFETY: plain window thread query.
        let focus_thread = unsafe { GetWindowThreadProcessId(info.hwndFocus, None) };
        if focus_thread != 0 {
            return focus_thread;
        }
    }
    fg_thread
}

pub fn current_layout() -> Option<String> {
    // SAFETY: plain foreground window query.
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return None;
    }
    // SAFETY: plain window thread query.
    let fg_thread = unsafe { GetWindowThreadProcessId(fg, None) };
    if fg_thread == 0 {
        return None;
    }
    let thread = focused_thread(fg, fg_thread);
    // SAFETY: plain thread keyboard layout query.
    let hkl = unsafe { GetKeyboardLayout(thread) };
    let lang = hkl.0 as usize & 0xffff;
    if hkl.0.is_null() || lang == 0 {
        return None;
    }
    Some(layout_name(lang))
}

pub fn thread_layout() -> Option<String> {
    // SAFETY: queries the current thread's keyboard layout.
    let hkl = unsafe { GetKeyboardLayout(0) };
    let lang = hkl.0 as usize & 0xffff;
    if hkl.0.is_null() || lang == 0 {
        return None;
    }
    Some(layout_name(lang))
}

fn layout_name(lang: usize) -> String {
    match lang & 0xffff {
        0x0422 => "UK".into(),
        0x0409 | 0x0809 => "EN".into(),
        _ => format!("{:04X}", lang & 0xffff),
    }
}
pub fn keyboard_layouts() -> Vec<(u64, String)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, HKL};
    // SAFETY: first call obtains count; the next fills the bounded slice.
    unsafe {
        let count = GetKeyboardLayoutList(None);
        if count <= 0 {
            return Vec::new();
        }
        let mut layouts = vec![HKL::default(); count as usize];
        let n = GetKeyboardLayoutList(Some(&mut layouts));
        layouts.into_iter().take(n.max(0) as usize).map(|h| (h.0 as u64, layout_name(h.0 as usize))).collect()
    }
}
pub fn switch_layout(layout: u64) {
    if crate::quiet::quiet() {
        crate::quiet::blocked("layout", &layout.to_string(), "");
        return;
    }
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_INPUTLANGCHANGEREQUEST};
    // SAFETY: asynchronous request to the current foreground application, which owns its layout.
    unsafe {
        let _ =
            PostMessageW(Some(GetForegroundWindow()), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(layout as isize));
    }
}
