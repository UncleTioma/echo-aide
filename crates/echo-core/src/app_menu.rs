//! Pure app context menu model and bar pin/unpin helpers.

use crate::apps::{same_app, AppGroup, Identity, PinnedApp, WindowId};
use crate::i18n::tr;
use crate::settings::{BarEntry, BarLayout, Settings};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

const APP_PREFIX: &str = "app:";
const HOST_EXES: &[&str] = &["applicationframehost.exe"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JumpListItem {
    pub label: String,
    pub target: String,
    pub args: String,
    pub work_dir: String,
    pub icon_path: String,
    pub icon_index: i32,
    pub category: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinTarget {
    pub identity: Identity,
    pub name: String,
    pub launch_target: String,
}

impl PinTarget {
    pub fn from_group(group: &AppGroup) -> Self {
        Self { identity: group.identity.clone(), name: group.name.clone(), launch_target: group.launch_target.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppMenuAction {
    LaunchApp,
    LaunchJumpItem(JumpListItem),
    Pin,
    Unpin,
    RunAsAdmin { target: String, args: String },
    OpenFileLocation(String),
    CloseWindows(Vec<WindowId>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppMenuItem {
    Header(String),
    Item { label: String, action: AppMenuAction, enabled: bool, icon_path: String, icon_index: i32 },
    Separator,
}

impl AppMenuItem {
    pub fn action(label: impl Into<String>, action: AppMenuAction) -> Self {
        Self::Item { label: label.into(), action, enabled: true, icon_path: String::new(), icon_index: 0 }
    }
}

fn is_host_exe(path: &str) -> bool {
    let base = path.rsplit(['\\', '/']).next().unwrap_or(path);
    HOST_EXES.iter().any(|h| base.eq_ignore_ascii_case(h))
}

fn is_shell_uri(target: &str) -> bool {
    target.trim().to_ascii_lowercase().starts_with("shell:")
}

/// Stable `BarLayout` entry id (`app:<identity_key>`) when the app has a persistent identity.
pub fn bar_pin_id(identity: &Identity) -> Option<String> {
    let key = identity.key();
    if key.is_empty() {
        None
    } else {
        Some(format!("{APP_PREFIX}{key}"))
    }
}

pub fn is_pinned_in_layout(layout: &BarLayout, identity: &Identity) -> bool {
    let Some(id) = bar_pin_id(identity) else {
        return false;
    };
    layout.entries.iter().any(|e| e.id == id)
}

pub fn is_hidden_in_layout(layout: &BarLayout, identity: &Identity) -> bool {
    let Some(id) = bar_pin_id(identity) else {
        return false;
    };
    layout.items.get(&id).and_then(|m| m.get("hidden")).and_then(Value::as_bool) == Some(true)
}

/// Stores a pinned app in `BarLayout`. Returns `false` if the app has no persistent identity.
pub fn pin_in_layout(layout: &mut BarLayout, target: &PinTarget) -> bool {
    let Some(id) = bar_pin_id(&target.identity) else {
        return false;
    };
    if !layout.entries.iter().any(|e| e.id == id) {
        let entry = BarEntry { id: id.clone(), r#type: "app".into(), ..BarEntry::default() };
        let insert_at = layout
            .entries
            .iter()
            .rposition(|e| e.r#type == "app" || e.id == "pinned")
            .map_or(layout.entries.len(), |i| i + 1);
        layout.entries.insert(insert_at, entry);
    }
    for (key, meta) in &mut layout.items {
        if key != &id && same_app(&identity_from_entry(key, Some(meta)), &target.identity) {
            meta.remove("hidden");
        }
    }
    layout.items.retain(|key, meta| key == &id || !meta.is_empty());
    let meta = layout.items.entry(id).or_default();
    meta.remove("hidden");
    set_opt_str(meta, "name", &target.name);
    set_opt_str(meta, "launch_target", &target.launch_target);
    set_opt_str(meta, "aumid", &target.identity.aumid);
    set_opt_str(meta, "exe_path", &target.identity.exe_path);
    set_opt_str(meta, "package_family", &target.identity.package_family);
    true
}

fn set_opt_str(map: &mut BTreeMap<String, Value>, key: &str, val: &str) {
    let trimmed = val.trim();
    if !trimmed.is_empty() {
        map.insert(key.into(), Value::String(trimmed.to_string()));
    }
}

/// Removes an app pin from `BarLayout`. When `keep_hidden` is true (e.g. a Windows taskbar pin),
/// marks `hidden = true` in `items` so Echo keeps it unpinned without altering Windows shortcuts.
pub fn unpin_in_layout(layout: &mut BarLayout, identity: &Identity, keep_hidden: bool) -> bool {
    let Some(id) = bar_pin_id(identity) else {
        return false;
    };
    let had_entry = layout.entries.iter().any(|e| e.id == id);
    layout.entries.retain(|e| e.id != id);
    if keep_hidden {
        let meta = layout.items.entry(id).or_default();
        meta.insert("hidden".into(), Value::Bool(true));
        true
    } else {
        let had_item = layout.items.remove(&id).is_some();
        had_entry || had_item
    }
}

pub fn pin_to_bar(settings: &mut Settings, target: &PinTarget) -> bool {
    pin_in_layout(&mut settings.bar_layout, target)
}

pub fn unpin_from_bar(settings: &mut Settings, identity: &Identity, keep_hidden: bool) -> bool {
    unpin_in_layout(&mut settings.bar_layout, identity, keep_hidden)
}

/// Toggles an app's pinned state in `settings`. Returns the new pinned state (`true` = pinned).
pub fn toggle_pin_in_settings(settings: &mut Settings, target: &PinTarget, is_windows_pin: bool) -> bool {
    if is_pinned_in_layout(&settings.bar_layout, &target.identity)
        || (is_windows_pin && !is_hidden_in_layout(&settings.bar_layout, &target.identity))
    {
        unpin_from_bar(settings, &target.identity, is_windows_pin);
        false
    } else {
        pin_to_bar(settings, target);
        true
    }
}

fn identity_from_entry(id: &str, meta: Option<&BTreeMap<String, Value>>) -> Identity {
    let str_field =
        |k: &str| meta.and_then(|m| m.get(k)).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
    let mut ident = Identity {
        aumid: str_field("aumid"),
        exe_path: str_field("exe_path"),
        package_family: str_field("package_family"),
    };
    if let Some(raw) = id.strip_prefix(APP_PREFIX) {
        if ident.aumid.is_empty() {
            if let Some(a) = raw.strip_prefix("aumid:") {
                ident.aumid = a.to_string();
            }
        }
        if ident.package_family.is_empty() {
            if let Some(p) = raw.strip_prefix("pkg:") {
                ident.package_family = p.to_string();
            }
        }
        if ident.exe_path.is_empty() {
            if let Some(e) = raw.strip_prefix("exe:") {
                ident.exe_path = e.to_string();
            }
        }
    }
    ident
}

/// Reads Echo-pinned apps stored in `BarLayout`.
pub fn pinned_apps_from_layout(layout: &BarLayout) -> Vec<PinnedApp> {
    let mut out = Vec::new();
    for entry in &layout.entries {
        if entry.r#type != "app" && !entry.id.starts_with(APP_PREFIX) {
            continue;
        }
        let meta = layout.items.get(&entry.id);
        let identity = identity_from_entry(&entry.id, meta);
        if identity.key().is_empty() {
            continue;
        }
        let mut launch_target =
            meta.and_then(|m| m.get("launch_target")).and_then(Value::as_str).unwrap_or("").trim().to_string();
        if launch_target.is_empty() {
            if !identity.aumid.is_empty() {
                launch_target = format!("shell:AppsFolder\\{}", identity.aumid);
            } else {
                launch_target = identity.exe_path.clone();
            }
        }
        let mut name = meta.and_then(|m| m.get("name")).and_then(Value::as_str).unwrap_or("").trim().to_string();
        if name.is_empty() {
            name = fallback_name(&identity, &launch_target);
        }
        out.push(PinnedApp { identity, name, launch_target });
    }
    out
}

fn fallback_name(identity: &Identity, launch_target: &str) -> String {
    let path = if !identity.exe_path.is_empty() { identity.exe_path.as_str() } else { launch_target };
    let base = path.rsplit(['\\', '/']).next().unwrap_or(path);
    if base.len() > 4 && base[base.len() - 4..].eq_ignore_ascii_case(".exe") {
        base[..base.len() - 4].to_string()
    } else if !base.is_empty() {
        base.to_string()
    } else {
        identity.aumid.clone()
    }
}

/// Combines Windows taskbar pins with Echo `BarLayout` pin overrides (hidden pins removed,
/// Echo-pinned apps appended without duplicates).
pub fn merge_pins(windows_pins: &[PinnedApp], layout: &BarLayout) -> Vec<PinnedApp> {
    let mut out = Vec::with_capacity(windows_pins.len() + layout.entries.len());
    let mut seen = HashSet::new();
    for pin in windows_pins {
        if is_hidden_in_layout(layout, &pin.identity) {
            continue;
        }
        let key = pin.identity.key();
        if !key.is_empty() && seen.insert(key) {
            out.push(pin.clone());
        }
    }
    for pin in pinned_apps_from_layout(layout) {
        let key = pin.identity.key();
        if !key.is_empty() && seen.insert(key) && !out.iter().any(|p| same_app(&p.identity, &pin.identity)) {
            out.push(pin);
        }
    }
    out
}

/// True when `identity` is currently pinned on the bar (either in `layout` or in `pinned_on_bar`).
pub fn is_app_pinned(pinned_on_bar: &[Identity], layout: &BarLayout, identity: &Identity) -> bool {
    if identity.key().is_empty() {
        return false;
    }
    if is_pinned_in_layout(layout, identity) {
        return true;
    }
    if is_hidden_in_layout(layout, identity) {
        return false;
    }
    let hidden_match = layout.items.iter().any(|(key, meta)| {
        meta.get("hidden").and_then(Value::as_bool) == Some(true)
            && same_app(&identity_from_entry(key, Some(meta)), identity)
    });
    if hidden_match {
        return false;
    }
    pinned_on_bar.iter().any(|p| same_app(p, identity))
}

fn location_target(group: &AppGroup) -> Option<String> {
    let exe = group.identity.exe_path.trim();
    if !exe.is_empty() && !is_host_exe(exe) && !is_shell_uri(exe) {
        return Some(exe.to_string());
    }
    let launch = group.launch_target.trim();
    if !launch.is_empty() && !is_host_exe(launch) && !is_shell_uri(launch) {
        return Some(launch.to_string());
    }
    None
}

fn admin_target(group: &AppGroup) -> Option<String> {
    location_target(group)
}

fn can_launch(group: &AppGroup) -> bool {
    let launch = group.launch_target.trim();
    (!launch.is_empty() && !is_host_exe(launch))
        || (!group.identity.exe_path.trim().is_empty() && !is_host_exe(&group.identity.exe_path))
        || !group.identity.aumid.trim().is_empty()
}

fn effective_pinned(group: &AppGroup, layout: Option<&BarLayout>) -> bool {
    match layout {
        Some(l) if is_pinned_in_layout(l, &group.identity) => true,
        Some(l) if is_hidden_in_layout(l, &group.identity) => false,
        _ => group.pinned,
    }
}

/// Turns an app's current state and jump list into localized menu items via `tr`.
pub fn build_app_menu(group: &AppGroup, jump_items: &[JumpListItem]) -> Vec<AppMenuItem> {
    build_app_menu_inner(group, jump_items, None, tr)
}

/// Same as [`build_app_menu`], resolving the effective pinned state against `layout`.
pub fn build_app_menu_with_settings(
    group: &AppGroup,
    jump_items: &[JumpListItem],
    layout: &BarLayout,
) -> Vec<AppMenuItem> {
    build_app_menu_inner(group, jump_items, Some(layout), tr)
}

fn build_app_menu_inner(
    group: &AppGroup,
    jump_items: &[JumpListItem],
    layout: Option<&BarLayout>,
    translate: fn(&str) -> &str,
) -> Vec<AppMenuItem> {
    let mut items = Vec::new();
    append_jump_sections(&mut items, jump_items, translate);
    if !items.is_empty() {
        items.push(AppMenuItem::Separator);
    }

    if can_launch(group) {
        let label = if group.name.trim().is_empty() { translate("Open").to_string() } else { group.name.clone() };
        items.push(AppMenuItem::action(label, AppMenuAction::LaunchApp));
    }

    if let Some(target) = admin_target(group) {
        items.push(AppMenuItem::action(
            translate("Run as administrator"),
            AppMenuAction::RunAsAdmin { target, args: String::new() },
        ));
    }

    if let Some(path) = location_target(group) {
        items.push(AppMenuItem::action(translate("Open file location"), AppMenuAction::OpenFileLocation(path)));
    }

    if bar_pin_id(&group.identity).is_some() {
        if effective_pinned(group, layout) {
            items.push(AppMenuItem::action(translate("Unpin from bar"), AppMenuAction::Unpin));
        } else {
            items.push(AppMenuItem::action(translate("Pin to bar"), AppMenuAction::Pin));
        }
    }

    if !group.windows.is_empty() {
        if !items.is_empty() {
            items.push(AppMenuItem::Separator);
        }
        let ids: Vec<WindowId> = group.windows.iter().map(|w| w.id).collect();
        let label = if ids.len() == 1 { translate("Close window") } else { translate("Close all windows") };
        items.push(AppMenuItem::action(label, AppMenuAction::CloseWindows(ids)));
    }

    items
}

fn append_jump_sections(out: &mut Vec<AppMenuItem>, jump_items: &[JumpListItem], translate: fn(&str) -> &str) {
    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<&JumpListItem>> = BTreeMap::new();
    for item in jump_items {
        if item.label.trim().is_empty() || item.target.trim().is_empty() {
            continue;
        }
        let cat = if item.category.trim().is_empty() { "Recent" } else { item.category.trim() };
        if !grouped.contains_key(cat) {
            order.push(cat.to_string());
        }
        grouped.entry(cat.to_string()).or_default().push(item);
    }

    // Keep Tasks first even if Recent/Custom items appeared earlier in input order.
    if let Some(pos) = order.iter().position(|c| c.eq_ignore_ascii_case("Tasks")) {
        order[..=pos].rotate_right(1);
    }

    for (idx, cat) in order.iter().enumerate() {
        if idx > 0 {
            out.push(AppMenuItem::Separator);
        }
        let header = match cat.as_str() {
            "Tasks" => translate("Tasks"),
            "Pinned" => translate("Pinned"),
            "Recent" => translate("Recent"),
            "Frequent" => translate("Frequent"),
            other => other,
        };
        out.push(AppMenuItem::Header(header.to_string()));
        if let Some(entries) = grouped.get(cat) {
            for item in entries {
                out.push(AppMenuItem::Item {
                    label: item.label.clone(),
                    action: AppMenuAction::LaunchJumpItem((*item).clone()),
                    enabled: true,
                    icon_path: item.icon_path.clone(),
                    icon_index: item.icon_index,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::Window;
    use crate::settings;

    fn sample_group(exe: &str, aumid: &str, windows: usize, pinned: bool) -> AppGroup {
        let identity = Identity { exe_path: exe.into(), aumid: aumid.into(), package_family: String::new() };
        let ws = (1..=windows)
            .map(|i| Window {
                id: i as u64,
                identity: identity.clone(),
                title: format!("Win {i}"),
                ..Default::default()
            })
            .collect();
        AppGroup {
            key: identity.key(),
            identity,
            name: "Code".into(),
            launch_target: if aumid.is_empty() { exe.into() } else { format!("shell:AppsFolder\\{aumid}") },
            pinned,
            running: windows > 0,
            windows: ws,
            ..Default::default()
        }
    }

    #[test]
    fn desktop_app_single_window_menu_has_all_actions() {
        let g = sample_group(r"C:\Apps\code.exe", "", 1, false);
        let menu = build_app_menu(&g, &[]);
        assert_eq!(
            menu,
            vec![
                AppMenuItem::action("Code", AppMenuAction::LaunchApp),
                AppMenuItem::action(
                    "Run as administrator",
                    AppMenuAction::RunAsAdmin { target: r"C:\Apps\code.exe".into(), args: String::new() }
                ),
                AppMenuItem::action("Open file location", AppMenuAction::OpenFileLocation(r"C:\Apps\code.exe".into())),
                AppMenuItem::action("Pin to bar", AppMenuAction::Pin),
                AppMenuItem::Separator,
                AppMenuItem::action("Close window", AppMenuAction::CloseWindows(vec![1])),
            ]
        );
    }

    #[test]
    fn multi_window_pinned_app_shows_unpin_and_close_all() {
        let g = sample_group(r"C:\Apps\code.exe", "", 3, true);
        let menu = build_app_menu(&g, &[]);
        assert!(menu.contains(&AppMenuItem::action("Unpin from bar", AppMenuAction::Unpin)));
        assert!(menu.contains(&AppMenuItem::action("Close all windows", AppMenuAction::CloseWindows(vec![1, 2, 3]))));
    }

    #[test]
    fn store_app_without_local_exe_omits_admin_and_file_location() {
        let g = sample_group("", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App", 0, true);
        let menu = build_app_menu(&g, &[]);
        assert!(!menu.iter().any(|i| matches!(i, AppMenuItem::Item { action: AppMenuAction::RunAsAdmin { .. }, .. })));
        assert!(!menu
            .iter()
            .any(|i| matches!(i, AppMenuItem::Item { action: AppMenuAction::OpenFileLocation(_), .. })));
        assert!(!menu.iter().any(|i| matches!(i, AppMenuItem::Item { action: AppMenuAction::CloseWindows(_), .. })));
        assert!(menu.contains(&AppMenuItem::action("Unpin from bar", AppMenuAction::Unpin)));
    }

    #[test]
    fn unresolved_host_window_only_allows_close() {
        let g = sample_group(r"C:\Windows\System32\ApplicationFrameHost.exe", "", 1, false);
        let menu = build_app_menu(&g, &[]);
        assert_eq!(menu, vec![AppMenuItem::action("Close window", AppMenuAction::CloseWindows(vec![1]))]);
    }

    #[test]
    fn jump_list_tasks_are_ordered_first_and_separated() {
        let g = sample_group(r"C:\Apps\browser.exe", "Browser.Id", 1, false);
        let jump = vec![
            JumpListItem {
                label: "readme.txt".into(),
                target: r"C:\docs\readme.txt".into(),
                category: "Recent".into(),
                ..Default::default()
            },
            JumpListItem {
                label: "New private window".into(),
                target: r"C:\Apps\browser.exe".into(),
                args: "--incognito".into(),
                category: "Tasks".into(),
                ..Default::default()
            },
            JumpListItem {
                label: "   ".into(),
                target: r"C:\ignored.txt".into(),
                category: "Recent".into(),
                ..Default::default()
            },
        ];
        let menu = build_app_menu(&g, &jump);
        assert_eq!(menu[0], AppMenuItem::Header("Tasks".into()));
        assert_eq!(menu[1], AppMenuItem::action("New private window", AppMenuAction::LaunchJumpItem(jump[1].clone())));
        assert_eq!(menu[2], AppMenuItem::Separator);
        assert_eq!(menu[3], AppMenuItem::Header("Recent".into()));
        assert_eq!(menu[4], AppMenuItem::action("readme.txt", AppMenuAction::LaunchJumpItem(jump[0].clone())));
        assert_eq!(menu[5], AppMenuItem::Separator);
    }

    #[test]
    fn pin_and_unpin_persist_through_settings_roundtrip() {
        let mut s = Settings::default();
        let target = PinTarget {
            identity: Identity { exe_path: r"C:\Apps\Tool.exe".into(), ..Default::default() },
            name: "Tool".into(),
            launch_target: r"C:\Apps\Tool.exe".into(),
        };
        assert!(pin_to_bar(&mut s, &target));
        assert!(is_pinned_in_layout(&s.bar_layout, &target.identity));

        let json = settings::to_json(&s);
        let (reloaded, warnings) = settings::parse(&json);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(is_pinned_in_layout(&reloaded.bar_layout, &target.identity));

        let pins = pinned_apps_from_layout(&reloaded.bar_layout);
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].name, "Tool");
        assert_eq!(pins[0].launch_target, r"C:\Apps\Tool.exe");
    }

    #[test]
    fn unpin_windows_pin_keeps_hidden_flag_across_settings_roundtrip() {
        let win_pin = PinnedApp {
            identity: Identity { exe_path: r"C:\Apps\WinPin.exe".into(), ..Default::default() },
            name: "WinPin".into(),
            launch_target: r"C:\Users\A\WinPin.lnk".into(),
        };
        let mut s = Settings::default();
        assert!(!toggle_pin_in_settings(
            &mut s,
            &PinTarget {
                identity: win_pin.identity.clone(),
                name: win_pin.name.clone(),
                launch_target: win_pin.launch_target.clone(),
            },
            true
        ));

        let (reloaded, _) = settings::parse(&settings::to_json(&s));
        assert!(is_hidden_in_layout(&reloaded.bar_layout, &win_pin.identity));
        assert!(merge_pins(std::slice::from_ref(&win_pin), &reloaded.bar_layout).is_empty());

        let g = AppGroup {
            key: win_pin.identity.key(),
            identity: win_pin.identity.clone(),
            name: win_pin.name,
            launch_target: win_pin.launch_target,
            pinned: true,
            ..Default::default()
        };
        let menu = build_app_menu_with_settings(&g, &[], &reloaded.bar_layout);
        assert!(menu.contains(&AppMenuItem::action("Pin to bar", AppMenuAction::Pin)));
    }

    #[test]
    fn ukrainian_keys_exist_and_translate() {
        let uk = include_str!("../i18n/uk.txt");
        assert!(crate::i18n::validate(uk).is_empty(), "uk.txt validation failed");
        let mut map = std::collections::HashMap::new();
        for line in uk.lines() {
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('\t') {
                map.insert(k, v);
            }
        }
        for key in [
            "Tasks",
            "Pinned",
            "Recent",
            "Frequent",
            "Open",
            "Pin to bar",
            "Unpin from bar",
            "Run as administrator",
            "Open file location",
            "Close window",
            "Close all windows",
        ] {
            assert!(map.contains_key(key), "missing key in uk.txt: {key}");
        }
    }

    #[test]
    fn pinning_already_pinned_or_hidden_app_behaves_correctly() {
        let mut s = Settings::default();
        let target = PinTarget {
            identity: Identity {
                exe_path: r"C:\Apps\Tool.exe".into(),
                aumid: "Vendor.Tool_1234567890abc!App".into(),
                ..Default::default()
            },
            name: "Tool".into(),
            launch_target: r"shell:AppsFolder\Vendor.Tool_1234567890abc!App".into(),
        };
        assert!(pin_to_bar(&mut s, &target));
        assert!(pin_to_bar(&mut s, &target));
        assert_eq!(s.bar_layout.entries.iter().filter(|e| e.r#type == "app").count(), 1);
        assert_eq!(pinned_apps_from_layout(&s.bar_layout).len(), 1);

        assert!(unpin_from_bar(&mut s, &target.identity, true));
        assert!(is_hidden_in_layout(&s.bar_layout, &target.identity));
        assert!(!is_pinned_in_layout(&s.bar_layout, &target.identity));
        assert!(!is_app_pinned(&[], &s.bar_layout, &target.identity));

        assert!(pin_to_bar(&mut s, &target));
        assert!(!is_hidden_in_layout(&s.bar_layout, &target.identity));
        assert!(is_pinned_in_layout(&s.bar_layout, &target.identity));
        assert!(is_app_pinned(&[], &s.bar_layout, &target.identity));
        assert_eq!(pinned_apps_from_layout(&s.bar_layout).len(), 1);
    }

    #[test]
    fn is_app_pinned_respects_windows_pins_and_hidden_overrides() {
        let mut s = Settings::default();
        let win_id = Identity { exe_path: r"C:\Apps\Win.exe".into(), ..Default::default() };
        assert!(is_app_pinned(std::slice::from_ref(&win_id), &s.bar_layout, &win_id));

        assert!(unpin_from_bar(&mut s, &win_id, true));
        assert!(!is_app_pinned(std::slice::from_ref(&win_id), &s.bar_layout, &win_id));

        let target = PinTarget {
            identity: Identity { exe_path: r"C:\Apps\Win.exe".into(), aumid: "Win.App".into(), ..Default::default() },
            name: "Win".into(),
            launch_target: r"C:\Apps\Win.lnk".into(),
        };
        assert!(pin_to_bar(&mut s, &target));
        assert!(is_app_pinned(std::slice::from_ref(&win_id), &s.bar_layout, &target.identity));
        assert!(!is_hidden_in_layout(&s.bar_layout, &win_id));
    }
}
