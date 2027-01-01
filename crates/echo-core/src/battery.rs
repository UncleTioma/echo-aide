//! Pure battery status mapping, tiers, labels, and remaining-time formatting.

use crate::i18n::tr;

pub const LOW_PERCENT: u8 = 15;
pub const CRITICAL_PERCENT: u8 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerKind {
    #[default]
    Unavailable,
    NoBattery,
    Charging,
    AcNotCharging,
    Discharging,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatteryTier {
    Disabled,
    NoBattery,
    Charging,
    Plugged,
    Full,
    Medium,
    Low,
    Warning,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BatteryStatus {
    pub percent: u8,
    pub charging: bool,
    pub discharging: bool,
    pub ac_line: bool,
    pub has_battery: bool,
    pub saver: bool,
    pub lifetime_seconds: Option<u32>,
    pub kind: PowerKind,
    pub available: bool,
}

/// Maps Windows `BatteryLifeTime` (`u32::MAX` = unknown) to positive remaining seconds.
pub fn map_lifetime(raw: u32) -> Option<u32> {
    (raw > 0 && raw <= i32::MAX as u32).then_some(raw)
}

/// Maps Windows `SYSTEM_POWER_STATUS` fields without guessing unknown values.
pub fn from_power_status(ac_line: u8, battery_flag: u8, percent: u8, system_flag: u8, life_time: u32) -> BatteryStatus {
    if battery_flag == 128 {
        return BatteryStatus {
            percent: 0,
            charging: false,
            discharging: false,
            ac_line: true,
            has_battery: false,
            saver: system_flag == 1,
            lifetime_seconds: None,
            kind: PowerKind::NoBattery,
            available: true,
        };
    }
    if battery_flag == 255 || percent == 255 {
        return BatteryStatus::default();
    }
    let ac = if ac_line == 255 { (battery_flag & 8) != 0 } else { ac_line == 1 };
    let pct = percent.min(100);
    let saver = system_flag == 1;
    if ac && (battery_flag & 8) != 0 && pct < 100 {
        BatteryStatus {
            percent: pct,
            charging: true,
            discharging: false,
            ac_line: ac,
            has_battery: true,
            saver,
            lifetime_seconds: None,
            kind: PowerKind::Charging,
            available: true,
        }
    } else if ac {
        BatteryStatus {
            percent: pct,
            charging: false,
            discharging: false,
            ac_line: ac,
            has_battery: true,
            saver,
            lifetime_seconds: None,
            kind: PowerKind::AcNotCharging,
            available: true,
        }
    } else {
        BatteryStatus {
            percent: pct,
            charging: false,
            discharging: true,
            ac_line: ac,
            has_battery: true,
            saver,
            lifetime_seconds: map_lifetime(life_time),
            kind: PowerKind::Discharging,
            available: true,
        }
    }
}

pub fn level_tier(percent: u8) -> BatteryTier {
    if percent > 80 {
        BatteryTier::Full
    } else if percent > 40 {
        BatteryTier::Medium
    } else if percent > LOW_PERCENT {
        BatteryTier::Low
    } else {
        BatteryTier::Warning
    }
}

pub fn format_time(seconds: u32) -> String {
    if seconds == 0 {
        return String::new();
    }
    let hours = seconds / 3600;
    let mins = (seconds % 3600) / 60;
    format!("{hours} {} {mins} {}", tr("hr"), tr("m"))
}

impl BatteryStatus {
    pub fn tier(&self) -> BatteryTier {
        if !self.available {
            BatteryTier::Disabled
        } else if !self.has_battery {
            BatteryTier::NoBattery
        } else if self.charging {
            BatteryTier::Charging
        } else if self.ac_line {
            BatteryTier::Plugged
        } else {
            level_tier(self.percent)
        }
    }

    pub fn is_low(&self) -> bool {
        self.available && self.discharging && self.percent <= LOW_PERCENT
    }

    pub fn is_critical(&self) -> bool {
        self.available && self.discharging && self.percent <= CRITICAL_PERCENT
    }

    pub fn state_label_key(&self) -> &'static str {
        if !self.available {
            return "Power status unavailable";
        }
        match self.kind {
            PowerKind::NoBattery => "Plugged in",
            PowerKind::Charging => "Charging",
            PowerKind::AcNotCharging => "Plugged in, not charging",
            PowerKind::Discharging => "On battery",
            PowerKind::Unavailable => {
                if !self.has_battery {
                    "Plugged in"
                } else if self.charging {
                    "Charging"
                } else if self.ac_line {
                    "Plugged in, not charging"
                } else {
                    "On battery"
                }
            }
        }
    }

    pub fn state_label(&self) -> &'static str {
        tr(self.state_label_key())
    }

    pub fn remaining_text(&self) -> String {
        if self.available && self.discharging {
            self.lifetime_seconds.map(format_time).unwrap_or_default()
        } else {
            String::new()
        }
    }

    pub fn saver_label(&self) -> Option<&'static str> {
        (self.available && self.saver).then(|| tr("Battery saver: On"))
    }

    pub fn chip_text(&self, details: bool) -> String {
        if !(self.available && self.has_battery && details) {
            return String::new();
        }
        let time = self.remaining_text();
        if time.is_empty() {
            format!("{}%", self.percent)
        } else {
            format!("{}% {time}", self.percent)
        }
    }

    pub fn tooltip(&self) -> String {
        let mut parts = Vec::new();
        if self.available && self.has_battery {
            parts.push(format!("{}%", self.percent));
        }
        parts.push(self.state_label().to_string());
        let time = self.remaining_text();
        if !time.is_empty() {
            parts.push(time);
        }
        if let Some(saver) = self.saver_label() {
            parts.push(saver.to_string());
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_windows_power_status_states() {
        // AC-4: charging on AC below 100%.
        let chg = from_power_status(1, 8, 45, 0, u32::MAX);
        assert!(chg.available && chg.has_battery && chg.charging && !chg.discharging && chg.ac_line);
        assert_eq!(chg.kind, PowerKind::Charging);
        assert_eq!(chg.tier(), BatteryTier::Charging);
        assert_eq!(chg.state_label(), "Charging");
        assert_eq!(chg.lifetime_seconds, None);

        // AC-5: 100% on AC is plugged in, not charging.
        let full_ac = from_power_status(1, 8, 100, 0, u32::MAX);
        assert!(full_ac.available && full_ac.has_battery && !full_ac.charging && !full_ac.discharging);
        assert_eq!(full_ac.kind, PowerKind::AcNotCharging);
        assert_eq!(full_ac.tier(), BatteryTier::Plugged);
        assert_eq!(full_ac.state_label(), "Plugged in, not charging");

        // AC-1: discharging with remaining lifetime.
        let dis = from_power_status(0, 0, 62, 0, 8100);
        assert!(dis.available && dis.has_battery && !dis.charging && dis.discharging && !dis.ac_line);
        assert_eq!(dis.kind, PowerKind::Discharging);
        assert_eq!(dis.tier(), BatteryTier::Medium);
        assert_eq!(dis.state_label(), "On battery");
        assert_eq!(dis.lifetime_seconds, Some(8100));

        // AC-10: desktop without physical battery.
        let desktop = from_power_status(1, 128, 255, 0, u32::MAX);
        assert!(
            desktop.available && !desktop.has_battery && !desktop.charging && !desktop.discharging && desktop.ac_line
        );
        assert_eq!(desktop.kind, PowerKind::NoBattery);
        assert_eq!(desktop.tier(), BatteryTier::NoBattery);
        assert_eq!(desktop.state_label(), "Plugged in");
        assert_eq!(desktop.chip_text(false), "");
        assert_eq!(desktop.tooltip(), "Plugged in");

        // AC-11: unavailable power status.
        let unavail = from_power_status(255, 255, 255, 0, u32::MAX);
        assert!(!unavail.available);
        assert_eq!(unavail.tier(), BatteryTier::Disabled);
        assert_eq!(unavail.state_label(), "Power status unavailable");
        assert_eq!(unavail.chip_text(false), "");

        // Unknown AC line falls back to charging bit in battery_flag.
        let inferred_ac = from_power_status(255, 8, 50, 1, u32::MAX);
        assert!(inferred_ac.ac_line && inferred_ac.charging && inferred_ac.saver);
    }

    #[test]
    fn level_tiers_low_critical_and_saver_flags() {
        assert_eq!(level_tier(100), BatteryTier::Full);
        assert_eq!(level_tier(81), BatteryTier::Full);
        assert_eq!(level_tier(80), BatteryTier::Medium);
        assert_eq!(level_tier(41), BatteryTier::Medium);
        assert_eq!(level_tier(40), BatteryTier::Low);
        assert_eq!(level_tier(16), BatteryTier::Low);
        assert_eq!(level_tier(15), BatteryTier::Warning);
        assert_eq!(level_tier(0), BatteryTier::Warning);

        // AC-6: low <= 15% only while discharging; saver from system_flag == 1.
        let low = from_power_status(0, 4, 14, 0, 1200);
        assert!(low.is_low());
        assert!(!low.is_critical());
        assert!(!low.saver);

        let low_on_ac = from_power_status(1, 8, 14, 0, u32::MAX);
        assert!(!low_on_ac.is_low());
        assert!(!low_on_ac.is_critical());

        let saver = from_power_status(0, 0, 50, 1, 7000);
        assert!(!saver.is_low());
        assert!(saver.saver);
        assert_eq!(saver.saver_label(), Some("Battery saver: On"));

        // AC-8: critical <= 5% while discharging.
        let crit = from_power_status(0, 4, 4, 1, 300);
        assert!(crit.is_low());
        assert!(crit.is_critical());
        assert_eq!(crit.remaining_text(), "0 hr 5 m");
    }

    #[test]
    fn chip_details_and_tooltip_format_time() {
        let dis = from_power_status(0, 0, 62, 0, 8100);
        assert_eq!(dis.remaining_text(), "2 hr 15 m");
        assert_eq!(dis.chip_text(false), "");
        assert_eq!(dis.chip_text(true), "62% 2 hr 15 m");
        assert_eq!(dis.tooltip(), "62% · On battery · 2 hr 15 m");

        let unknown_time = from_power_status(0, 0, 62, 0, u32::MAX);
        assert_eq!(unknown_time.remaining_text(), "");
        assert_eq!(unknown_time.chip_text(false), "");
        assert_eq!(unknown_time.chip_text(true), "62%");
        assert_eq!(unknown_time.tooltip(), "62% · On battery");

        let chg = from_power_status(1, 8, 45, 0, u32::MAX);
        assert_eq!(chg.chip_text(false), "");
        assert_eq!(chg.chip_text(true), "45%");

        let desktop = from_power_status(1, 128, 255, 0, u32::MAX);
        assert_eq!(desktop.chip_text(true), "");

        let unavail = from_power_status(255, 255, 255, 0, u32::MAX);
        assert_eq!(unavail.chip_text(true), "");

        let saver = from_power_status(0, 0, 50, 1, 8100);
        assert_eq!(saver.tooltip(), "50% · On battery · 2 hr 15 m · Battery saver: On");
    }

    #[test]
    fn plugged_tier_and_low_checks_on_ac_without_charging_flag() {
        let limit_80 = from_power_status(1, 0, 80, 0, u32::MAX);
        assert_eq!(limit_80.kind, PowerKind::AcNotCharging);
        assert_eq!(limit_80.tier(), BatteryTier::Plugged);
        assert!(!limit_80.is_low());
        assert!(!limit_80.is_critical());
        assert_eq!(limit_80.tooltip(), "80% · Plugged in, not charging");

        let full_no_flag = from_power_status(1, 0, 100, 0, u32::MAX);
        assert_eq!(full_no_flag.tier(), BatteryTier::Plugged);
        assert!(!full_no_flag.is_low());

        let low_ac = from_power_status(1, 0, 4, 0, u32::MAX);
        assert_eq!(low_ac.tier(), BatteryTier::Plugged);
        assert!(!low_ac.is_low());
        assert!(!low_ac.is_critical());

        let on_battery_80 = from_power_status(0, 0, 80, 0, 8100);
        assert_eq!(on_battery_80.tier(), BatteryTier::Medium);
        assert!(!on_battery_80.is_low());

        let on_battery_4 = from_power_status(0, 4, 4, 0, 300);
        assert_eq!(on_battery_4.tier(), BatteryTier::Warning);
        assert!(on_battery_4.is_low());
        assert!(on_battery_4.is_critical());
    }

    #[test]
    fn ukrainian_catalogue_has_all_battery_strings_without_errors() {
        let src = include_str!("../i18n/uk.txt");
        assert!(crate::i18n::validate(src).is_empty(), "{:?}", crate::i18n::validate(src));
        for (en, uk) in [
            ("Battery", "Батарея"),
            ("Plugged in", "Живлення від мережі"),
            ("Charging", "Заряджається"),
            ("Plugged in, not charging", "Підключено, не заряджається"),
            ("On battery", "Від батареї"),
            ("Power status unavailable", "Стан живлення недоступний"),
            ("Remaining:", "Залишилось:"),
            ("Battery saver: On", "Економія заряду: Увімкнено"),
            ("Critically low battery", "Критично низький рівень заряду"),
            ("Power settings", "Налаштування живлення"),
            ("hr", "год"),
            ("m", "хв"),
        ] {
            let line = format!("{en}\t{uk}");
            assert!(src.lines().any(|l| l == line), "missing translation: {line}");
        }
    }
}
