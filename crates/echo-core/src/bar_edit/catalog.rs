//! The widget gallery: families, names, glyphs and variant labels.

use crate::{i18n::tr_in, settings::known_widget};

/// English family names, in gallery order.
pub const FAMILIES: [&str; 8] =
    ["Time", "Echo & AI", "Apps & Files", "System", "Network", "Audio & Media", "Tools", "Weather & News"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Widget {
    pub id: &'static str,
    pub family: usize,
    pub name: &'static str,
    pub glyph: char,
    pub description: &'static str,
}

impl Widget {
    /// The name as shown: "Start" is the Windows Start button here, not the verb.
    pub fn title(&self) -> &'static str {
        tr_in("widget", self.name)
    }
}

macro_rules! widgets {
    ($($id:literal $family:literal $name:literal $glyph:literal $description:literal),* $(,)?) => {
        &[$(Widget { id: $id, family: $family, name: $name, glyph: $glyph, description: $description }),*]
    };
}

pub const WIDGETS: &[Widget] = widgets![
    "clock" 0 "Clock" '\u{E823}' "Time and calendar",
    "timer" 0 "Timer" '\u{E916}' "Countdown and Pomodoro",
    "echo" 1 "Echo Pill" '\u{E720}' "Voice commands and chat",
    "aliases" 1 "Aliases" '\u{E945}' "Run and create aliases and workflows",
    "recorder" 1 "Recorder" '\u{E7C8}' "Mic and system audio recording, live draft & conversation transcript",
    "quota_claude" 1 "Claude Quota" '\u{E9D9}' "Used Claude Code limits",
    "quota_chatgpt" 1 "ChatGPT Quota" '\u{E9D9}' "Used Codex limits",
    // Off with its provider (echo-app, quota_sources.rs).
    // "quota_gemini" 1 "Gemini Quota" '\u{E9D9}' "Used Antigravity model quotas",
    "start" 2 "Start" '\u{E80F}' "Windows Start menu",
    "pinned" 2 "Apps" '\u{E71D}' "Pinned apps: right-click, search, or drop a shortcut to pin; drag outside the bar to unpin",
    "filesearch" 2 "Search" '\u{E721}' "Apps, files, commands and settings",
    "projects" 2 "Projects" '\u{E8B7}' "Work projects",
    "downloads" 2 "Downloads" '\u{E896}' "Recent files in your Downloads folder",
    "terminal" 2 "Terminal" '\u{E756}' "Command line",
    "recycle_bin" 2 "Recycle Bin" '\u{E74D}' "Recycle Bin contents and one-click open",
    "quick_panel" 3 "Echo Quick Settings" '\u{E9E9}' "Custom panel: network, sound, theme",
    "quick_settings" 3 "Quick Settings" '\u{E713}' "Sound and network",
    "quick_toggles" 3 "Quick toggles" '\u{E762}' "Wi-Fi, Bluetooth, mobile hotspot, and airplane mode.",
    "tray" 3 "System Tray" '\u{E70E}' "Tray apps",
    "notifications" 3 "Notifications" '\u{EA8F}' "Windows notifications history",
    "layout" 3 "Keyboard Layout" '\u{E765}' "Input language",
    "hardware" 3 "System Load" '\u{E950}' "CPU and memory",
    "cpu" 3 "CPU usage" '\u{E950}' "Processor usage",
    "ram" 3 "RAM usage" '\u{E964}' "Memory usage",
    "gpu" 3 "GPU usage" '\u{E7F4}' "Graphics processor usage (NVIDIA)",
    "battery" 3 "Battery" '\u{E83F}' "Battery charge level and power status",
    "windows_theme" 3 "Windows Theme" '\u{E706}' "Windows light and dark theme toggle",
    "network" 4 "Network throughput" '\u{E839}' "Download and upload throughput",
    "ping" 4 "Ping" '\u{EC05}' "ICMP latency to 1.1.1.1",
    "speedtest" 4 "Speed test" '\u{EC4A}' "Internet speed: the last result and a new test",
    "wifi" 4 "Wi-Fi" '\u{E701}' "Wi-Fi toggle and network list",
    "bluetooth" 4 "Bluetooth" '\u{E702}' "Bluetooth toggle and device list",
    "hotspot" 4 "Hotspot" '\u{E704}' "Mobile hotspot",
    "airplane" 4 "Airplane mode" '\u{E709}' "Airplane mode",
    "music" 5 "Music" '\u{E8D6}' "Media player controls",
    "volume" 5 "Volume" '\u{E767}' "Volume level and mute toggle",
    "calculator" 6 "Calculator" '\u{E8EF}' "Calculations",
    "password" 6 "Password" '\u{E72E}' "Password generator",
    "clipboard" 6 "Clipboard" '\u{E77F}' "What you copied lately",
    "shelf" 6 "Shelf" '\u{E7B8}' "Files, pictures and texts at hand: drop them here, drag them out",
    "ipcalc" 6 "IP calculator" '\u{E968}' "Subnet calculation",
    "weather" 7 "Weather" '\u{E753}' "Temperature and forecast",
    "currency" 7 "Currency" '\u{E8C7}' "Exchange rates",
    "crypto" 7 "Crypto" '\u{E825}' "Cryptocurrency prices",
    "news" 7 "News" '\u{E789}' "Latest news",
];

pub fn widget(id: &str) -> Option<&'static Widget> {
    debug_assert!(WIDGETS.iter().all(|w| known_widget(w.id)));
    WIDGETS.iter().find(|w| w.id == id)
}

pub fn family(index: usize) -> impl Iterator<Item = &'static Widget> {
    WIDGETS.iter().filter(move |w| w.family == index)
}

/// English label of a variant id.
pub fn variant_label(variant: &str) -> &'static str {
    match variant {
        "compact" | "chip" => "Compact",
        "details" => "Detailed",
        "day" => "Day",
        "week" => "Week",
        "full" => "Full",
        "icon" => "Icon",
        "ring" => "Ring",
        "rings" => "Rings",
        "percent" => "Percent",
        "bars" => "Bars",
        "slider" => "Slider",
        "button" => "Button",
        "row" => "Row",
        "switch" => "Switch",
        "strips" => "Strips",
        "digital" => "Digital",
        "analog" => "Analog",
        "date" => "Date",
        "mini" => "Mini",
        "pomodoro" => "Pomodoro",
        "timer" => "Timer",
        "stopwatch" => "Stopwatch",
        _ => "Default",
    }
}

/// Tile caption: a few widgets name their variants differently.
pub fn tile_label(id: &str, variant: &str) -> &'static str {
    match (id, variant) {
        ("recorder", "chip") => "Chip",
        ("quota_claude" | "quota_chatgpt", "rings") => "Two rings",
        ("network" | "ping", "percent") => "Text",
        _ => variant_label(variant),
    }
}

/// Every word of the query starts a word of the widget's name or description.
pub fn matches(name: &str, description: &str, query: &str) -> bool {
    let text = format!("{name} {description}").to_lowercase();
    let words: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
    query.to_lowercase().split_whitespace().all(|q| words.iter().any(|w| w.starts_with(q)))
}
