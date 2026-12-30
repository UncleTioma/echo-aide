//! Sound output devices and the default one.
use echo_core::quick::Output;
use std::ffi::c_void;
use windows::core::{IUnknown, Interface, Result, GUID, HRESULT, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

fn enumerator() -> Result<IMMDeviceEnumerator> {
    // SAFETY: COM is initialised on the worker thread.
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn id_of(device: &IMMDevice) -> Result<String> {
    // SAFETY: GetId returns a NUL-terminated string that we free.
    unsafe {
        let raw = device.GetId()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        Ok(id)
    }
}

fn list() -> Result<Vec<Output>> {
    let enumerator = enumerator()?;
    // SAFETY: plain COM calls on live objects.
    unsafe {
        let current = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| id_of(&d)).ok();
        let all = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for index in 0..all.GetCount()? {
            let device = all.Item(index)?;
            let id = id_of(&device)?;
            let name = device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?.to_string();
            out.push(Output { current: current.as_deref() == Some(id.as_str()), id, name });
        }
        Ok(out)
    }
}

pub fn outputs() -> Vec<Output> {
    list().unwrap_or_default()
}

/// `IPolicyConfig` is undocumented; every Windows since 7 has it with this layout.
const POLICY_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const POLICY_IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
const SET_DEFAULT_ENDPOINT: usize = 13;

type SetDefault = unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT;

pub fn set_default(id: &str) -> Option<()> {
    let wide: Vec<u16> = id.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the interface is queried by its IID, so slot 13 is SetDefaultEndpoint; the
    // pointer from `query` is released by wrapping it in IUnknown.
    unsafe {
        let client: IUnknown = CoCreateInstance(&POLICY_CLIENT, None, CLSCTX_ALL).ok()?;
        let mut policy = std::ptr::null_mut::<c_void>();
        client.query(&POLICY_IID, &mut policy).ok().ok()?;
        if policy.is_null() {
            return None;
        }
        let owner = IUnknown::from_raw(policy);
        let table = *(policy as *const *const usize);
        let call: SetDefault = std::mem::transmute(*table.add(SET_DEFAULT_ENDPOINT));
        let ok = [eConsole, eMultimedia, eCommunications]
            .iter()
            .all(|role| call(policy, PCWSTR(wide.as_ptr()), role.0).is_ok());
        drop(owner);
        ok.then_some(())
    }
}
