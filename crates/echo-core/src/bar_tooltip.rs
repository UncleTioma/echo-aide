//! Hover tooltips of the bar: which widget says what, and where the bubble goes.
//! The delay state machine is `echo_ui::Tooltip`.

use crate::{
    bar_actions::{phase_label, RecorderChip},
    bar_edit::catalog,
    bar_faces::{self, Failed, Readings, QUOTA_IDS},
    commands::timers::Phase,
    i18n::{tr, tr_in},
};

/// Room the pointer's arrow takes below its tip, DIPs.
const CURSOR: f32 = 20.0;

/// What the texts depend on.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts<'a> {
    /// Charge percent and whether it is charging.
    pub battery: Option<(u8, bool)>,
    /// Rich battery status when available.
    pub battery_status: Option<crate::battery::BatteryStatus>,
    /// Level 0..=1 and muted.
    pub volume: Option<(f32, bool)>,
    /// `city, conditions`, or the note about stale data.
    pub weather: Option<&'a str>,
    pub readings: Option<&'a Readings>,
    /// The window the quota widget is set to.
    pub quota_window: &'a str,
    /// State of the assistant, already translated.
    pub voice: &'a str,
    /// Title of the playing track.
    pub track: Option<&'a str>,
    /// Chosen music player state.
    pub player: Option<&'a crate::hub::PlayerChoice>,
    pub player_starting: bool,
    pub recorder: RecorderChip,
    /// Running countdowns and the title of the first one.
    pub timers: usize,
    pub timer_title: Option<&'a str>,
    pub phase: Option<Phase>,
    pub pomodoros: u32,
    pub downloads_newest: Option<&'a str>,
}

/// Text for widget `id` in `variant`. App, shortcut and alias buttons carry their own names.
pub fn text(id: &str, variant: &str, f: &Facts) -> Option<String> {
    let readings = f.readings;
    let out: String = match id {
        "start" => tr_in("widget", "Start").into(),
        "filesearch" => tr("Search").into(),
        "password" => tr("Password Generator").into(),
        "calculator" => tr("Calculator").into(),
        "clipboard" => tr("Clipboard history").into(),
        "shelf" => tr("Shelf: drop files, pictures or text here").into(),
        "ipcalc" => tr("IP Calculator").into(),
        "map" => tr("Map").into(),
        "projects" => tr("Project Launcher").into(),
        "downloads" => match f.downloads_newest {
            Some(name) if !name.is_empty() => format!("{} · {name}", tr("Downloads")),
            _ => tr("Downloads").into(),
        },
        "terminal" => tr("Open native terminal").into(),
        "aliases" => tr("Aliases").into(),
        "tray" => tr("Tray apps").into(),
        "clock" => tr("Calendar").into(),
        "layout" => tr("Keyboard Layout").into(),
        "echo" => f.voice.into(),
        "music" => {
            let choice = f.player.unwrap_or(&crate::hub::PlayerChoice::Unset);
            match f.track {
                Some("") => crate::music_player::playing_name(choice, f.player_starting),
                Some(title) => {
                    format!("{title} · {}", crate::music_player::playing_name(choice, f.player_starting))
                }
                None => crate::music_player::idle_name(choice, f.player_starting),
            }
        }
        "recorder" => f.recorder.name(),
        "weather" => f.weather.filter(|w| !w.is_empty()).unwrap_or(tr("Weather unavailable")).into(),
        "timer" => timer(variant, f),
        "volume" => match f.volume {
            Some((_, true)) => tr("Muted").into(),
            Some((v, false)) => format!("{} {:.0}%", tr("Volume"), v * 100.0),
            None => tr("Volume").into(),
        },
        "battery" => match f.battery_status {
            Some(status) => status.tooltip(),
            None => match f.battery {
                Some((level, true)) => format!("{level}% · {}", tr("Charging")),
                Some((level, false)) => format!("{level}% · {}", tr("On battery")),
                None => tr("Battery").into(),
            },
        },
        "quick_settings" => quick(tr("Quick Settings: network,"), f),
        "quick_panel" => quick(tr("Echo Quick Settings: network,"), f),
        "cpu" => gauges(id, tr("CPU usage"), readings?),
        "ram" => gauges(id, tr("RAM usage"), readings?),
        "gpu" => gauges(id, tr("GPU usage"), readings?),
        "ping" => gauges(id, tr("Ping"), readings?),
        "hardware" => gauges(id, tr("System Load"), readings?),
        "network" => {
            let list = gauges(id, tr("Network throughput"), readings?);
            format!("{list}; {}", tr("Gauge scale: 100 MiB/s"))
        }
        "currency" => match readings.and_then(|r| r.rate.as_ref()) {
            Some((from, _, to)) => format!("{from}/{to}"),
            None => missing(readings.and_then(|r| r.rate_failed), tr("Rates unavailable")),
        },
        "crypto" => match readings.and_then(|r| r.crypto.as_ref()) {
            Some(c) => match readings.and_then(|r| r.crypto_age) {
                Some(age) => format!("{}/{} · {}", c.coin, c.quote, crate::bar_faces::age_text(age)),
                None => format!("{}/{}", c.coin, c.quote),
            },
            None => missing(readings.and_then(|r| r.crypto_failed), tr("Crypto rates unavailable")),
        },
        _ => {
            if let Some(i) = QUOTA_IDS.iter().position(|q| *q == id) {
                let none = Default::default();
                let quota = readings.map_or(&none, |r| &r.quota[i]);
                crate::quota_view::hover(i, quota, variant, f.quota_window)
            } else {
                catalog::widget(id)?.title().into()
            }
        }
    };
    Some(out).filter(|s| !s.is_empty())
}

/// Why a widget shows a dash.
fn missing(failed: Option<Failed>, otherwise: &str) -> String {
    if failed.is_some_and(|f| f.offline) { tr("No connection, Echo will try again") } else { otherwise }.into()
}

fn timer(variant: &str, f: &Facts) -> String {
    if variant == "stopwatch" {
        return tr("Stopwatch: click to start or pause").into();
    }
    let pomodoro = variant != "timer";
    let phase = phase_label(f.phase.unwrap_or(Phase::Work));
    if f.timers > 0 {
        let fallback = if pomodoro { phase } else { tr("Timer") };
        let title = f.timer_title.filter(|t| !t.is_empty()).unwrap_or(fallback);
        format!("{title} — {} {}", tr("active:"), f.timers)
    } else if pomodoro {
        format!("{} ({phase}, #{})", tr("Pomodoro"), f.pomodoros + 1)
    } else {
        tr("Timer: click to start countdown").into()
    }
}

fn quick(lead: &str, f: &Facts) -> String {
    let sound = if f.volume.is_some_and(|v| v.1) { tr("sound (muted),") } else { tr("sound,") };
    let mut out = format!("{lead} {sound} {}", tr("battery"));
    if let Some(status) = f.battery_status {
        if status.available && status.has_battery {
            out.push_str(&format!(" {}%", status.percent));
            match status.tier() {
                crate::battery::BatteryTier::Charging => out.push_str(tr(", charging")),
                crate::battery::BatteryTier::Plugged => out.push_str(tr(", plugged in")),
                _ => {}
            }
        }
    } else if let Some((level, charging)) = f.battery {
        out.push_str(&format!(" {level}%"));
        if charging && level < 100 {
            out.push_str(tr(", charging"));
        } else if charging {
            out.push_str(tr(", plugged in"));
        }
    }
    out
}

fn gauges(id: &str, name: &str, readings: &Readings) -> String {
    let values: Vec<String> =
        bar_faces::gauges(id, readings, tr("ms")).iter().map(|g| format!("{} {}", g.label, g.text)).collect();
    format!("{name}: {}", values.join(", "))
}

/// Top-left corner of a `size` bubble for a pointer at `pointer`, in pixels of `area` (left, top,
/// right, bottom). As the old bar's native tooltips: its left edge at the pointer and above it,
/// below it on a top bar, and never outside the monitor.
pub fn place(
    pointer: (f32, f32),
    size: (f32, f32),
    area: (f32, f32, f32, f32),
    top_dock: bool,
    scale: f32,
) -> (f32, f32) {
    let (left, top, right, bottom) = area;
    let (above, below) = (pointer.1 - size.1, pointer.1 + CURSOR * scale);
    let y = match top_dock {
        true if below + size.1 <= bottom => below,
        false if above < top => below,
        _ => above,
    };
    let x = pointer.0.min(right - size.0).max(left);
    (x.round(), y.min(bottom - size.1).max(top).round())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bar_faces::Crypto;

    const AREA: (f32, f32, f32, f32) = (0.0, 0.0, 1000.0, 800.0);

    fn say(id: &str, f: &Facts) -> String {
        text(id, "", f).unwrap_or_default()
    }

    #[test]
    fn tool_buttons_say_their_names() {
        let f = Facts::default();
        assert_eq!(say("password", &f), "Password Generator");
        assert_eq!(say("filesearch", &f), "Search");
        assert_eq!(say("tray", &f), "Tray apps");
        assert_eq!(say("recycle_bin", &f), "Recycle Bin");
        assert_eq!(text("no-such-widget", "", &f), None);
    }

    #[test]
    fn live_widgets_follow_their_readings() {
        let readings = Readings {
            cpu: Some(37.0),
            crypto: Some(Crypto { coin: "ETH".into(), price: 1.0, quote: "USD".into(), change: 0.0 }),
            ..Default::default()
        };
        let f = Facts {
            battery: Some((80, true)),
            volume: Some((0.64, false)),
            weather: Some("Kyiv, Overcast"),
            readings: Some(&readings),
            ..Default::default()
        };
        assert_eq!(say("weather", &f), "Kyiv, Overcast");
        assert_eq!(say("volume", &f), "Volume 64%");
        assert_eq!(say("battery", &f), "80% · Charging");
        assert_eq!(say("crypto", &f), "ETH/USD");
        assert!(say("cpu", &f).starts_with("CPU usage: CPU 37%"), "{}", say("cpu", &f));
        assert_eq!(say("quick_panel", &f), "Echo Quick Settings: network, sound, battery 80%, charging");
        assert_eq!(say("weather", &Facts::default()), "Weather unavailable");
    }

    #[test]
    fn a_dash_says_why() {
        let failed = |offline| Some(Failed { retry_in: std::time::Duration::from_secs(30), offline });
        let readings = Readings { crypto_failed: failed(true), rate_failed: failed(false), ..Default::default() };
        let f = Facts { readings: Some(&readings), ..Default::default() };
        assert_eq!(say("crypto", &f), "No connection, Echo will try again");
        assert_eq!(say("currency", &f), "Rates unavailable");
        assert_eq!(say("crypto", &Facts::default()), "Crypto rates unavailable");
    }

    #[test]
    fn quota_tooltip_reports_used_percentage() {
        let mut readings = Readings::default();
        readings.quota[0] = crate::quota_view::Quota {
            available: true,
            windows: vec![crate::quota_view::Window { id: "five_hour".into(), remaining: 70.0, ..Default::default() }],
            ..Default::default()
        };
        let f = Facts { readings: Some(&readings), ..Default::default() };
        assert_eq!(say("quota_claude", &f), "Claude · All models · 5 hr: 30% used");
    }

    #[test]
    fn music_tooltip_says_what_clicking_does_both_idle_and_playing() {
        use crate::hub::PlayerChoice;
        use crate::music_player::Player;

        let spotify = PlayerChoice::App(Player { name: "Spotify".into(), ..Player::default() });
        assert_eq!(
            say("music", &Facts { player: Some(&PlayerChoice::Unset), ..Facts::default() }),
            "Choose a music player"
        );
        assert_eq!(say("music", &Facts { player: Some(&PlayerChoice::Nothing), ..Facts::default() }), "Music");
        assert_eq!(say("music", &Facts { player: Some(&spotify), ..Facts::default() }), "Open Spotify");
        assert_eq!(
            say("music", &Facts { player: Some(&spotify), player_starting: true, ..Facts::default() }),
            "Opening Spotify…"
        );

        assert_eq!(
            say("music", &Facts { track: Some("Night Walk"), player: Some(&spotify), ..Facts::default() }),
            "Night Walk · Open Spotify"
        );
        assert_eq!(
            say("music", &Facts { track: Some(""), player: Some(&spotify), ..Facts::default() }),
            "Open Spotify"
        );
        assert_eq!(
            say("music", &Facts { track: Some("Night Walk"), player: Some(&PlayerChoice::Unset), ..Facts::default() }),
            "Night Walk · Show player window"
        );
        assert_eq!(
            say(
                "music",
                &Facts { track: Some("Night Walk"), player: Some(&PlayerChoice::Nothing), ..Facts::default() }
            ),
            "Night Walk · Show player window"
        );
    }

    #[test]
    fn timer_text_depends_on_the_variant_and_what_runs() {
        let mut f = Facts { pomodoros: 1, ..Default::default() };
        assert_eq!(text("timer", "pomodoro", &f).unwrap(), "Pomodoro (Pomodoro, #2)");
        assert_eq!(text("timer", "timer", &f).unwrap(), "Timer: click to start countdown");
        f.timers = 2;
        f.timer_title = Some("Tea");
        assert_eq!(text("timer", "timer", &f).unwrap(), "Tea — active: 2");
    }

    #[test]
    fn bubble_stays_on_the_monitor() {
        let size = (120.0, 25.0);
        assert_eq!(place((300.0, 770.0), size, AREA, false, 1.0), (300.0, 745.0));
        assert_eq!(place((990.0, 770.0), size, AREA, false, 1.0), (880.0, 745.0));
        assert_eq!(place((-5.0, 770.0), size, AREA, false, 1.0).0, 0.0);
        // A top bar, and a pointer with no room above.
        assert_eq!(place((300.0, 10.0), size, AREA, true, 1.0), (300.0, 30.0));
        assert_eq!(place((300.0, 10.0), size, AREA, false, 1.5), (300.0, 40.0));
    }

    #[test]
    fn battery_and_quick_panel_tooltips_reflect_ac_plugged_in_state() {
        use crate::battery::from_power_status;
        let with = |status| Facts { battery_status: Some(status), volume: Some((0.5, false)), ..Default::default() };

        let ac_80 = with(from_power_status(1, 0, 80, 0, u32::MAX));
        assert_eq!(say("battery", &ac_80), "80% · Plugged in, not charging");
        assert_eq!(say("quick_panel", &ac_80), "Echo Quick Settings: network, sound, battery 80%, plugged in");

        let ac_100 = with(from_power_status(1, 8, 100, 0, u32::MAX));
        assert_eq!(say("battery", &ac_100), "100% · Plugged in, not charging");
        assert_eq!(say("quick_panel", &ac_100), "Echo Quick Settings: network, sound, battery 100%, plugged in");

        let chg_80 = with(from_power_status(1, 8, 80, 0, u32::MAX));
        assert_eq!(say("battery", &chg_80), "80% · Charging");
        assert_eq!(say("quick_panel", &chg_80), "Echo Quick Settings: network, sound, battery 80%, charging");

        let dis_80 = with(from_power_status(0, 0, 80, 0, 8100));
        assert_eq!(say("battery", &dis_80), "80% · On battery · 2 hr 15 m");
        assert_eq!(say("quick_panel", &dis_80), "Echo Quick Settings: network, sound, battery 80%");
    }
}
