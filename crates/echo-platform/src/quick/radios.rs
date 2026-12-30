//! Wi-Fi and Bluetooth radios (Windows.Devices.Radios).
use echo_core::quick::Radio as Which;
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};

fn radios(which: Which) -> Vec<Radio> {
    let kind = super::pick(which, RadioKind::WiFi, RadioKind::Bluetooth);
    let Ok(all) = Radio::GetRadiosAsync().and_then(|op| op.join()) else { return Vec::new() };
    all.into_iter().filter(|r| r.Kind().is_ok_and(|k| k == kind)).collect()
}

/// `(wifi, bluetooth)`; `None` when the machine has no such radio.
pub fn read() -> (Option<bool>, Option<bool>) {
    (read_one(Which::Wifi), read_one(Which::Bluetooth))
}

pub fn read_one(which: Which) -> Option<bool> {
    let list = radios(which);
    (!list.is_empty()).then(|| list.iter().any(|r| r.State().is_ok_and(|s| s == RadioState::On)))
}

pub fn set(which: Which, on: bool) -> Option<()> {
    let state = if on { RadioState::On } else { RadioState::Off };
    let list = radios(which);
    if list.is_empty() {
        return None;
    }
    for radio in list {
        let status = radio.SetStateAsync(state).and_then(|op| op.join()).ok()?;
        if status != RadioAccessStatus::Allowed {
            return None;
        }
    }
    Some(())
}
