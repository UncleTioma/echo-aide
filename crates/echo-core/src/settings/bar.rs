//! Persisted Go bar layouts v0–v5, normalized to v5 screen groups.

use super::*;
use std::collections::BTreeSet;

pub const MAX_ENTRIES: usize = 1000;
pub const MAX_PAGE_BREAKS: usize = 8;
pub const MAX_OFFSET: i32 = 8192;

fn is_zero(value: &i32) -> bool {
    *value == 0
}
fn is_false(value: &bool) -> bool {
    !*value
}

model!(BarEntry {
    id: String = String::new(),
    r#type: String = String::new(),
    #[serde(skip_serializing_if = "String::is_empty")]
    preset: String = String::new(),
    #[serde(skip_serializing_if = "String::is_empty")]
    variant: String = String::new(),
    #[serde(skip_serializing_if = "String::is_empty")]
    window: String = String::new(),
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<f64> = None,
    #[serde(skip_serializing_if = "is_zero")]
    offset: i32 = 0,
    #[serde(skip_serializing_if = "String::is_empty")]
    size: String = String::new(),
    #[serde(skip_serializing_if = "is_zero")]
    width: i32 = 0,
    #[serde(skip_serializing_if = "is_false")]
    flex: bool = false,
    #[serde(skip_serializing_if = "is_false")]
    page: bool = false,
    #[serde(skip_serializing_if = "is_false")]
    joined: bool = false,
});

model!(BarBlock {
    id: String = String::new(),
    r#type: String = String::new(),
    slot: i32 = 0,
    span: i32 = 0,
    #[serde(skip_serializing_if = "String::is_empty")]
    preset: String = String::new(),
    #[serde(skip_serializing_if = "String::is_empty")]
    variant: String = String::new(),
});

model!(BarZones {
    left: Vec<String> = Vec::new(),
    center: Vec<String> = Vec::new(),
    right: Vec<String> = Vec::new(),
});

model!(BarLayout {
    dock: String = "bottom".into(),
    length: f64 = 1.0,
    align: String = "center".into(),
    version: i32 = 5,
    /// "reserve" or "autohide"; empty (never saved) means reserve.
    #[serde(skip_serializing_if = "String::is_empty")]
    mode: String = String::new(),
    main_screen: i32 = 1,
    entries: Vec<BarEntry> = default_entries(),
    items: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new(),
    #[serde(skip_serializing_if = "is_zero")]
    slot_size: i32 = 0,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    blocks: Vec<BarBlock> = Vec::new(),
    #[serde(skip_serializing_if = "Option::is_none")]
    zones: Option<BarZones> = None,
});

impl BarLayout {
    pub(super) fn validate(&mut self, warnings: &mut Vec<Warning>) {
        let mut invalid = |path: String| warnings.push(Warning::InvalidField { path });
        if !matches!(self.dock.as_str(), "bottom" | "top" | "left" | "right") {
            self.dock = "bottom".into();
            invalid("bar_layout.dock".into());
        }
        if !matches!(self.align.as_str(), "start" | "center" | "end") {
            self.align = "center".into();
            invalid("bar_layout.align".into());
        }
        if !self.length.is_finite() || !(0.3..=1.0).contains(&self.length) {
            self.length = 1.0;
            invalid("bar_layout.length".into());
        }
        if !(0..=5).contains(&self.version) {
            self.version = 5;
            invalid("bar_layout.version".into());
        }
        for (index, entry) in self.entries.iter_mut().enumerate() {
            if !entry.preset.is_empty() && !matches!(entry.preset.as_str(), "compact" | "standard" | "expanded") {
                invalid(format!("bar_layout.entries[{index}].preset"));
            }
            // Old layouts wrote "ring" for the hardware widget.
            if entry.id == "hardware" && entry.variant == "ring" {
                entry.variant = "rings".into();
            }
            // Gemini's limits are per day: it has no two-ring look.
            if entry.id == "quota_gemini" && entry.variant == "rings" {
                entry.variant = "ring".into();
            }
            if !entry.variant.is_empty() && !variants(&entry.id).contains(&entry.variant.as_str()) {
                invalid(format!("bar_layout.entries[{index}].variant"));
            }
            if entry.at.is_some_and(|at| !at.is_finite() || !(0.0..=1.0).contains(&at)) {
                entry.at = None;
                invalid(format!("bar_layout.entries[{index}].at"));
            }
            if !(0..=MAX_OFFSET).contains(&entry.offset) {
                entry.offset = 0;
                invalid(format!("bar_layout.entries[{index}].offset"));
            }
        }
        *self = normalize_bar_layout(std::mem::take(self));
    }
}

pub fn variants(id: &str) -> &'static [&'static str] {
    match id {
        "cpu" | "ram" | "gpu" | "network" | "ping" => &["ring", "percent", "bars"],
        "quota_claude" | "quota_chatgpt" => &["ring", "rings", "chip"],
        "quota_gemini" => &["ring", "chip"],
        "recorder" => &["chip", "icon"],
        "volume" => &["icon", "slider"],
        "battery" => &["chip", "details"],
        "aliases" => &["button", "row"],
        "quick_toggles" | "wifi" | "bluetooth" => &["full", "compact"],
        "windows_theme" => &["switch", "icon"],
        "recycle_bin" => &["full", "icon"],
        "quick_settings" => &["strips", "percent"],
        "clock" => &["digital", "analog", "date"],
        "weather" => &["chip", "details", "day", "week"],
        "speedtest" => &["chip", "details"],
        "music" => &["full", "compact", "mini"],
        "hardware" => &["rings", "bars", "percent"],
        "timer" => &["pomodoro", "timer", "stopwatch"],
        _ => &[],
    }
}

pub fn known_widget(id: &str) -> bool {
    !variants(id).is_empty()
        || matches!(
            id,
            "hotspot"
                | "airplane"
                | "echo"
                | "notifications"
                | "start"
                | "apps"
                | "pinned"
                | "layout"
                | "quick_panel"
                | "tray"
                | "currency"
                | "crypto"
                | "news"
                | "calculator"
                | "password"
                | "clipboard"
                | "shelf"
                | "ipcalc"
                | "filesearch"
                | "projects"
                | "downloads"
                | "terminal"
        )
}

fn entry_type(id: &str, kind: &str) -> String {
    if id == "echo" {
        "widget".into()
    } else if !kind.is_empty() {
        kind.into()
    } else if id.starts_with("app:") {
        "app".into()
    } else {
        "widget".into()
    }
}

fn valid(id: &str, kind: &str) -> bool {
    !id.is_empty()
        && match kind {
            "widget" => known_widget(id),
            "app" | "spacer" => true,
            _ => false,
        }
}

pub fn groupable(entry: &BarEntry) -> bool {
    if entry.r#type != "widget"
        || !known_widget(&entry.id)
        || matches!(entry.id.as_str(), "echo" | "start" | "apps" | "pinned" | "music" | "recorder")
    {
        return false;
    }
    !matches!(
        (entry.id.as_str(), entry.variant.as_str()),
        ("volume", "slider")
            | ("battery" | "weather" | "speedtest", "details")
            | ("weather", "day" | "week")
            | ("clock", "analog")
            | ("aliases", "row")
    )
}

pub fn normalize_bar_length(length: f64) -> f64 {
    if !length.is_finite() || length == 0.0 {
        1.0
    } else {
        length.clamp(0.3, 1.0)
    }
}

fn entry(id: &str, at: Option<f64>, variant: &str) -> BarEntry {
    BarEntry {
        id: id.into(),
        r#type: "widget".into(),
        at,
        variant: variant.into(),
        preset: if id == "echo" { "standard".into() } else { String::new() },
        ..BarEntry::default()
    }
}

fn default_entries() -> Vec<BarEntry> {
    vec![
        entry("pinned", Some(0.5), ""),
        BarEntry { id: "sp-page".into(), r#type: "spacer".into(), page: true, ..BarEntry::default() },
        entry("music", Some(0.0), "full"),
        entry("start", Some(0.5), ""),
        entry("filesearch", None, ""),
        entry("aliases", None, "button"),
        entry("echo", None, ""),
        entry("notifications", None, ""),
        entry("timer", None, "pomodoro"),
        entry("password", None, ""),
        entry("tray", Some(1.0), ""),
        entry("weather", None, "chip"),
        entry("layout", None, ""),
        entry("quick_panel", None, ""),
        entry("clock", None, "digital"),
    ]
}

fn spacer(id: String, flex: bool, size: &str) -> BarEntry {
    BarEntry { id, r#type: "spacer".into(), flex, size: size.into(), ..BarEntry::default() }
}

fn migrate_blocks(blocks: Vec<BarBlock>) -> Vec<BarEntry> {
    let mut seen = BTreeSet::new();
    let mut blocks: Vec<_> = blocks
        .into_iter()
        .take(MAX_ENTRIES)
        .filter_map(|mut block| {
            block.r#type = entry_type(&block.id, &block.r#type);
            (block.r#type != "spacer" && valid(&block.id, &block.r#type) && seen.insert(block.id.clone()))
                .then_some(block)
        })
        .collect();
    blocks.sort_by_key(|block| block.slot);
    let mut result = Vec::new();
    let mut previous: Option<(i32, i32)> = None;
    let mut n = 0;
    for block in blocks {
        let gap = previous.map_or(i64::from(block.slot), |(slot, span)| {
            i64::from(block.slot) - i64::from(slot) - i64::from(span.max(1))
        });
        if gap > 8 || (previous.is_some() && gap > 0) {
            n += 1;
            result.push(spacer(
                format!("sp-{n}"),
                gap > 8,
                if gap > 8 {
                    ""
                } else if gap > 2 {
                    "m"
                } else {
                    "s"
                },
            ));
        }
        previous = Some((block.slot, block.span));
        result.push(BarEntry {
            id: block.id,
            r#type: block.r#type,
            preset: block.preset,
            variant: block.variant,
            ..BarEntry::default()
        });
    }
    result
}

fn migrate_zones(zones: Option<BarZones>) -> Vec<BarEntry> {
    let Some(zones) = zones else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, zone) in [zones.left, zones.center, zones.right].into_iter().enumerate() {
        if index > 0 {
            result.push(spacer(format!("sp-{index}"), true, ""));
        }
        for id in zone.into_iter().take(MAX_ENTRIES) {
            let kind = entry_type(&id, "");
            if valid(&id, &kind) && seen.insert(id.clone()) {
                result.push(BarEntry { id, r#type: kind, ..BarEntry::default() });
            }
        }
    }
    result
}

fn normalize_entry(mut e: BarEntry) -> BarEntry {
    match e.r#type.as_str() {
        "app" => {
            BarEntry { id: e.id, r#type: e.r#type, at: e.at, offset: e.offset, extra: e.extra, ..BarEntry::default() }
        }
        "widget" => {
            if !e.id.starts_with("quota_") {
                e.window.clear();
            }
            e.page = false;
            e.size.clear();
            e.width = 0;
            e.flex = false;
            if !matches!(e.preset.as_str(), "compact" | "standard" | "expanded") {
                e.preset.clear();
            }
            if e.id == "echo" && e.preset.is_empty() {
                e.preset = "standard".into();
            }
            let choices = variants(&e.id);
            if !choices.contains(&e.variant.as_str()) {
                e.variant = choices.first().unwrap_or(&"").to_string();
            }
            e
        }
        _ => {
            e.window.clear();
            e.joined = false;
            e.preset.clear();
            e.variant.clear();
            e.at = None;
            e.offset = 0;
            if e.page || e.flex {
                e.size.clear();
                e.width = 0;
                if e.page {
                    e.flex = false;
                }
            } else if e.width > 0 {
                e.size.clear();
            } else {
                e.width = 0;
                if !matches!(e.size.as_str(), "s" | "m" | "l") {
                    e.size = "m".into();
                }
            }
            e
        }
    }
}

fn round_at(value: f64) -> f64 {
    let value = (value * 10000.0).round() / 10000.0;
    if value == 0.0 {
        0.0
    } else {
        value
    }
}

fn migrate_screen(screen: &[BarEntry]) -> Vec<BarEntry> {
    if !screen.iter().any(|e| e.r#type == "spacer") {
        return screen.to_vec();
    }
    let flex_count = screen.iter().filter(|e| e.r#type == "spacer" && e.flex).count();
    let mut segment = 0;
    let mut has_entry = false;
    let mut pending: i32 = 0;
    let mut broke_join = false;
    let mut result = Vec::new();
    for mut e in screen.iter().cloned() {
        if e.r#type == "spacer" {
            if e.flex {
                segment += 1;
                has_entry = false;
                pending = 0;
                broke_join = false;
            } else {
                let width = if e.width > 0 {
                    e.width.min(MAX_OFFSET)
                } else {
                    match e.size.as_str() {
                        "s" => 12,
                        "l" => 96,
                        _ => 32,
                    }
                };
                pending = (pending + width).min(MAX_OFFSET);
                broke_join = true;
            }
            continue;
        }
        if !has_entry {
            has_entry = true;
            e.at = Some(if flex_count > 0 { round_at(segment as f64 / flex_count as f64) } else { 0.5 });
            e.offset = 0;
            e.joined = false;
        } else {
            e.at = None;
            if broke_join {
                e.joined = false;
                e.offset = (e.offset.clamp(0, MAX_OFFSET) + pending).min(MAX_OFFSET);
            } else if e.joined {
                e.offset = 0;
            } else {
                e.offset = e.offset.clamp(0, MAX_OFFSET);
            }
        }
        pending = 0;
        broke_join = false;
        result.push(e);
    }
    result
}

fn normalize_screen(screen: &[BarEntry]) -> Vec<BarEntry> {
    let mut groups: Vec<Vec<BarEntry>> = Vec::new();
    for (index, mut e) in migrate_screen(screen).into_iter().enumerate() {
        e.at = e.at.filter(|at| at.is_finite()).map(|at| round_at(at.clamp(0.0, 1.0)));
        if index == 0 && e.at.is_none() {
            e.at = Some(0.5);
        }
        if e.at.is_some() {
            e.joined = false;
            groups.push(vec![e]);
        } else if let Some(group) = groups.last_mut() {
            group.push(e);
        }
    }
    groups.sort_by(|a, b| a[0].at.unwrap_or(0.5).total_cmp(&b[0].at.unwrap_or(0.5)));
    let mut previous_ok = false;
    groups
        .into_iter()
        .flatten()
        .map(|mut e| {
            let ok = groupable(&e);
            e.joined = e.joined && e.at.is_none() && previous_ok && ok;
            previous_ok = ok;
            e.offset = if e.at.is_some() || e.joined { 0 } else { e.offset.clamp(0, MAX_OFFSET) };
            e
        })
        .collect()
}

pub fn normalize_bar_layout(mut layout: BarLayout) -> BarLayout {
    // The removed "keep bar on desktop" setting is dropped; an unset mode means Reserve.
    layout.extra.remove("keep_on_desktop");
    let mode = match layout.mode.as_str() {
        "reserve" | "autohide" => std::mem::take(&mut layout.mode),
        _ => String::new(),
    };
    let mut entries = match layout.version {
        3 => migrate_blocks(std::mem::take(&mut layout.blocks)),
        i if i < 3 => migrate_zones(layout.zones.take()),
        _ => std::mem::take(&mut layout.entries),
    };
    if entries.is_empty() {
        entries = default_entries();
        layout.main_screen = 1;
    }
    entries.truncate(MAX_ENTRIES);
    let mut reserved: BTreeSet<_> = entries.iter().map(|e| e.id.clone()).collect();
    let mut seen = BTreeSet::new();
    let mut retained = Vec::new();
    let mut generated = 1;
    for mut e in entries {
        e.r#type = entry_type(&e.id, &e.r#type);
        if e.r#type == "widget" && e.id == "apps" {
            e.id = "pinned".into();
        }
        if e.r#type == "spacer" && (e.id.is_empty() || seen.contains(&e.id)) {
            loop {
                let id = format!("sp-{generated}");
                generated += 1;
                if !reserved.contains(&id) && !seen.contains(&id) {
                    reserved.insert(id.clone());
                    e.id = id;
                    break;
                }
            }
        }
        if valid(&e.id, &e.r#type) && seen.insert(e.id.clone()) {
            retained.push(e);
        }
    }
    if !seen.contains("echo") {
        retained.truncate(MAX_ENTRIES - 1);
        retained.push(entry("echo", None, ""));
    }
    let mut pages = 0;
    let cleaned: Vec<_> = retained
        .into_iter()
        .map(normalize_entry)
        .filter(|e| {
            if e.page {
                pages += 1;
                pages <= MAX_PAGE_BREAKS
            } else {
                true
            }
        })
        .collect();
    let mut entries = Vec::new();
    let mut start = 0;
    for (index, e) in cleaned.iter().enumerate() {
        if e.page {
            entries.extend(normalize_screen(&cleaned[start..index]));
            entries.push(e.clone());
            start = index + 1;
        }
    }
    entries.extend(normalize_screen(&cleaned[start..]));
    let screens = entries.iter().filter(|e| e.page).count() + 1;
    let main_screen =
        if layout.main_screen > 0 && (layout.main_screen as usize) < screens { layout.main_screen } else { 0 };
    let ids: BTreeSet<_> = entries.iter().map(|e| e.id.as_str()).collect();
    layout.items.retain(|id, values| {
        ids.contains(id.as_str())
            || (id.starts_with("app:") && values.get("hidden") == Some(&Value::Bool(true)))
            || (id == "pinned" && values.get("removed") == Some(&Value::Bool(true)))
    });
    BarLayout {
        version: 5,
        mode,
        dock: if matches!(layout.dock.as_str(), "top" | "left" | "right") { layout.dock } else { "bottom".into() },
        length: normalize_bar_length(layout.length),
        align: if matches!(layout.align.as_str(), "start" | "end") { layout.align } else { "center".into() },
        main_screen,
        entries,
        items: layout.items,
        slot_size: 0,
        blocks: Vec::new(),
        zones: None,
        extra: layout.extra,
    }
}

/// Inserts the notifications bell widget right after `echo` once for existing saved layouts.
pub fn ensure_notifications_widget(settings: &mut Settings) -> bool {
    if settings.notifications_widget_added {
        return false;
    }
    settings.notifications_widget_added = true;
    if !settings.bar_layout.entries.iter().any(|e| e.id == "notifications") {
        let at = settings.bar_layout.entries.iter().position(|e| e.id == "echo").map_or(0, |i| i + 1);
        settings.bar_layout.entries.insert(at, entry("notifications", None, ""));
        settings.bar_layout = normalize_bar_layout(std::mem::take(&mut settings.bar_layout));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_puts_notifications_right_after_echo() {
        let d = BarLayout::default();
        let echo = d.entries.iter().position(|e| e.id == "echo").unwrap();
        assert_eq!(d.entries.get(echo + 1).map(|e| e.id.as_str()), Some("notifications"));
    }

    #[test]
    fn existing_layout_gets_notifications_once_and_stays_removed_after_user_deletes_it() {
        let mut s: Settings = serde_json::from_str(
            r#"{"bar_layout":{"version":5,"entries":[{"id":"echo","type":"widget","at":0.5},{"id":"clock","type":"widget","at":1.0}]}}"#,
        )
        .unwrap();
        assert!(!s.notifications_widget_added);
        assert!(ensure_notifications_widget(&mut s));
        assert!(s.notifications_widget_added);
        let ids: Vec<_> = s.bar_layout.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["echo", "notifications", "clock"]);

        // Re-running does nothing once migrated.
        assert!(!ensure_notifications_widget(&mut s));

        // Simulate saving, removing the widget in bar edit mode, and reloading.
        s.bar_layout.entries.retain(|e| e.id != "notifications");
        let saved = crate::settings::to_json(&s);
        let (mut reloaded, warnings) = crate::settings::parse(&saved);
        assert!(warnings.is_empty());
        assert!(!ensure_notifications_widget(&mut reloaded));
        let ids: Vec<_> = reloaded.bar_layout.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["echo", "clock"]);
    }
}
