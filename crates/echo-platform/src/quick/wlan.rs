//! Native Wi-Fi: the network list, connecting, new personal networks and forgetting.
use echo_core::quick::{
    apply_connected_signal, connects_directly, merge_networks, signal_from_bars, Network, Wifi,
};
use echo_core::quick_net::{join, profile_xml, Auth, WlanOps};
use windows::core::{GUID, PCWSTR};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, HANDLE};
use windows::Win32::NetworkManagement::WiFi::*;

pub struct Wlan(HANDLE);

impl Drop for Wlan {
    fn drop(&mut self) {
        // SAFETY: the handle came from WlanOpenHandle and is closed once.
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

impl Wlan {
    pub fn open() -> Option<Self> {
        let (mut version, mut handle) = (0, HANDLE::default());
        // SAFETY: out parameters are valid locals.
        let code = unsafe { WlanOpenHandle(2, None, &mut version, &mut handle) };
        (code == 0).then_some(Self(handle))
    }

    fn interfaces(&self) -> Vec<GUID> {
        let mut list = std::ptr::null_mut::<WLAN_INTERFACE_INFO_LIST>();
        // SAFETY: on success Windows returns a list of `dwNumberOfItems` entries that we free.
        unsafe {
            if WlanEnumInterfaces(self.0, None, &mut list) != 0 || list.is_null() {
                return Vec::new();
            }
            let first = std::ptr::addr_of!((*list).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>();
            let ids =
                std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize).iter().map(|i| i.InterfaceGuid);
            let ids = ids.collect();
            WlanFreeMemory(list.cast());
            ids
        }
    }

    /// Saved profile names of one adapter.
    fn profiles(&self, interface: &GUID) -> Vec<String> {
        let mut list = std::ptr::null_mut::<WLAN_PROFILE_INFO_LIST>();
        // SAFETY: on success Windows allocates a list of `dwNumberOfItems` entries that we free.
        unsafe {
            let code = WlanGetProfileList(self.0, interface, None, &mut list);
            let out = if code == 0 && !list.is_null() {
                let first = std::ptr::addr_of!((*list).ProfileInfo).cast::<WLAN_PROFILE_INFO>();
                std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize)
                    .iter()
                    .filter_map(|info| {
                        let len = info.strProfileName.iter().position(|&c| c == 0).unwrap_or(info.strProfileName.len());
                        let name = String::from_utf16_lossy(&info.strProfileName[..len]);
                        (!name.is_empty()).then_some(name)
                    })
                    .collect()
            } else {
                Vec::new()
            };
            if !list.is_null() {
                WlanFreeMemory(list.cast());
            }
            out
        }
    }

    /// Raw entries of one adapter; `Err` carries the Windows error code.
    fn available(&self, interface: &GUID) -> Result<Vec<WLAN_AVAILABLE_NETWORK>, u32> {
        let mut list = std::ptr::null_mut::<WLAN_AVAILABLE_NETWORK_LIST>();
        // SAFETY: as above; entries are copied out before the list is freed.
        unsafe {
            let code = WlanGetAvailableNetworkList(self.0, interface, 0, None, &mut list);
            if code != 0 || list.is_null() {
                if !list.is_null() {
                    WlanFreeMemory(list.cast());
                }
                return Err(code);
            }
            let first = std::ptr::addr_of!((*list).Network).cast::<WLAN_AVAILABLE_NETWORK>();
            let out = std::slice::from_raw_parts(first, (*list).dwNumberOfItems as usize).to_vec();
            WlanFreeMemory(list.cast());
            Ok(out)
        }
    }

    pub fn read(&self) -> Wifi {
        let interfaces = self.interfaces();
        if interfaces.is_empty() {
            return Wifi::default();
        }
        let mut wifi = Wifi::default();
        let mut found = Vec::new();
        let mut profiles = Vec::new();
        for interface in &interfaces {
            profiles.extend(self.profiles(interface));
            match self.available(interface) {
                Ok(list) => found.extend(list.iter().map(network)),
                Err(code) => wifi.denied |= code == ERROR_ACCESS_DENIED.0,
            }
        }
        let (current, signal) = connected_profile();
        let fallback = wifi.denied && found.is_empty();
        wifi.networks = merge_networks(found, &profiles, &current, fallback);
        apply_connected_signal(&mut wifi.networks, &current, signal);
        wifi
    }

    /// Asks for a new scan; results show up in a later read.
    pub fn scan(&self) {
        for interface in self.interfaces() {
            // SAFETY: valid handle and interface id; no optional data.
            unsafe { WlanScan(self.0, &interface, None, None, None) };
        }
    }

    pub fn connect(&self, ssid: &str) -> Option<()> {
        for interface in self.interfaces() {
            if let Ok(list) = self.available(&interface) {
                let same = list.iter().filter(|n| network(n).ssid == ssid);
                // Prefer the entry that carries the saved profile.
                if let Some(entry) = same.max_by_key(|n| n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) {
                    let found = network(entry);
                    if !connects_directly(&found) {
                        return None;
                    }
                    let mut id = entry.dot11Ssid;
                    let parameters = WLAN_CONNECTION_PARAMETERS {
                        wlanConnectionMode: if found.saved {
                            wlan_connection_mode_profile
                        } else {
                            wlan_connection_mode_discovery_unsecure
                        },
                        strProfile: if found.saved { PCWSTR(entry.strProfileName.as_ptr()) } else { PCWSTR::null() },
                        pDot11Ssid: &mut id,
                        pDesiredBssidList: std::ptr::null_mut(),
                        dot11BssType: entry.dot11BssType,
                        dwFlags: 0,
                    };
                    // SAFETY: the profile name and SSID outlive the call, which copies them.
                    let code = unsafe { WlanConnect(self.0, &interface, &parameters, None) };
                    return (code == 0).then_some(());
                }
            }
            if self.profiles(&interface).iter().any(|p| p == ssid) {
                let name = wide(ssid);
                let parameters = WLAN_CONNECTION_PARAMETERS {
                    wlanConnectionMode: wlan_connection_mode_profile,
                    strProfile: PCWSTR(name.as_ptr()),
                    pDot11Ssid: std::ptr::null_mut(),
                    pDesiredBssidList: std::ptr::null_mut(),
                    dot11BssType: dot11_BSS_type_any,
                    dwFlags: 0,
                };
                // SAFETY: `name` is NUL-terminated and outlives the call, which copies it.
                let code = unsafe { WlanConnect(self.0, &interface, &parameters, None) };
                return (code == 0).then_some(());
            }
        }
        None
    }

    /// Saves a profile for a new personal network and waits for the connection.
    pub fn connect_new(&self, ssid: &str, password: &str) -> bool {
        for interface in self.interfaces() {
            let Ok(list) = self.available(&interface) else { continue };
            let Some(entry) = list.iter().find(|n| network(n).ssid == ssid) else { continue };
            let Some(profile) = profile_xml(ssid_bytes(entry), network(entry).auth, password) else { return false };
            let mut ops = Join { wlan: self, interface, entry: *entry, name: wide(ssid) };
            return join(&mut ops, &profile);
        }
        false
    }

    /// Removes the saved profile of `ssid` from every adapter that has it.
    pub fn forget(&self, ssid: &str) -> Option<()> {
        let mut done = None;
        for interface in self.interfaces() {
            let mut names: Vec<String> = self.profiles(&interface).into_iter().filter(|p| p == ssid).collect();
            if let Ok(list) = self.available(&interface) {
                for entry in list.iter().filter(|n| network(n).ssid == ssid && network(n).saved) {
                    let len = entry.strProfileName.iter().position(|&c| c == 0).unwrap_or(entry.strProfileName.len());
                    let name = String::from_utf16_lossy(&entry.strProfileName[..len]);
                    if !name.is_empty() && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
            for name in names {
                let wide_name = wide(&name);
                // SAFETY: valid handle, interface and NUL-terminated profile name.
                let code = unsafe { WlanDeleteProfile(self.0, &interface, PCWSTR(wide_name.as_ptr()), None) };
                if code == 0 {
                    done = Some(());
                }
            }
        }
        done
    }

    pub fn disconnect(&self) -> Option<()> {
        let mut done = None;
        for interface in self.interfaces() {
            // SAFETY: valid handle and interface id.
            if unsafe { WlanDisconnect(self.0, &interface, None) } == 0 {
                done = Some(());
            }
        }
        done
    }
}

/// One attempt to join a new network on one adapter.
struct Join<'a> {
    wlan: &'a Wlan,
    interface: GUID,
    entry: WLAN_AVAILABLE_NETWORK,
    /// Profile name (the SSID), NUL-terminated.
    name: Vec<u16>,
}

impl WlanOps for Join<'_> {
    fn set_profile(&mut self, xml: &str) -> bool {
        let xml = wide(xml);
        let mut reason = 0;
        // SAFETY: NUL-terminated strings that outlive the call.
        let code = unsafe {
            WlanSetProfile(
                self.wlan.0,
                &self.interface,
                WLAN_PROFILE_USER,
                PCWSTR(xml.as_ptr()),
                PCWSTR::null(),
                true,
                None,
                &mut reason,
            )
        };
        code == 0
    }

    fn connect_profile(&mut self) -> bool {
        let mut id = self.entry.dot11Ssid;
        let parameters = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(self.name.as_ptr()),
            pDot11Ssid: &mut id,
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: self.entry.dot11BssType,
            dwFlags: 0,
        };
        // SAFETY: the name and SSID outlive the call, which copies them.
        unsafe { WlanConnect(self.wlan.0, &self.interface, &parameters, None) == 0 }
    }

    fn connected(&mut self) -> bool {
        let ssid = network(&self.entry).ssid;
        self.wlan
            .available(&self.interface)
            .is_ok_and(|list| list.iter().map(network).any(|n| n.connected && n.ssid == ssid))
            || connected_profile().0 == ssid
    }

    fn delete_profile(&mut self) {
        // SAFETY: valid handle, interface and NUL-terminated name.
        unsafe { WlanDeleteProfile(self.wlan.0, &self.interface, PCWSTR(self.name.as_ptr()), None) };
    }

    fn wait(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

/// Connected Wi-Fi SSID and signal strength (0..=100, 0 = unknown) without location permission.
pub(super) fn connected_profile() -> (String, u8) {
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else {
        return (String::new(), 0);
    };
    if !profile.IsWlanConnectionProfile().unwrap_or(false) {
        return (String::new(), 0);
    }
    let Ok(details) = profile.WlanConnectionProfileDetails() else {
        return (String::new(), 0);
    };
    let Ok(ssid) = details.GetConnectedSsid() else {
        return (String::new(), 0);
    };
    let ssid = ssid.to_string_lossy();
    if ssid.is_empty() {
        return (String::new(), 0);
    }
    let bars = profile.GetSignalBars().and_then(|r| r.Value()).unwrap_or(0);
    (ssid, signal_from_bars(bars))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn ssid_bytes(n: &WLAN_AVAILABLE_NETWORK) -> &[u8] {
    let len = (n.dot11Ssid.uSSIDLength as usize).min(n.dot11Ssid.ucSSID.len());
    &n.dot11Ssid.ucSSID[..len]
}

fn auth(n: &WLAN_AVAILABLE_NETWORK) -> Auth {
    if !n.bSecurityEnabled.as_bool() {
        return Auth::Open;
    }
    match n.dot11DefaultAuthAlgorithm {
        DOT11_AUTH_ALGO_RSNA_PSK => Auth::Wpa2 { tkip: n.dot11DefaultCipherAlgorithm == DOT11_CIPHER_ALGO_TKIP },
        DOT11_AUTH_ALGO_WPA3_SAE => Auth::Wpa3,
        _ => Auth::Other,
    }
}

fn network(n: &WLAN_AVAILABLE_NETWORK) -> Network {
    Network {
        ssid: String::from_utf8_lossy(ssid_bytes(n)).into_owned(),
        auth: auth(n),
        signal: n.wlanSignalQuality.min(100) as u8,
        secured: n.bSecurityEnabled.as_bool(),
        connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
        saved: n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
    }
}
