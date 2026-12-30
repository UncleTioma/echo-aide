//! The icon of a bar app button: an ordered fallback over everything known about the app.
//! Only successes are cached, so an app without an icon is tried again on the next change.

use super::{bitmap, IconBitmap, IconService, IconSource};
use crate::windows::info;
use echo_core::apps::AppGroup;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a found icon is handed out without looking at its files again. The bar asks on
/// every window switch, and a lookup reads shortcuts and package manifests.
const FRESH: Duration = Duration::from_secs(10 * 60);
/// More apps than this and the memory of lookups starts over.
const MEMO_CAP: usize = 128;

#[derive(Debug, PartialEq, Eq)]
enum Candidate {
    Source(IconSource),
    /// The icon the app's own window shows.
    Window,
}

/// Where to look, best first. Most AUMIDs (`Chrome`, `Microsoft.VisualStudioCode`) name no
/// package, so they are only one hint among the shortcut, the exe and the window.
fn candidates(aumid: &str, exe: &str, target: &str) -> Vec<Candidate> {
    let mut out = Vec::new();
    // `Family!AppId`: the package logo.
    if aumid.split_once('!').is_some_and(|(family, _)| family.contains('_')) {
        out.push(Candidate::Source(IconSource::Aumid(aumid.to_string())));
    }
    if !target.is_empty() {
        out.push(Candidate::Source(IconSource::from_target(target)));
    }
    // A browser web app: the exe is the browser's, the window has the web app's icon.
    let web_app = aumid.contains("_crx_");
    if web_app {
        out.push(Candidate::Window);
    }
    // The UWP frame host's own icon says nothing about the app.
    let base = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    if !exe.is_empty() && !base.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        out.push(Candidate::Source(IconSource::from_target(exe)));
    }
    if !web_app {
        out.push(Candidate::Window);
    }
    out.dedup();
    out
}

pub struct AppIcons {
    service: IconService,
    /// Window icons by group key; asking a window can block for a moment.
    from_windows: HashMap<String, Arc<IconBitmap>>,
    warned: HashSet<String>,
    /// What the last lookup found, by what it was asked.
    found: HashMap<Asked, (Instant, Arc<IconBitmap>)>,
    fresh: Duration,
}

#[derive(PartialEq, Eq, Hash)]
struct Asked {
    group: String,
    aumid: String,
    exe: String,
    target: String,
    px: u32,
    dark: bool,
}

impl AppIcons {
    pub fn new(service: IconService) -> AppIcons {
        AppIcons {
            service,
            from_windows: HashMap::new(),
            warned: HashSet::new(),
            found: HashMap::new(),
            fresh: FRESH,
        }
    }

    /// Call from a worker thread.
    pub fn get(&mut self, g: &AppGroup, px: u32, dark: bool) -> Option<Arc<IconBitmap>> {
        let asked = Asked {
            group: g.key.clone(),
            aumid: g.identity.aumid.clone(),
            exe: g.identity.exe_path.clone(),
            target: g.launch_target.clone(),
            px,
            dark,
        };
        if let Some((at, icon)) = self.found.get(&asked) {
            if at.elapsed() < self.fresh {
                return Some(icon.clone());
            }
        }
        let icon = self.find(g, px, dark)?;
        if self.found.len() >= MEMO_CAP {
            self.found.clear();
        }
        self.found.insert(asked, (Instant::now(), icon.clone()));
        Some(icon)
    }

    fn find(&mut self, g: &AppGroup, px: u32, dark: bool) -> Option<Arc<IconBitmap>> {
        for c in candidates(&g.identity.aumid, &g.identity.exe_path, &g.launch_target) {
            let found = match c {
                Candidate::Source(s) => self.service.get(&s, px, dark),
                Candidate::Window => self.window_icon(g),
            };
            if found.is_some() {
                return found;
            }
        }
        if self.warned.insert(g.key.clone()) {
            crate::warn!(
                "no icon for app \"{}\" (aumid: {}, exe known: {}, shortcut: {}, windows: {})",
                g.name,
                if g.identity.aumid.is_empty() { "-" } else { &g.identity.aumid },
                !g.identity.exe_path.is_empty(),
                !g.launch_target.is_empty(),
                g.windows.len()
            );
        }
        None
    }

    fn window_icon(&mut self, g: &AppGroup) -> Option<Arc<IconBitmap>> {
        if let Some(b) = self.from_windows.get(&g.key) {
            return Some(b.clone());
        }
        let b = Arc::new(g.windows.iter().find_map(|w| bitmap::window_icon(info::hwnd(w.id)))?);
        self.from_windows.insert(g.key.clone(), b.clone());
        Some(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(p: &str) -> Candidate {
        Candidate::Source(IconSource::from_target(p))
    }

    #[test]
    fn plain_aumid_uses_shortcut_exe_and_window() {
        assert_eq!(
            candidates("Chrome", r"C:\c\chrome.exe", r"C:\p\Chrome.lnk"),
            [file(r"C:\p\Chrome.lnk"), file(r"C:\c\chrome.exe"), Candidate::Window]
        );
    }

    #[test]
    fn packaged_aumid_comes_first_and_frame_host_is_ignored() {
        assert_eq!(
            candidates("A_b!App", r"C:\Windows\System32\ApplicationFrameHost.exe", ""),
            [Candidate::Source(IconSource::Aumid("A_b!App".into())), Candidate::Window]
        );
    }

    #[test]
    fn web_app_window_beats_the_browser_exe() {
        assert_eq!(
            candidates("Chrome._crx_abc", r"C:\c\chrome.exe", ""),
            [Candidate::Window, file(r"C:\c\chrome.exe")]
        );
    }

    /// The cost of one window switch: every button's icon asked again.
    #[test]
    #[ignore = "measurement; reads the common Start menu shortcuts"]
    fn icon_lookup_bench() {
        let dir = std::env::temp_dir().join(format!("echo-app-icon-bench-{}", std::process::id()));
        let start = std::path::Path::new(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs");
        let links = std::fs::read_dir(start).unwrap().flatten().map(|e| e.path());
        let groups: Vec<_> = links
            .filter(|p| p.extension().is_some_and(|x| x == "lnk"))
            .take(15)
            .map(|p| AppGroup { key: p.to_string_lossy().into(), launch_target: p.to_string_lossy().into(), ..Default::default() })
            .collect();
        let mut icons = AppIcons::new(IconService::new(&dir, 2 * 1024 * 1024));
        for g in &groups {
            icons.get(g, 48, true);
        }
        for (name, fresh) in [("looked up", Duration::ZERO), ("remembered", FRESH)] {
            icons.fresh = fresh;
            let began = Instant::now();
            for _ in 0..20 {
                for g in &groups {
                    icons.get(g, 48, true);
                }
            }
            println!("{} buttons, {name}: {:.3} ms per switch", groups.len(), began.elapsed().as_secs_f64() * 50.0);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_found_icon_is_not_looked_up_again_until_it_is_old() {
        let dir = std::env::temp_dir().join(format!("echo-app-icon-memo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("app.exe");
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        std::fs::copy(std::path::Path::new(&windir).join("explorer.exe"), &exe).unwrap();
        let group = AppGroup {
            key: "app".into(),
            identity: echo_core::apps::Identity { exe_path: exe.to_string_lossy().into(), ..Default::default() },
            ..Default::default()
        };
        let mut icons = AppIcons::new(IconService::new(&dir, 1024 * 1024));
        let first = icons.get(&group, 48, true).expect("explorer has an icon");
        // With the file gone only a remembered answer can still be given.
        std::fs::remove_file(&exe).unwrap();
        assert!(Arc::ptr_eq(&first, &icons.get(&group, 48, true).unwrap()));
        icons.fresh = Duration::ZERO;
        assert!(icons.get(&group, 48, true).is_none(), "looked up again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nothing_known_still_asks_the_window() {
        assert_eq!(candidates("", "", ""), [Candidate::Window]);
    }
}
