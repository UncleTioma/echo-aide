//! System access of the quick panel. Calls block: use from a worker thread.
mod audio;
pub mod bar_status;
mod bluetooth;
mod display;
mod hotspot;
mod radios;
mod theme;
mod wlan;

pub fn windows_dark() -> Option<bool> {
    theme::dark()
}

pub fn set_windows_dark(on: bool) -> Option<()> {
    theme::set_dark(on)
}

/// Name of the Wi-Fi in use; empty without one.
pub(crate) fn connected_ssid() -> String {
    wlan::connected_profile().0
}

use echo_core::quick::{airplane_plan, Command, QuickState, Radio};

/// What a failed command tells the user (an English interface text).
pub type Failure = &'static str;

pub trait QuickBackend {
    fn read(&mut self) -> QuickState;
    /// Changes the system; `Refresh` only asks for fresh data.
    fn apply(&mut self, command: &Command) -> Result<(), Failure>;
    /// Radios to bring back after airplane mode.
    fn airplane_prior(&self) -> Option<(bool, bool)> {
        None
    }
}

/// The real machine. Create and use on one thread (it initialises COM).
pub struct WindowsQuick {
    wlan: Option<wlan::Wlan>,
    /// Radios that were on before airplane mode.
    prior: Option<(bool, bool)>,
}

impl WindowsQuick {
    /// `prior`: what [`QuickBackend::airplane_prior`] gave in an earlier run.
    pub fn new(prior: Option<(bool, bool)>) -> Self {
        // SAFETY: per-thread init for the life of the worker thread.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED)
        };
        Self { wlan: wlan::Wlan::open(), prior }
    }
}

impl Default for WindowsQuick {
    fn default() -> Self {
        Self::new(None)
    }
}

impl QuickBackend for WindowsQuick {
    fn read(&mut self) -> QuickState {
        let (wifi_radio, bluetooth) = radios::read();
        let mut wifi = self.wlan.as_ref().map(wlan::Wlan::read).unwrap_or_default();
        wifi.radio = wifi_radio;
        QuickState {
            wifi,
            bluetooth,
            devices: bluetooth::devices(),
            hotspot: hotspot::read(),
            displays: display::brightness(),
            hdr: display::hdr(),
            outputs: audio::outputs(),
            power: display::power_mode(),
            projection: display::projection(),
            dark: theme::dark(),
        }
    }

    fn airplane_prior(&self) -> Option<(bool, bool)> {
        self.prior
    }

    fn apply(&mut self, command: &Command) -> Result<(), Failure> {
        const WIFI: Failure = "Could not connect to the network";
        const RADIO: Failure = "Could not switch the radio";
        if crate::quiet::quiet() && !matches!(command, Command::Refresh | Command::Watch(_)) {
            // The command itself may hold a Wi-Fi password: log only its kind.
            crate::quiet::blocked("quick", "command", &format!("{:?}", std::mem::discriminant(command)));
            return Ok(());
        }
        match command {
            Command::Refresh => {
                if let Some(w) = &self.wlan {
                    w.scan();
                }
                Ok(())
            }
            Command::Connect(ssid) => settle(self.wlan.as_ref().and_then(|w| w.connect(ssid))).ok_or(WIFI),
            Command::Disconnect => settle(self.wlan.as_ref().and_then(wlan::Wlan::disconnect)).ok_or(WIFI),
            Command::ConnectNew { ssid, password } => {
                let done = self.wlan.as_ref().is_some_and(|w| w.connect_new(ssid, &password.0));
                done.then_some(()).ok_or("Could not connect. Check the password")
            }
            Command::Forget(ssid) => {
                settle(self.wlan.as_ref().and_then(|w| w.forget(ssid))).ok_or("Could not forget the network")
            }
            Command::Watch(_) => Ok(()),
            Command::Device { id, connect } => {
                settle(bluetooth::switch(id, *connect)).ok_or("Could not change the device connection")
            }
            Command::Hotspot(on) => hotspot::set(*on).ok_or("Could not switch the mobile hotspot"),
            Command::SetRadio(radio, on) => radios::set(*radio, *on).ok_or(RADIO),
            Command::Airplane(on) => {
                for (radio, state) in airplane_plan(*on, radios::read(), &mut self.prior) {
                    radios::set(radio, state).ok_or(RADIO)?;
                }
                Ok(())
            }
            Command::Brightness { display, level } => {
                display::set_brightness(display, *level).ok_or("Could not change the brightness")
            }
            Command::Hdr(on) => display::set_hdr(*on).ok_or("Could not switch HDR"),
            Command::Output(id) => audio::set_default(id).ok_or("Could not change the sound output"),
            Command::Power(mode) => display::set_power_mode(*mode).ok_or("Could not change the power mode"),
            Command::Project(mode) => display::project(*mode).ok_or("Could not change the projection mode"),
            Command::Dark(on) => theme::set_dark(*on).ok_or("Could not change the Windows theme"),
        }
    }
}

/// Windows reports the new connection a moment later; this runs on the worker.
fn settle(done: Option<()>) -> Option<()> {
    if done.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    done
}

/// The radio name used by both modules.
pub(crate) fn pick<T>(radio: Radio, wifi: T, bluetooth: T) -> T {
    match radio {
        Radio::Wifi => wifi,
        Radio::Bluetooth => bluetooth,
    }
}
