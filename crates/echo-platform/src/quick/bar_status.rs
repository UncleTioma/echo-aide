//! Read-only bar status. No scans or quick-panel device enumeration.
use echo_core::{
    bar_tools::{BarQuickNeeds, BarQuickState},
    quick::Radio,
};

pub trait BarStatus {
    fn radio(&mut self, which: Radio) -> Option<bool>;
    fn hotspot(&mut self) -> Option<bool>;
    fn dark(&mut self) -> Option<bool>;
}

pub fn read(backend: &mut dyn BarStatus, needs: BarQuickNeeds) -> BarQuickState {
    BarQuickState {
        needs,
        wifi: if needs.wifi { backend.radio(Radio::Wifi) } else { None },
        bluetooth: if needs.bluetooth { backend.radio(Radio::Bluetooth) } else { None },
        hotspot: if needs.hotspot { backend.hotspot() } else { None },
        dark: if needs.dark { backend.dark() } else { None },
    }
}

pub struct WindowsBarStatus;
impl BarStatus for WindowsBarStatus {
    fn radio(&mut self, which: Radio) -> Option<bool> {
        super::radios::read_one(which)
    }
    fn hotspot(&mut self) -> Option<bool> {
        super::hotspot::read()
    }
    fn dark(&mut self) -> Option<bool> {
        super::theme::dark()
    }
}

/// Called only on the short-lived Tools worker thread.
pub fn read_windows(needs: BarQuickNeeds) -> BarQuickState {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    // SAFETY: initializes COM on this worker; a successful call is balanced below.
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let answer = read(&mut WindowsBarStatus, needs);
    if init.is_ok() {
        // SAFETY: balances this thread's successful initialization.
        unsafe { CoUninitialize() };
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        calls: Vec<&'static str>,
    }
    impl BarStatus for Fake {
        fn radio(&mut self, which: Radio) -> Option<bool> {
            self.calls.push(match which {
                Radio::Wifi => "wifi",
                Radio::Bluetooth => "bluetooth",
            });
            Some(true)
        }
        fn hotspot(&mut self) -> Option<bool> {
            self.calls.push("hotspot");
            Some(false)
        }
        fn dark(&mut self) -> Option<bool> {
            self.calls.push("dark");
            None
        }
    }
    #[test]
    fn queries_only_requested_face_fields() {
        for bits in 0..16 {
            let needs = BarQuickNeeds {
                wifi: bits & 1 != 0,
                bluetooth: bits & 2 != 0,
                hotspot: bits & 4 != 0,
                dark: bits & 8 != 0,
            };
            let mut fake = Fake::default();
            let answer = read(&mut fake, needs);
            let expected: Vec<_> = [
                (needs.wifi, "wifi"),
                (needs.bluetooth, "bluetooth"),
                (needs.hotspot, "hotspot"),
                (needs.dark, "dark"),
            ]
            .into_iter()
            .filter_map(|(needed, name)| needed.then_some(name))
            .collect();
            assert_eq!(fake.calls, expected);
            assert_eq!(answer.needs, needs);
            assert_eq!(answer.wifi, needs.wifi.then_some(true));
            assert_eq!(answer.hotspot, needs.hotspot.then_some(false));
            assert_eq!(answer.dark, None);
        }
    }
}
