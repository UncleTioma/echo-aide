//! What the app buttons do: the menu and its jump list, pinning and reordering.

use std::sync::mpsc;

use super::app_buttons::AppMenu;
use echo_core::app_menu::{self, AppMenuAction, JumpListItem, PinTarget};
use echo_core::apps::AppGroup;
use echo_core::settings::{BarLayout, Settings};
use echo_core::{bar_apps, settings_store};
use echo_platform::jumplist::{self, JumpListQuery};
use echo_platform::uiloop::{self, Event};
use echo_platform::warn;
use std::path::Path;

const JUMP_ITEMS: usize = 8;

/// The group with a launch target filled in (running unpinned programs have none).
fn launchable(group: &AppGroup) -> AppGroup {
    let mut g = group.clone();
    if g.launch_target.is_empty() {
        g.launch_target = if g.identity.aumid.is_empty() {
            g.identity.exe_path.clone()
        } else {
            format!("shell:AppsFolder\\{}", g.identity.aumid)
        };
    }
    g
}

/// The menu at once, without the jump list; that one is read on its own thread.
pub fn open_menu(group: &AppGroup, layout: &BarLayout) -> (AppMenu, mpsc::Receiver<Vec<JumpListItem>>) {
    let group = launchable(group);
    let menu = AppMenu { key: group.key.clone(), items: app_menu::build_app_menu_with_settings(&group, &[], layout) };
    let (tx, rx) = mpsc::channel();
    let shortcut = group.launch_target.to_ascii_lowercase().ends_with(".lnk");
    let query = JumpListQuery {
        aumid: group.identity.aumid.clone(),
        exe_path: group.identity.exe_path.clone(),
        shortcut_path: if shortcut { group.launch_target.clone() } else { String::new() },
        max_items: JUMP_ITEMS,
    };
    let read = std::thread::Builder::new().name("echo-jumplist".into()).spawn(move || {
        echo_platform::windows::ensure_com();
        if tx.send(jumplist::read_jump_list(&query)).is_ok() {
            uiloop::post(Event::WorkerReady);
        }
    });
    if let Err(e) = read {
        warn!("jump list: {e}");
    }
    (menu, rx)
}

pub fn fill_menu(menu: &mut AppMenu, group: &AppGroup, jump: &[JumpListItem], layout: &BarLayout) {
    menu.items = app_menu::build_app_menu_with_settings(&launchable(group), jump, layout);
}

/// Saves a change of the layout; returns the settings as they are now on disk.
pub fn save_layout(dir: &Path, change: impl FnOnce(&mut Settings)) -> Option<Settings> {
    settings_store::update(dir, change).map_err(|e| warn!("cannot save the bar layout: {e}")).ok()
}

/// Runs a menu item; a pin change returns the new settings.
pub fn run_item(dir: &Path, group: &AppGroup, action: AppMenuAction) -> Option<Settings> {
    let group = launchable(group);
    match action {
        AppMenuAction::LaunchApp => {
            echo_platform::system_widgets::launch(&group.launch_target);
        }
        AppMenuAction::LaunchJumpItem(item) => {
            jumplist::launch_jump_item(&item);
        }
        AppMenuAction::Pin => {
            return save_layout(dir, |s| {
                app_menu::pin_to_bar(s, &PinTarget::from_group(&group));
            });
        }
        AppMenuAction::Unpin => return save_layout(dir, |s| bar_apps::unpin(s, &group.identity)),
        AppMenuAction::RunAsAdmin { target, args } => {
            jumplist::run_as_admin(&target, Some(&args).filter(|a| !a.is_empty()).map(String::as_str), None);
        }
        AppMenuAction::OpenFileLocation(path) => {
            jumplist::open_file_location(&path);
        }
        AppMenuAction::CloseWindows(ids) => {
            jumplist::close_windows(&ids);
        }
    }
    None
}

/// Moves a pinned button onto another pinned one and saves the order.
pub fn reorder(dir: &Path, groups: &[AppGroup], from: usize, to: usize) -> Option<Settings> {
    let mut keys: Vec<String> =
        groups.iter().take_while(|g| g.pinned).map(|g| bar_apps::order_key(&g.identity)).collect();
    if !bar_apps::move_item(&mut keys, from, to) {
        return None;
    }
    save_layout(dir, |s| bar_apps::set_order(&mut s.bar_layout, keys))
}

/// Unpins a pinned app button from the bar and saves the layout.
pub fn unpin(dir: &Path, group: &AppGroup) -> Option<Settings> {
    save_layout(dir, |s| bar_apps::unpin(s, &group.identity))
}
