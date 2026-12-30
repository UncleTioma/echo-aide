//! Windows jump lists and app context menu actions.

mod actions;
mod cfb;
mod com;
pub mod parse;

pub use actions::{close_windows, launch_jump_item, open_file_location, run_as_admin};
pub use echo_core::app_menu::JumpListItem;

use crate::icons::lnk;
use parse::{
    candidate_app_id_hashes, deduplicate_jump_list, parse_custom_destinations, parse_dest_list, parse_shell_link,
};
use std::path::{Path, PathBuf};

const DEFAULT_MAX_ITEMS: usize = 16;
const CATEGORY_MAX: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JumpListQuery {
    pub aumid: String,
    pub exe_path: String,
    pub shortcut_path: String,
    pub max_items: usize,
}

impl JumpListQuery {
    pub fn for_aumid(aumid: impl Into<String>) -> Self {
        Self { aumid: aumid.into(), max_items: DEFAULT_MAX_ITEMS, ..Default::default() }
    }
}

fn resolve_identity(query: &JumpListQuery) -> (String, String) {
    let mut aumid = query.aumid.trim().to_string();
    let mut exe_path = query.exe_path.trim().to_string();
    let shortcut = query.shortcut_path.trim();
    if let Some(info) = (!shortcut.is_empty() && shortcut.to_ascii_lowercase().ends_with(".lnk"))
        .then(|| lnk::read(Path::new(shortcut)))
        .flatten()
    {
        if aumid.is_empty() {
            aumid = info.aumid;
        }
        if exe_path.is_empty() {
            exe_path = info.target;
        }
    }
    (aumid, exe_path)
}

fn resolve_fallback(mut item: JumpListItem, raw: &[u8]) -> JumpListItem {
    if let Some(mut resolved) = com::resolve_shell_link_bytes(raw) {
        resolved.category = item.category;
        if !item.label.is_empty() {
            resolved.label = item.label;
        }
        item = resolved;
    }
    item
}

fn read_custom_dir(custom_dir: &Path, hashes: &[String]) -> Vec<JumpListItem> {
    let mut out = Vec::new();
    for hash in hashes {
        let Ok(raw) = std::fs::read(custom_dir.join(format!("{hash}.customDestinations-ms"))) else {
            continue;
        };
        for entry in parse_custom_destinations(&raw) {
            if entry.is_separator {
                continue;
            }
            let mut item = entry.item;
            if item.target.is_empty() && !entry.raw.is_empty() {
                item = resolve_fallback(item, &entry.raw);
            }
            if !item.target.is_empty() && !item.label.is_empty() {
                out.push(item);
            }
        }
    }
    // Keep Tasks visible ahead of Recent/Custom categories (Chrome/Edge write many Recent entries first).
    out.sort_by_key(|item| i32::from(item.category != "Tasks"));
    out
}

fn read_automatic_file(path: &Path, max_total: usize) -> Vec<JumpListItem> {
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    let Some(contents) = cfb::read_streams(&bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(entries) = contents.streams.get("destlist").and_then(|raw| parse_dest_list(raw).ok()) {
        for e in entries {
            if out.len() >= max_total {
                break;
            }
            let Some(raw) = contents.streams.get(&e.stream_name.to_ascii_lowercase()) else {
                continue;
            };
            let Ok((parsed, _)) = parse_shell_link(raw) else {
                continue;
            };
            if parsed.is_separator {
                continue;
            }
            let mut item = parsed.item;
            if item.target.is_empty() {
                if let Some(resolved) = com::resolve_shell_link_bytes(raw) {
                    item = resolved;
                } else if !e.path.is_empty() {
                    item.target = e.path.clone();
                }
            }
            if item.label.is_empty() && !e.path.is_empty() {
                item.label = e.path.rsplit(['\\', '/']).next().unwrap_or(&e.path).to_string();
            }
            item.category = if e.pinned { "Pinned".into() } else { "Recent".into() };
            out.push(item);
        }
        return deduplicate_jump_list(out, max_total);
    }

    for name in &contents.order {
        if out.len() >= max_total {
            break;
        }
        if name == "destlist" {
            continue;
        }
        let Some(raw) = contents.streams.get(name) else {
            continue;
        };
        let Ok((parsed, _)) = parse_shell_link(raw) else {
            continue;
        };
        if parsed.is_separator {
            continue;
        }
        let mut item = parsed.item;
        if item.target.is_empty() {
            item = com::resolve_shell_link_bytes(raw).unwrap_or(item);
        }
        item.category = "Recent".into();
        out.push(item);
    }
    deduplicate_jump_list(out, max_total)
}

/// Reads tasks, pinned, recent, and frequent jump list items for an app (blocking; call off UI thread).
pub fn read_jump_list(query: &JumpListQuery) -> Vec<JumpListItem> {
    let max_items = if query.max_items == 0 { DEFAULT_MAX_ITEMS } else { query.max_items };
    let (aumid, exe_path) = resolve_identity(query);
    let hashes = candidate_app_id_hashes(&aumid, &exe_path, &com::known_folders());
    let app_data = std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(PathBuf::from);

    let custom_items = match &app_data {
        Some(base) => read_custom_dir(&base.join(r"Microsoft\Windows\Recent\CustomDestinations"), &hashes),
        None => Vec::new(),
    };

    let mut auto_items = if !aumid.is_empty() { com::read_app_doc_lists(&aumid, CATEGORY_MAX) } else { Vec::new() };
    if let Some(base) = &app_data {
        let auto_dir = base.join(r"Microsoft\Windows\Recent\AutomaticDestinations");
        for hash in &hashes {
            auto_items
                .extend(read_automatic_file(&auto_dir.join(format!("{hash}.automaticDestinations-ms")), CATEGORY_MAX));
        }
    }

    let mut combined = deduplicate_jump_list(custom_items, CATEGORY_MAX);
    combined.extend(deduplicate_jump_list(auto_items, CATEGORY_MAX));
    deduplicate_jump_list(combined, max_items)
}

/// Convenience wrapper for reading a jump list solely by `AppUserModelID`.
pub fn read_for_aumid(aumid: &str, max_items: usize) -> Vec<JumpListItem> {
    read_jump_list(&JumpListQuery { aumid: aumid.into(), max_items, ..Default::default() })
}
