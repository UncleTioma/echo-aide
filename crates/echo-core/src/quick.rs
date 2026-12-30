//! Quick panel: block models, tile paging and command decisions.

use crate::quick_net::{Auth, BtDevice, Secret};

/// Tiles on one page of the panel (two columns, three rows).
pub const TILES_PER_PAGE: usize = 6;
/// Rows of a detail list on one page.
pub const ROWS_PER_PAGE: usize = 7;

pub const CAST_URI: &str = "ms-settings-connectabledevices:devicediscovery";
pub const NIGHT_LIGHT_URI: &str = "ms-settings:nightlight";
pub const ENERGY_SAVER_URI: &str = "ms-settings:batterysaver";
pub const ACCESSIBILITY_URI: &str = "ms-settings:easeofaccess";
pub const BLUETOOTH_URI: &str = "ms-settings:bluetooth";
pub const LOCATION_URI: &str = "ms-settings:privacy-location";
/// Windows' own network flyout: for networks the panel cannot set up.
pub const NETWORKS_URI: &str = "ms-availablenetworks:";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    /// 0..=100.
    pub signal: u8,
    pub secured: bool,
    pub connected: bool,
    pub saved: bool,
    pub auth: Auth,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    /// `None`: no adapter or radio.
    pub radio: Option<bool>,
    /// Windows refuses the list while location access is off.
    pub denied: bool,
    pub networks: Vec<Network>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    pub id: String,
    pub name: String,
    pub level: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub current: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode {
    Efficiency,
    Balanced,
    Performance,
}
impl PowerMode {
    pub const ALL: [PowerMode; 3] = [PowerMode::Efficiency, PowerMode::Balanced, PowerMode::Performance];
    /// English interface text.
    pub fn label(self) -> &'static str {
        match self {
            PowerMode::Efficiency => "Best efficiency",
            PowerMode::Balanced => "Balanced",
            PowerMode::Performance => "Best performance",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    Internal,
    Clone,
    Extend,
    External,
}
impl Projection {
    pub const ALL: [Projection; 4] =
        [Projection::Internal, Projection::Clone, Projection::Extend, Projection::External];
    pub fn label(self) -> &'static str {
        match self {
            Projection::Internal => "PC screen only",
            Projection::Clone => "Duplicate",
            Projection::Extend => "Extend",
            Projection::External => "Second screen only",
        }
    }
}

/// Everything the panel shows that the bar does not already know.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuickState {
    pub wifi: Wifi,
    pub bluetooth: Option<bool>,
    /// Paired Bluetooth devices.
    pub devices: Vec<BtDevice>,
    /// Mobile hotspot; `None`: not supported.
    pub hotspot: Option<bool>,
    pub displays: Vec<Display>,
    /// `None`: no screen supports HDR.
    pub hdr: Option<bool>,
    pub outputs: Vec<Output>,
    pub power: Option<PowerMode>,
    pub projection: Option<Projection>,
    pub dark: Option<bool>,
}

impl QuickState {
    /// `None` without any radio; on when every present radio is off.
    pub fn airplane(&self) -> Option<bool> {
        let radios = [self.wifi.radio, self.bluetooth];
        radios.iter().any(Option::is_some).then(|| !radios.contains(&Some(true)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Radio {
    Wifi,
    Bluetooth,
}

/// A change to the system (or `Refresh`), run off the UI thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Refresh,
    Connect(String),
    Disconnect,
    /// Joins a new secured network.
    ConnectNew {
        ssid: String,
        password: Secret,
    },
    Forget(String),
    /// Keep the network list fresh (the Wi-Fi page is open); handled by the worker.
    Watch(bool),
    Device {
        id: String,
        connect: bool,
    },
    Hotspot(bool),
    SetRadio(Radio, bool),
    Airplane(bool),
    Brightness {
        display: String,
        level: u8,
    },
    Hdr(bool),
    Output(String),
    Power(PowerMode),
    Project(Projection),
    Dark(bool),
}

/// Drops commands a later one makes pointless, e.g. the steps of a slider drag.
pub fn coalesce(commands: Vec<Command>) -> Vec<Command> {
    let superseded = |i: usize| match &commands[i] {
        Command::Refresh => commands[i + 1..].contains(&Command::Refresh),
        Command::Brightness { display, .. } => {
            commands[i + 1..].iter().any(|c| matches!(c, Command::Brightness { display: d, .. } if d == display))
        }
        _ => false,
    };
    (0..commands.len()).filter(|&i| !superseded(i)).map(|i| commands[i].clone()).collect()
}

/// Which radios to switch for airplane mode. `prior` holds what was on before it.
pub fn airplane_plan(
    on: bool,
    now: (Option<bool>, Option<bool>),
    prior: &mut Option<(bool, bool)>,
) -> Vec<(Radio, bool)> {
    let radios = [(Radio::Wifi, now.0), (Radio::Bluetooth, now.1)];
    if on {
        let seen = (now.0 == Some(true), now.1 == Some(true));
        // Already all off: keep what was remembered.
        if seen.0 || seen.1 {
            *prior = Some(seen);
        }
        radios.iter().filter(|r| r.1 == Some(true)).map(|r| (r.0, false)).collect()
    } else {
        // Without a memory both come back.
        let (wifi, bluetooth) = prior.take().filter(|p| p.0 || p.1).unwrap_or((true, true));
        let wanted = [wifi, bluetooth];
        radios.iter().zip(wanted).filter(|(r, w)| *w && r.1 == Some(false)).map(|(r, _)| (r.0, true)).collect()
    }
}

/// Maps WinRT `GetSignalBars()` (0..=5) to 0..=100; 0 stays 0 (unknown).
pub fn signal_from_bars(bars: u8) -> u8 {
    bars.min(5) * 20
}

/// Fills the signal of the connected network when the scan did not provide one
/// (location permission is off). A signal from the scan is never overwritten.
pub fn apply_connected_signal(networks: &mut [Network], current: &str, signal: u8) {
    if current.is_empty() || signal == 0 {
        return;
    }
    let signal = signal.min(100);
    for n in networks {
        if n.ssid == current && n.signal == 0 {
            n.signal = signal;
        }
    }
}

fn sort_networks(list: &mut [Network]) {
    list.sort_by(|a, b| {
        (b.connected, b.saved, b.signal).cmp(&(a.connected, a.saved, a.signal)).then_with(|| a.ssid.cmp(&b.ssid))
    });
}

/// One row per SSID (the strongest, keeping flags); connected first, then saved, then signal.
pub fn tidy_networks(found: Vec<Network>) -> Vec<Network> {
    let mut list: Vec<Network> = Vec::new();
    for n in found.into_iter().filter(|n| !n.ssid.is_empty()) {
        match list.iter_mut().find(|m| m.ssid == n.ssid) {
            Some(m) => {
                m.signal = m.signal.max(n.signal);
                m.connected |= n.connected;
                m.saved |= n.saved;
                m.secured |= n.secured;
                if m.auth == Auth::Open {
                    m.auth = n.auth;
                }
            }
            None => list.push(n),
        }
    }
    sort_networks(&mut list);
    list
}

/// Merges scanned networks, saved profile names, and the connected SSID.
/// When `location_denied` is true, scanned results are ignored and saved profiles are listed instead.
pub fn merge_networks(
    scanned: Vec<Network>,
    saved_profiles: &[String],
    current_ssid: &str,
    location_denied: bool,
) -> Vec<Network> {
    use std::collections::HashSet;
    let saved_set: HashSet<&str> =
        saved_profiles.iter().map(String::as_str).filter(|p| !p.is_empty()).collect();
    let mut list: Vec<Network> = Vec::new();
    if location_denied {
        for p in saved_profiles.iter().filter(|p| !p.is_empty()) {
            if !list.iter().any(|n| n.ssid == *p) {
                list.push(Network { ssid: p.clone(), saved: true, ..Network::default() });
            }
        }
    } else {
        for mut n in scanned.into_iter().filter(|n| !n.ssid.is_empty()) {
            n.signal = n.signal.min(100);
            match list.iter_mut().find(|m| m.ssid == n.ssid) {
                Some(m) => {
                    let saved = m.saved || n.saved;
                    let connected = m.connected || n.connected;
                    let prefer_new = n.signal > m.signal
                        || (n.signal == m.signal && !connects_directly(m) && connects_directly(&n));
                    if prefer_new {
                        *m = n;
                    }
                    m.saved = saved;
                    m.connected = connected;
                }
                None => list.push(n),
            }
        }
        for n in &mut list {
            if saved_set.contains(n.ssid.as_str()) {
                n.saved = true;
            }
        }
    }
    if !current_ssid.is_empty() {
        match list.iter_mut().find(|n| n.ssid == current_ssid) {
            Some(n) => n.connected = true,
            None => list.push(Network {
                ssid: current_ssid.to_owned(),
                connected: true,
                saved: saved_set.contains(current_ssid),
                ..Network::default()
            }),
        }
    }
    sort_networks(&mut list);
    list
}

/// Saved and open networks connect from the panel; a new secured one needs a password.
pub fn connects_directly(n: &Network) -> bool {
    n.saved || !n.secured
}

/// The panel's level closest to `percent`.
pub fn nearest_level(percent: u8, levels: &[u8]) -> Option<u8> {
    levels.iter().copied().min_by_key(|l| l.abs_diff(percent))
}

/// A raw DDC range as percent.
pub fn ddc_percent(min: u32, current: u32, max: u32) -> u8 {
    if max <= min {
        return 0;
    }
    let span = u64::from(max - min);
    let above = u64::from(current.clamp(min, max) - min);
    ((above * 100 + span / 2) / span) as u8
}

pub fn ddc_value(min: u32, max: u32, percent: u8) -> u32 {
    let span = u64::from(max.saturating_sub(min));
    min + ((span * u64::from(percent.min(100)) + 50) / 100) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Wifi,
    Bluetooth,
    Airplane,
    Hotspot,
    Theme,
    Sound,
    Projection,
    Power,
    Hdr,
    Cast,
    NightLight,
    EnergySaver,
    Accessibility,
}

/// Blocks this machine can offer, in the old panel's order.
pub fn tiles(state: &QuickState) -> Vec<Tile> {
    let mut list = Vec::new();
    let mut add = |ok: bool, tile: Tile| {
        if ok {
            list.push(tile);
        }
    };
    add(state.wifi.radio.is_some(), Tile::Wifi);
    add(state.bluetooth.is_some(), Tile::Bluetooth);
    add(state.airplane().is_some(), Tile::Airplane);
    add(state.hotspot.is_some(), Tile::Hotspot);
    add(state.dark.is_some(), Tile::Theme);
    add(!state.outputs.is_empty(), Tile::Sound);
    add(state.projection.is_some(), Tile::Projection);
    add(state.power.is_some(), Tile::Power);
    add(state.hdr.is_some(), Tile::Hdr);
    for tile in [Tile::Cast, Tile::NightLight, Tile::EnergySaver, Tile::Accessibility] {
        add(true, tile);
    }
    list
}

/// Wheel events closer than this to the last page turn are ignored (as the old panel).
pub const WHEEL_DEBOUNCE_MS: u64 = 250;
/// One notch of the Windows wheel; finer deltas add up to it.
const WHEEL_STEP: i32 = 120;

/// The wheel over paged tiles: one page per gesture, no wrap at the ends.
#[derive(Clone, Copy, Debug, Default)]
pub struct PageWheel {
    turned: Option<u64>,
    last: u64,
    sum: i32,
}

impl PageWheel {
    /// The page after a wheel event. `delta` is the Windows one: negative is wheel down,
    /// which shows the next page.
    pub fn turn(&mut self, delta: i32, now: u64, page: usize, pages: usize) -> usize {
        let last = pages.saturating_sub(1);
        let page = page.min(last);
        // A pause or a change of direction starts a new gesture.
        if now.saturating_sub(self.last) >= WHEEL_DEBOUNCE_MS || self.sum.signum() == -delta.signum() {
            self.sum = 0;
        }
        self.last = now;
        if last == 0 || self.turned.is_some_and(|at| now.saturating_sub(at) < WHEEL_DEBOUNCE_MS) {
            return page;
        }
        self.sum = self.sum.saturating_add(delta);
        if self.sum.abs() < WHEEL_STEP {
            return page;
        }
        let next = if self.sum < 0 { (page + 1).min(last) } else { page.saturating_sub(1) };
        (self.turned, self.sum) = (Some(now), 0);
        next
    }
}

pub fn page_count(items: usize, per_page: usize) -> usize {
    items.div_ceil(per_page.max(1)).max(1)
}

/// The items of `page`, clamped to the last one.
pub fn page_of<T>(items: &[T], page: usize, per_page: usize) -> &[T] {
    let per_page = per_page.max(1);
    let page = page.min(page_count(items.len(), per_page) - 1);
    let start = page * per_page;
    &items[start..items.len().min(start + per_page)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, signal: u8, saved: bool, connected: bool) -> Network {
        Network { ssid: ssid.into(), signal, secured: true, connected, saved, auth: Auth::Wpa2 { tkip: false } }
    }

    #[test]
    fn wheel_turns_one_page_at_a_time_without_wrapping() {
        let mut w = PageWheel::default();
        assert_eq!(w.turn(120, 0, 0, 3), 0);
        assert_eq!(w.turn(-120, 300, 0, 3), 1);
        // The rest of the same flick is swallowed.
        assert_eq!(w.turn(-120, 400, 1, 3), 1);
        // A large delta is still one page.
        assert_eq!(w.turn(-480, 600, 1, 3), 2);
        assert_eq!(w.turn(-120, 900, 2, 3), 2);
        assert_eq!(w.turn(120, 1200, 2, 3), 1);
        assert_eq!(w.turn(-120, 1500, 7, 1), 0);
    }

    #[test]
    fn fine_deltas_add_up_to_a_page() {
        let mut w = PageWheel::default();
        for i in 0..3 {
            assert_eq!(w.turn(-30, 1000 + i * 10, 0, 3), 0);
        }
        assert_eq!(w.turn(-30, 1030, 0, 3), 1);
        // The tail of the swipe neither flips nor counts later.
        assert_eq!(w.turn(-600, 1100, 1, 3), 1);
        assert_eq!(w.turn(-100, 1300, 1, 3), 1);
        // A change of direction and a pause both start over.
        assert_eq!(w.turn(100, 1320, 1, 3), 1);
        assert_eq!(w.turn(100, 1600, 1, 3), 1);
        assert_eq!(w.turn(100, 1610, 1, 3), 0);
    }

    #[test]
    fn airplane_remembers_what_was_on() {
        let mut prior = None;
        let off = airplane_plan(true, (Some(true), Some(false)), &mut prior);
        assert_eq!(off, vec![(Radio::Wifi, false)]);
        let on = airplane_plan(false, (Some(false), Some(false)), &mut prior);
        assert_eq!(on, vec![(Radio::Wifi, true)]);
        assert_eq!(prior, None);
    }

    #[test]
    fn airplane_without_memory_brings_back_present_radios() {
        let mut prior = None;
        assert_eq!(airplane_plan(false, (None, Some(false)), &mut prior), vec![(Radio::Bluetooth, true)]);
        let mut state = QuickState::default();
        assert_eq!(state.airplane(), None);
        state.bluetooth = Some(false);
        assert_eq!(state.airplane(), Some(true));
        state.wifi.radio = Some(true);
        assert_eq!(state.airplane(), Some(false));
    }

    #[test]
    fn networks_are_merged_and_ordered() {
        let list = tidy_networks(vec![
            net("far", 20, false, false),
            net("home", 40, true, false),
            net("home", 80, false, true),
            net("", 90, false, false),
            net("near", 90, false, false),
        ]);
        let names: Vec<_> = list.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["home", "near", "far"]);
        assert_eq!((list[0].signal, list[0].saved, list[0].connected), (80, true, true));
        assert!(connects_directly(&list[0]) && !connects_directly(&list[1]));
        assert!(connects_directly(&Network { secured: false, ..list[1].clone() }));
    }

    #[test]
    fn merge_networks_dedups_sorts_and_falls_back_when_denied() {
        let mut corp = net("Corp", 90, false, false);
        corp.auth = Auth::Other;
        let scanned = vec![
            net("", 99, false, false),
            net("Neighbor", 95, false, false),
            net("Office", 40, false, false),
            net("Office", 75, true, false),
            corp,
            net("Home", 60, false, false),
        ];
        let got = merge_networks(scanned, &["Office".into(), "UnusedOldNetwork".into()], "Home", false);
        assert_eq!(got.len(), 4);
        assert_eq!((got[0].ssid.as_str(), got[0].connected), ("Home", true));
        assert_eq!((got[1].ssid.as_str(), got[1].saved, got[1].signal), ("Office", true, 75));
        assert_eq!((got[2].ssid.as_str(), got[2].signal), ("Neighbor", 95));
        assert_eq!(got[3].ssid.as_str(), "Corp");
        assert!(!connects_directly(&got[3]) && !got[3].auth.takes_password());

        let denied = merge_networks(
            vec![net("Ignored", 99, false, false)],
            &["Cafe".into(), "Home".into(), "Cafe".into()],
            "Home",
            true,
        );
        assert_eq!(denied.len(), 2);
        assert_eq!((denied[0].ssid.as_str(), denied[0].connected, denied[0].saved), ("Home", true, true));
        assert_eq!((denied[1].ssid.as_str(), denied[1].connected, denied[1].saved), ("Cafe", false, true));
        assert!(connects_directly(&denied[0]) && connects_directly(&denied[1]));

        assert!(merge_networks(Vec::new(), &[], "", false).is_empty());

        let fallback = merge_networks(Vec::new(), &["Home".into(), "Cafe".into()], "Home", false);
        assert_eq!(fallback.len(), 1);
        assert_eq!((fallback[0].ssid.as_str(), fallback[0].connected, fallback[0].saved), ("Home", true, true));
    }

    #[test]
    fn signal_from_bars_maps_winrt_bars() {
        for (bars, want) in [(0, 0), (1, 20), (3, 60), (5, 100), (9, 100)] {
            assert_eq!(signal_from_bars(bars), want);
        }
    }

    #[test]
    fn apply_connected_signal_fills_missing_signal_only() {
        let base = || {
            vec![
                net("home", 0, true, true),
                net("other", 0, false, false),
                net("scanned", 80, false, false),
            ]
        };
        let mut got = base();
        apply_connected_signal(&mut got, "home", 60);
        assert_eq!((got[0].signal, got[1].signal, got[2].signal), (60, 0, 80));

        let mut scanned = vec![net("home", 90, true, true)];
        apply_connected_signal(&mut scanned, "home", 20);
        assert_eq!(scanned[0].signal, 90);

        for (cur, sig) in [("home", 0), ("", 60), ("missing", 60)] {
            let mut unchanged = base();
            apply_connected_signal(&mut unchanged, cur, sig);
            assert_eq!(unchanged[0].signal, 0);
        }

        let mut empty: Vec<Network> = Vec::new();
        apply_connected_signal(&mut empty, "home", 60);
        assert!(empty.is_empty());
    }

    #[test]
    fn slider_steps_collapse_to_the_last() {
        let b = |d: &str, level| Command::Brightness { display: d.into(), level };
        let got = coalesce(vec![Command::Refresh, b("a", 1), b("b", 2), b("a", 3), Command::Refresh]);
        assert_eq!(got, vec![b("b", 2), b("a", 3), Command::Refresh]);
    }

    #[test]
    fn brightness_scales() {
        assert_eq!(nearest_level(47, &[0, 25, 50, 100]), Some(50));
        assert_eq!(nearest_level(1, &[]), None);
        assert_eq!(ddc_percent(20, 60, 120), 40);
        assert_eq!(ddc_value(20, 120, 40), 60);
        assert_eq!(ddc_percent(5, 5, 5), 0);
    }

    #[test]
    fn tiles_follow_hardware_and_page() {
        let none = tiles(&QuickState::default());
        assert_eq!(none, [Tile::Cast, Tile::NightLight, Tile::EnergySaver, Tile::Accessibility]);
        let state = QuickState { bluetooth: Some(true), dark: Some(true), ..QuickState::default() };
        let all = tiles(&state);
        assert_eq!(all[..3], [Tile::Bluetooth, Tile::Airplane, Tile::Theme]);
        assert_eq!(page_count(all.len(), TILES_PER_PAGE), 2);
        assert_eq!(page_of(&all, 9, TILES_PER_PAGE), [Tile::Accessibility]);
        assert!(page_of::<Tile>(&[], 0, 6).is_empty());
    }
}
