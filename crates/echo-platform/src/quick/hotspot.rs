//! Mobile hotspot (Windows.Networking.NetworkOperators), sharing the current internet connection.
use windows::Networking::Connectivity::NetworkInformation;
use windows::Networking::NetworkOperators::{
    NetworkOperatorTetheringManager as Manager, TetheringCapability, TetheringOperationStatus,
    TetheringOperationalState,
};

fn manager() -> Option<Manager> {
    let profile = NetworkInformation::GetInternetConnectionProfile().ok()?;
    let capability = Manager::GetTetheringCapabilityFromConnectionProfile(&profile).ok()?;
    if capability != TetheringCapability::Enabled {
        return None;
    }
    Manager::CreateFromConnectionProfile(&profile).ok()
}

/// `None` when there is no connection to share or the adapter cannot.
pub fn read() -> Option<bool> {
    Some(manager()?.TetheringOperationalState().ok()? != TetheringOperationalState::Off)
}

pub fn set(on: bool) -> Option<()> {
    let manager = manager()?;
    let operation = if on { manager.StartTetheringAsync() } else { manager.StopTetheringAsync() };
    let result = operation.ok()?.join().ok()?;
    (result.Status().ok()? == TetheringOperationStatus::Success).then_some(())
}
