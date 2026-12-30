//! Internet speed test: what is counted, when to stop and what to say. The transfer itself is in
//! `echo-brain`, the popup and the bar widget in the app.

pub mod face;
pub mod history;
pub mod measure;
pub mod state;

pub use history::{Entry, History};
pub use state::{Failure, Live, Outcome, Phase, Stage};

use crate::i18n::{tr, tr_args, tr_in};
use std::time::Duration;

/// How long and how much one test may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Download and upload, each.
    pub phase: Duration,
    /// How long uploads under way may still take after that.
    pub grace: Duration,
    pub ping: Duration,
    /// The whole test.
    pub total: Duration,
    /// Silence in the middle of a transfer.
    pub stall: Duration,
    pub down_bytes: u64,
    pub up_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            phase: Duration::from_secs(8),
            grace: Duration::from_millis(2500),
            ping: Duration::from_secs(4),
            total: Duration::from_secs(25),
            stall: Duration::from_secs(4),
            down_bytes: 400_000_000,
            up_bytes: 200_000_000,
        }
    }
}

pub fn down_label() -> &'static str {
    tr_in("speed", "Download")
}

pub fn up_label() -> &'static str {
    tr_in("speed", "Upload")
}

/// `0.94`, `9.41`, `94.1`, `941`; a dash for what is not a speed.
pub fn speed_text(mbps: f64) -> String {
    if !mbps.is_finite() || mbps < 0.0 {
        return "—".into();
    }
    // Rounded first, so 9.996 does not become "10.00".
    if mbps < 9.995 {
        format!("{mbps:.2}")
    } else if mbps < 99.95 {
        format!("{mbps:.1}")
    } else {
        format!("{mbps:.0}")
    }
}

pub fn speed_with_unit(mbps: Option<f64>) -> String {
    mbps.map_or_else(|| "—".into(), |v| format!("{} {}", speed_text(v), tr("Mbit/s")))
}

pub fn ms_text(ms: Option<f64>) -> String {
    match ms.filter(|v| v.is_finite() && *v >= 0.0) {
        Some(v) if v < 9.95 => format!("{v:.1} {}", tr("ms")),
        Some(v) => format!("{v:.0} {}", tr("ms")),
        None => "—".into(),
    }
}

/// Traffic in decimal megabytes, as providers count it.
pub fn traffic_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    let n = if mb < 9.95 { format!("{mb:.1}") } else { format!("{mb:.0}") };
    tr_args("{size} MB used", &[("size", &n)])
}

/// Where a speed stands on the gauge, 0..=1: each tenfold takes the same part, 1 Mbit/s to 1 Gbit/s.
pub fn gauge_share(mbps: f64) -> f32 {
    if !mbps.is_finite() || mbps <= 0.0 {
        return 0.0;
    }
    ((1.0 + mbps).log10() / 3.0).clamp(0.0, 1.0) as f32
}

/// `Kyiv (KBP)` for Cloudflare's airport code of the data centre that answered.
pub fn colo_text(code: &str) -> String {
    let city = match code {
        "KBP" => tr("Kyiv"),
        "WAW" => tr("Warsaw"),
        "FRA" => tr("Frankfurt"),
        "VIE" => tr("Vienna"),
        "PRG" => tr("Prague"),
        "BUD" => tr("Budapest"),
        "OTP" => tr("Bucharest"),
        "SOF" => tr("Sofia"),
        "RMO" => tr("Chisinau"),
        "BER" => tr("Berlin"),
        "MUC" => tr("Munich"),
        "AMS" => tr("Amsterdam"),
        "CDG" => tr("Paris"),
        "LHR" => tr("London"),
        "MXP" => tr("Milan"),
        "ARN" => tr("Stockholm"),
        "IST" => tr("Istanbul"),
        _ => return code.into(),
    };
    format!("{city} ({code})")
}

/// Three capital letters and nothing else: the header is not ours, and it goes to the screen and
/// into a file.
pub fn clean_colo(raw: &str) -> Option<String> {
    let code = raw.trim();
    (code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())).then(|| code.to_string())
}

/// The kind of connection Windows says the internet goes through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    Wifi(String),
    Ethernet,
    Mobile,
    #[default]
    Unknown,
}

impl Link {
    pub fn name(&self) -> String {
        match self {
            Link::Wifi(ssid) if !ssid.trim().is_empty() => ssid.trim().into(),
            Link::Wifi(_) => "Wi-Fi".into(),
            Link::Ethernet => "Ethernet".into(),
            Link::Mobile => tr("Mobile network").into(),
            Link::Unknown => tr("Network").into(),
        }
    }
}

/// `ifType` of the adapter Windows would send a packet to the internet through.
pub const IF_TYPE_PPP: u32 = 23;
pub const IF_TYPE_PROP_VIRTUAL: u32 = 53;
pub const IF_TYPE_TUNNEL: u32 = 131;

/// Whether the internet goes through a VPN. Only what is certain: a tunnel adapter on the route, or
/// a dial-up one while Windows has a VPN connection and no other dial-up (DSL is one too).
/// An Ethernet-like virtual adapter may be a VPN or a virtual switch, so it says nothing.
pub fn is_vpn(route_if_type: Option<u32>, hardware: bool, vpn_dials: usize, other_dials: usize) -> bool {
    match route_if_type {
        Some(IF_TYPE_TUNNEL | IF_TYPE_PROP_VIRTUAL) => !hardware,
        Some(IF_TYPE_PPP) => vpn_dials > 0 && other_dials == 0,
        _ => false,
    }
}

/// "Measured through the VPN"; `None` for a direct test.
pub fn via_text(proxy: bool, vpn: bool) -> Option<&'static str> {
    match (proxy, vpn) {
        (true, true) => Some(tr("Measured through the proxy and the VPN")),
        (true, false) => Some(tr("Measured through the proxy")),
        (false, true) => Some(tr("Measured through the VPN")),
        (false, false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short_and_nonsense_is_a_dash() {
        for (v, want) in
            [(0.0, "0.00"), (0.944, "0.94"), (9.996, "10.0"), (94.06, "94.1"), (99.96, "100"), (941.4, "941")]
        {
            assert_eq!(speed_text(v), want);
        }
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(speed_text(bad), "—");
            assert_eq!(ms_text(Some(bad)), "—");
            assert_eq!(gauge_share(bad), 0.0);
        }
        assert_eq!(ms_text(None), "—");
        assert_eq!(speed_with_unit(None), "—");
    }

    #[test]
    fn the_gauge_grows_and_stays_inside() {
        let at: Vec<f32> = [0.1, 1.0, 10.0, 100.0, 1000.0, 1e9].map(gauge_share).into();
        assert!(at.windows(2).all(|w| w[0] <= w[1]) && at[5] == 1.0, "{at:?}");
    }

    #[test]
    fn only_an_airport_code_is_taken_from_the_answer() {
        assert_eq!(clean_colo(" KBP "), Some("KBP".into()));
        for bad in ["", "kbp", "KBPX", "<b>", "203.0.113.7", "К1Б"] {
            assert_eq!(clean_colo(bad), None, "{bad}");
        }
        assert_eq!(colo_text("XYZ"), "XYZ");
    }

    #[test]
    fn a_vpn_is_named_only_when_certain() {
        assert!(is_vpn(Some(IF_TYPE_TUNNEL), false, 0, 0));
        assert!(is_vpn(Some(IF_TYPE_PROP_VIRTUAL), false, 0, 0), "WireGuard");
        assert!(is_vpn(Some(IF_TYPE_PPP), false, 1, 0));
        assert!(!is_vpn(Some(IF_TYPE_PPP), false, 0, 1), "DSL");
        assert!(!is_vpn(Some(IF_TYPE_PPP), false, 1, 1), "either");
        assert!(!is_vpn(Some(6), false, 1, 0), "a virtual switch, a VPN beside the route");
        assert!(!is_vpn(Some(71), true, 0, 0) && !is_vpn(None, false, 1, 0));
    }

    #[test]
    fn networks_have_names() {
        assert_eq!(Link::Wifi("Home".into()).name(), "Home");
        assert_eq!(Link::Wifi(" ".into()).name(), "Wi-Fi");
        assert_eq!(Link::Ethernet.name(), "Ethernet");
    }
}
