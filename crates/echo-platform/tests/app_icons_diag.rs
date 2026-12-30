//! Read-only diagnostic: which bar app buttons get no icon, and why. Opens no windows.
//! `cargo test -p echo-platform --test app_icons_diag -- --ignored --nocapture`

use echo_core::apps::Tracker;
use echo_core::bar_apps;
use echo_core::settings::BarLayout;
use echo_platform::icons::{app::AppIcons, lnk, IconService};
use echo_platform::windows::{info, pins};

fn base(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}

#[test]
#[ignore = "reads the live pinned and running apps"]
fn diagnose() {
    let dir = std::env::temp_dir().join(format!("echo-icon-diag-{}", std::process::id()));
    let windows_pins = pins::load(&pins::sources());
    let pins = bar_apps::pins(&windows_pins, &BarLayout::default());
    let mut tracker = Tracker::new(info::WinSource::new());
    tracker.resync(&info::enum_top_level(), true, echo_platform::windows::now_ms());
    let mut icons = AppIcons::new(IconService::new(&dir, 2 * 1024 * 1024));
    let mut failed = 0;
    let groups = tracker.groups(&pins);
    for g in &groups {
        let target = if g.launch_target.is_empty() { &g.identity.exe_path } else { &g.launch_target };
        let ok = icons.get(g, 48, true).is_some();
        failed += usize::from(!ok);
        println!(
            "{} {:<28} windows={} aumid={:?} exe={:?} target={:?}",
            if ok { "ok  " } else { "FAIL" },
            g.name,
            g.windows.len(),
            g.identity.aumid,
            base(&g.identity.exe_path),
            base(&g.launch_target)
        );
        if !ok && target.to_lowercase().ends_with(".lnk") {
            if let Some(l) = lnk::read(std::path::Path::new(target)) {
                println!(
                    "       lnk: target={:?} exists={} icon={:?},{} aumid={:?}",
                    base(&l.target),
                    std::path::Path::new(&l.target).exists(),
                    base(&l.icon_path),
                    l.icon_index,
                    l.aumid
                );
            }
        }
    }
    println!("{failed} of {} without an icon", groups.len());
    let _ = std::fs::remove_dir_all(dir);
}
