//! What Windows says about the internet connection in use: its kind and name, whether the traffic
//! is paid or limited, and whether it goes through a VPN. Asks only Windows; sends nothing.

use echo_core::speedtest::{is_vpn, Link};
use windows::core::{s, w, PCWSTR};
use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
use windows::Win32::Foundation::FreeLibrary;
use windows::Win32::NetworkManagement::IpHelper::{GetBestInterfaceEx, GetIfEntry2, MIB_IF_ROW2};
use windows::Win32::NetworkManagement::Rras::RASCONNW;
use windows::Win32::Networking::WinSock::{AF_INET, IN_ADDR, SOCKADDR_IN};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetFacts {
    pub link: Link,
    pub metered: bool,
    pub vpn: bool,
}

/// May take some milliseconds: not for the UI thread.
pub fn read() -> NetFacts {
    let (kind, hardware) = route().map_or((None, false), |(kind, hardware)| (Some(kind), hardware));
    let (vpn_dials, other_dials) = if kind == Some(echo_core::speedtest::IF_TYPE_PPP) { dials() } else { (0, 0) };
    let vpn = is_vpn(kind, hardware, vpn_dials, other_dials);
    let (link, metered) = profile().unwrap_or_default();
    NetFacts { link, metered, vpn }
}

fn profile() -> windows::core::Result<(Link, bool)> {
    let profile = NetworkInformation::GetInternetConnectionProfile()?;
    let metered = profile.GetConnectionCost().is_ok_and(|cost| {
        cost.NetworkCostType().is_ok_and(|t| t == NetworkCostType::Fixed || t == NetworkCostType::Variable)
            || cost.Roaming().unwrap_or(false)
            || cost.OverDataLimit().unwrap_or(false)
    });
    let link = if profile.IsWlanConnectionProfile().unwrap_or(false) {
        Link::Wifi(crate::quick::connected_ssid())
    } else if profile.IsWwanConnectionProfile().unwrap_or(false) {
        Link::Mobile
    } else if profile.NetworkAdapter().and_then(|a| a.IanaInterfaceType()).is_ok_and(|t| t == 6) {
        Link::Ethernet
    } else {
        Link::Unknown
    };
    Ok((link, metered))
}

/// `ifType` of the adapter packets to a public address leave through, and whether it is hardware.
fn route() -> Option<(u32, bool)> {
    let to = SOCKADDR_IN {
        sin_family: AF_INET,
        // Any public address will do: only the routing table is read.
        sin_addr: IN_ADDR {
            S_un: windows::Win32::Networking::WinSock::IN_ADDR_0 { S_addr: u32::from_ne_bytes([1, 1, 1, 1]) },
        },
        ..Default::default()
    };
    let mut row = MIB_IF_ROW2::default();
    // SAFETY: the address and the row are ours and outlive the calls; the row says which adapter.
    unsafe {
        if GetBestInterfaceEx(std::ptr::from_ref(&to).cast(), &mut row.InterfaceIndex) != 0
            || GetIfEntry2(&mut row).0 != 0
        {
            return None;
        }
    }
    Some((row.Type, row.InterfaceAndOperStatusFlags._bitfield & 1 != 0))
}

/// Active dial-up connections: VPN ones and others (DSL, modem).
fn dials() -> (usize, usize) {
    type Enum = unsafe extern "system" fn(*mut RASCONNW, *mut u32, *mut u32) -> u32;
    // SAFETY: a system library, loaded only here because linking to it would load it at every
    // start; the function has the documented signature and is not used after FreeLibrary.
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("rasapi32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return (0, 0) };
        let mut list = [RASCONNW { dwSize: size_of::<RASCONNW>() as u32, ..Default::default() }; 8];
        let (mut bytes, mut count) = (size_of_val(&list) as u32, 0);
        let code = GetProcAddress(library, s!("RasEnumConnectionsW")).map(|f| {
            let list_connections: Enum = std::mem::transmute(f);
            list_connections(list.as_mut_ptr(), &mut bytes, &mut count)
        });
        let _ = FreeLibrary(library);
        if code != Some(0) {
            return (0, 0);
        }
        let list = &list[..(count as usize).min(list.len())];
        let vpn = list.iter().filter(|c| {
            // Copied out: the structure is packed.
            let kind = c.szDeviceType;
            PCWSTR(kind.as_ptr()).to_string().is_ok_and(|k| k.eq_ignore_ascii_case("vpn"))
        });
        let vpn = vpn.count();
        (vpn, list.len() - vpn)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_answers_quickly_and_the_same_twice() {
        let started = std::time::Instant::now();
        let first = super::read();
        assert_eq!(super::read(), first);
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        let (vpn, other) = super::dials();
        assert!(vpn + other <= 8);
    }
}
