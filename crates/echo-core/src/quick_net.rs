//! Quick panel networking: Wi-Fi passwords and profiles, Bluetooth devices, the airplane memory.

/// How a network is secured, as far as the panel can set it up itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Auth {
    #[default]
    Open,
    Wpa2 {
        tkip: bool,
    },
    Wpa3,
    /// Enterprise, WEP and so on: Windows asks for the credentials.
    Other,
}

impl Auth {
    pub fn takes_password(self) -> bool {
        matches!(self, Auth::Wpa2 { .. } | Auth::Wpa3)
    }
}

/// A password that never shows up in logs.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

fn raw_key(p: &str) -> bool {
    p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Why Windows would refuse this password (an English interface text).
pub fn password_problem(p: &str) -> Option<&'static str> {
    if raw_key(p) || ((8..=63).contains(&p.len()) && p.bytes().all(|b| (0x20..0x7f).contains(&b))) {
        None
    } else {
        Some("The password must be 8 to 63 characters")
    }
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// A WLAN profile for a personal network; `None` when the security is not one we can set up.
pub fn profile_xml(ssid: &[u8], auth: Auth, password: &str) -> Option<String> {
    let (authentication, cipher) = match auth {
        Auth::Wpa2 { tkip } => ("WPA2PSK", if tkip { "TKIP" } else { "AES" }),
        Auth::Wpa3 => ("WPA3SAE", "AES"),
        Auth::Open | Auth::Other => return None,
    };
    let name = xml(&String::from_utf8_lossy(ssid));
    let hex: String = ssid.iter().map(|b| format!("{b:02X}")).collect();
    let kind = if raw_key(password) { "networkKey" } else { "passPhrase" };
    let key = xml(password);
    Some(format!(
        r#"<?xml version="1.0"?>
<WLANProfile xmlns="http://www.microsoft.com/networking/WLAN/profile/v1">
<name>{name}</name>
<SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig>
<connectionType>ESS</connectionType>
<connectionMode>auto</connectionMode>
<MSM><security>
<authEncryption><authentication>{authentication}</authentication><encryption>{cipher}</encryption><useOneX>false</useOneX></authEncryption>
<sharedKey><keyType>{kind}</keyType><protected>false</protected><keyMaterial>{key}</keyMaterial></sharedKey>
</security></MSM>
</WLANProfile>"#
    ))
}

/// The Windows calls behind joining a new network.
pub trait WlanOps {
    fn set_profile(&mut self, xml: &str) -> bool;
    fn connect_profile(&mut self) -> bool;
    fn connected(&mut self) -> bool;
    fn delete_profile(&mut self);
    /// One pause between two looks at the connection.
    fn wait(&mut self);
}

/// Looks at the connection this many times before giving up.
pub const CONNECT_TRIES: usize = 30;

/// Saves the profile, connects and waits; a profile that does not work is removed again.
pub fn join(ops: &mut dyn WlanOps, profile: &str) -> bool {
    if !ops.set_profile(profile) {
        return false;
    }
    if ops.connect_profile() {
        for _ in 0..CONNECT_TRIES {
            ops.wait();
            if ops.connected() {
                return true;
            }
        }
    }
    ops.delete_profile();
    false
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BtDevice {
    /// The device container: one physical device, whatever radios it uses.
    pub id: String,
    pub name: String,
    pub connected: bool,
    /// Percent, when the device reports it.
    pub battery: Option<u8>,
    /// Windows lets us connect and disconnect it (audio devices).
    pub switchable: bool,
}

/// One row per device; connected first, then by name.
pub fn tidy_devices(found: Vec<BtDevice>) -> Vec<BtDevice> {
    let mut list: Vec<BtDevice> = Vec::new();
    for d in found.into_iter().filter(|d| !d.name.is_empty()) {
        match list.iter_mut().find(|m| m.id == d.id) {
            Some(m) => {
                m.connected |= d.connected;
                m.switchable |= d.switchable;
                m.battery = m.battery.or(d.battery);
            }
            None => list.push(d),
        }
    }
    list.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.cmp(&b.name)));
    list
}

/// The radios that were on before airplane mode, as kept in the settings.
pub fn prior_to_setting(prior: Option<(bool, bool)>) -> String {
    let Some((wifi, bluetooth)) = prior else { return String::new() };
    [(wifi, "wifi"), (bluetooth, "bluetooth")].iter().filter(|r| r.0).map(|r| r.1).collect::<Vec<_>>().join(",")
}

pub fn prior_from_setting(value: &str) -> Option<(bool, bool)> {
    let has = |name| value.split(',').any(|v| v == name);
    let prior = (has("wifi"), has("bluetooth"));
    (prior.0 || prior.1).then_some(prior)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_and_profiles() {
        assert!(password_problem("short").is_some());
        assert!(password_problem("пароль-пароль").is_some());
        assert!(password_problem("long enough").is_none());
        assert!(password_problem(&"a".repeat(64)).is_none());
        assert!(password_problem(&"z".repeat(64)).is_some());
        let p = profile_xml(b"A&B", Auth::Wpa3, "pa<ss\"word").unwrap();
        assert!(p.contains("<name>A&amp;B</name>") && p.contains("<hex>412642</hex>"));
        assert!(p.contains("WPA3SAE") && p.contains("pa&lt;ss&quot;word") && p.contains("passPhrase"));
        assert!(profile_xml(b"x", Auth::Wpa2 { tkip: true }, &"0".repeat(64)).unwrap().contains("networkKey"));
        assert_eq!(profile_xml(b"x", Auth::Other, "password"), None);
        assert_eq!(format!("{:?}", Secret("hunter22".into())), "Secret(***)");
    }

    #[derive(Default)]
    struct Fake {
        connect_after: usize,
        waits: usize,
        deleted: bool,
    }
    impl WlanOps for Fake {
        fn set_profile(&mut self, _: &str) -> bool {
            true
        }
        fn connect_profile(&mut self) -> bool {
            true
        }
        fn connected(&mut self) -> bool {
            self.waits >= self.connect_after
        }
        fn delete_profile(&mut self) {
            self.deleted = true;
        }
        fn wait(&mut self) {
            self.waits += 1;
        }
    }

    #[test]
    fn a_profile_that_does_not_connect_is_removed() {
        let mut good = Fake { connect_after: 3, ..Fake::default() };
        assert!(join(&mut good, "") && !good.deleted);
        let mut wrong = Fake { connect_after: usize::MAX, ..Fake::default() };
        assert!(!join(&mut wrong, "") && wrong.deleted);
        assert_eq!(wrong.waits, CONNECT_TRIES);
    }

    #[test]
    fn devices_merge_and_memory_round_trips() {
        let d = |id: &str, connected, battery| BtDevice {
            id: id.into(),
            name: id.into(),
            connected,
            battery,
            switchable: false,
        };
        let got = tidy_devices(vec![d("b", false, None), d("a", false, None), d("b", true, Some(50))]);
        assert_eq!((got[0].id.as_str(), got[0].battery, got.len()), ("b", Some(50), 2));
        for prior in [None, Some((true, false)), Some((false, true)), Some((true, true))] {
            assert_eq!(prior_from_setting(&prior_to_setting(prior)), prior);
        }
        assert_eq!(prior_from_setting("junk"), None);
    }
}
