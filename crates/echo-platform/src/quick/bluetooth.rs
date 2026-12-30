//! Paired Bluetooth devices. Windows has no general "connect"; audio endpoints in the
//! device's container whose driver answers `BASICSUPPORT` for reconnect (classic and LE Audio)
//! take the kernel-streaming reconnect/disconnect requests the sound flyout itself uses.
use echo_core::quick_net::{tidy_devices, BtDevice};
use std::collections::HashMap;
use windows::core::{Interface, GUID, HSTRING};
use windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
use windows::Foundation::{IPropertyValue, IReference};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_ContainerId;
use windows::Win32::Media::Audio::{
    eAll, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    DEVICE_STATE_UNPLUGGED,
};
use windows::Win32::Media::KernelStreaming::{
    IKsControl, KSPROPSETID_BtAudio, KSIDENTIFIER, KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT,
    KSPROPERTY_TYPE_BASICSUPPORT, KSPROPERTY_TYPE_GET,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};
use windows_collections::{IIterable, IMapView};

const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const AEP_CONTAINER: &str = "System.Devices.Aep.ContainerId";
const CONTAINER: &str = "System.Devices.ContainerId";
/// DEVPKEY_Bluetooth_Battery.
const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

type Properties = IMapView<HSTRING, windows::core::IInspectable>;

fn value(p: &Properties, key: &str) -> Option<IPropertyValue> {
    p.Lookup(&HSTRING::from(key)).ok()?.cast().ok()
}

/// Containers are compared as lower-case text without braces.
fn container(p: &Properties, key: &str) -> Option<String> {
    let inspectable = p.Lookup(&HSTRING::from(key)).ok()?;
    let guid = inspectable.cast::<IReference<GUID>>().ok()?.Value().ok()?;
    Some(name_of(guid))
}

fn name_of(guid: GUID) -> String {
    format!("{guid:?}").trim_matches(['{', '}']).to_ascii_lowercase()
}

fn find(filter: &HSTRING, extra: &[&str], kind: DeviceInformationKind) -> Vec<DeviceInformation> {
    let extra: IIterable<HSTRING> = extra.iter().map(|k| HSTRING::from(*k)).collect::<Vec<_>>().into();
    DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(filter, &extra, kind)
        .and_then(|op| op.join())
        .map(|all| all.into_iter().collect())
        .unwrap_or_default()
}

fn batteries() -> HashMap<String, u8> {
    let filter = HSTRING::from("System.Devices.DeviceInstanceId:~<\"BTH\"");
    find(&filter, &[CONTAINER, BATTERY], DeviceInformationKind::Device)
        .iter()
        .filter_map(|d| {
            let p = d.Properties().ok()?;
            let level = value(&p, BATTERY)?.GetUInt8().ok()?;
            Some((container(&p, CONTAINER)?, level.min(100)))
        })
        .collect()
}

fn bt_property(id: u32, flags: u32) -> KSIDENTIFIER {
    let mut property = KSIDENTIFIER::default();
    property.Anonymous.Anonymous.Set = KSPROPSETID_BtAudio;
    property.Anonymous.Anonymous.Id = id;
    property.Anonymous.Anonymous.Flags = flags;
    property
}

/// Asks the driver if it knows `KSPROPERTY_ONESHOT_RECONNECT`; does not change connection state.
fn supports_reconnect(control: &IKsControl) -> bool {
    let property = bt_property(KSPROPERTY_ONESHOT_RECONNECT.0 as u32, KSPROPERTY_TYPE_BASICSUPPORT);
    let mut support = 0u32;
    let mut returned = 0;
    // SAFETY: `property` is a valid identifier; `support` is a 4-byte output buffer for BASICSUPPORT.
    unsafe {
        control.KsProperty(
            &property,
            size_of::<KSIDENTIFIER>() as u32,
            std::ptr::from_mut(&mut support).cast(),
            size_of::<u32>() as u32,
            &mut returned,
        )
    }
    .is_ok()
}

/// Audio endpoints in `wanted` containers whose driver answers `BASICSUPPORT` for reconnect.
fn audio_controls(wanted: &[&str]) -> Vec<(String, IKsControl)> {
    let mut list = Vec::new();
    if wanted.is_empty() {
        return list;
    }
    // SAFETY: COM calls on interfaces created here; the returned id string is freed once.
    unsafe {
        let Ok(all) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return list;
        };
        let states = windows::Win32::Media::Audio::DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0);
        let Ok(endpoints) = all.EnumAudioEndpoints(eAll, states) else { return list };
        for i in 0..endpoints.GetCount().unwrap_or(0) {
            let control = || -> Option<(String, IKsControl)> {
                let endpoint: IMMDevice = endpoints.Item(i).ok()?;
                let value = endpoint.OpenPropertyStore(STGM_READ).ok()?.GetValue(&PKEY_Device_ContainerId).ok()?;
                let guid = *value.Anonymous.Anonymous.Anonymous.puuid.as_ref()?;
                let id = name_of(guid);
                if !wanted.contains(&id.as_str()) {
                    return None;
                }
                let topology: IDeviceTopology = endpoint.Activate(CLSCTX_ALL, None).ok()?;
                let other = topology.GetConnector(0).ok()?.GetDeviceIdConnectedTo().ok()?;
                let device = all.GetDevice(other);
                CoTaskMemFree(Some(other.0.cast()));
                let control: IKsControl = device.ok()?.Activate(CLSCTX_ALL, None).ok()?;
                supports_reconnect(&control).then_some((id, control))
            };
            list.extend(control());
        }
    }
    list
}

pub fn devices() -> Vec<BtDevice> {
    let selectors = [
        BluetoothDevice::GetDeviceSelectorFromPairingState(true),
        BluetoothLEDevice::GetDeviceSelectorFromPairingState(true),
    ];
    let found: Vec<DeviceInformation> = selectors
        .into_iter()
        .filter_map(Result::ok)
        .flat_map(|s| find(&s, &[CONNECTED, AEP_CONTAINER], DeviceInformationKind::AssociationEndpoint))
        .collect();
    let paired: Vec<(String, bool, String)> = found
        .iter()
        .filter_map(|d| {
            let p = d.Properties().ok()?;
            let name = d.Name().ok()?.to_string_lossy();
            let connected = value(&p, CONNECTED).and_then(|v| v.GetBoolean().ok()).unwrap_or(false);
            let id = container(&p, AEP_CONTAINER).unwrap_or_else(|| d.Id().unwrap_or_default().to_string_lossy());
            Some((name, connected, id))
        })
        .collect();
    if paired.is_empty() {
        return Vec::new();
    }
    let battery = batteries();
    let wanted: Vec<&str> = paired.iter().map(|(_, _, id)| id.as_str()).collect();
    let audio = audio_controls(&wanted);
    let list = paired
        .into_iter()
        .map(|(name, connected, id)| BtDevice {
            battery: battery.get(&id).copied(),
            switchable: audio.iter().any(|a| a.0 == id),
            id,
            name,
            connected,
        })
        .collect();
    tidy_devices(list)
}

pub fn switch(id: &str, connect: bool) -> Option<()> {
    let request = if connect { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT };
    let property = bt_property(request.0 as u32, KSPROPERTY_TYPE_GET);
    let mut done = None;
    for (_, control) in audio_controls(&[id]) {
        let mut returned = 0;
        // SAFETY: the property has no data; the sizes describe the locals.
        let sent = unsafe {
            control.KsProperty(&property, size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut returned)
        };
        if sent.is_ok() {
            done = Some(());
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_name_and_bt_property() {
        let guid = GUID::from_u128(0x00112233_4455_6677_8899_aabbccddeeff);
        assert_eq!(name_of(guid), "00112233-4455-6677-8899-aabbccddeeff");

        let prop = bt_property(KSPROPERTY_ONESHOT_RECONNECT.0 as u32, KSPROPERTY_TYPE_BASICSUPPORT);
        // SAFETY: `Anonymous.Anonymous` is the variant initialized by `bt_property`.
        let inner = unsafe { prop.Anonymous.Anonymous };
        assert_eq!(inner.Set, KSPROPSETID_BtAudio);
        assert_eq!(inner.Id, KSPROPERTY_ONESHOT_RECONNECT.0 as u32);
        assert_eq!(inner.Flags, KSPROPERTY_TYPE_BASICSUPPORT);
    }
}
