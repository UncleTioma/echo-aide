//! Manual probe of the window and icon services.
//!
//! `cargo run -p echo-platform --example windows_probe -- [--seconds N] [--mem]`
//! Prints the taskbar buttons, dumps up to 20 icons to `.work/icons/`, then streams changes.
//! `--mem` measures memory growth of extracting all icons of running apps and Start-menu shortcuts.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    probe::main();
}

#[cfg(windows)]
mod probe {
    use echo_core::apps::{AppGroup, PinnedApp, Tracker, WindowEvent};
    use echo_platform::icons::{bitmap, lnk, wic, IconBitmap, IconService, IconSource, DEFAULT_MEMORY_BYTES};
    use echo_platform::windows::watcher::{Change, Watcher};
    use echo_platform::windows::{info, now_ms, pins};
    use std::path::{Path, PathBuf};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;

    const PX: u32 = 48;
    const MIB: f64 = 1024.0 * 1024.0;

    /// Order of preference: the pin's own target, the packaged logo, the exe, the window.
    fn icon_of(svc: &IconService, g: &AppGroup) -> Option<(Arc<IconBitmap>, &'static str)> {
        if g.pinned && !g.launch_target.is_empty() {
            if let Some(b) = svc.get(&IconSource::from_target(&g.launch_target), PX, true) {
                return Some((b, "pin"));
            }
        }
        if !g.identity.aumid.is_empty() {
            if let Some(b) = svc.get(&IconSource::Aumid(g.identity.aumid.clone()), PX, true) {
                return Some((b, "appx"));
            }
        }
        let exe = &g.identity.exe_path;
        if !exe.is_empty() && !exe.to_lowercase().ends_with("applicationframehost.exe") {
            if let Some(b) = svc.get(&IconSource::from_target(exe), PX, true) {
                return Some((b, "exe"));
            }
        }
        let w = g.windows.first()?;
        bitmap::window_icon(info::hwnd(w.id)).map(|b| (Arc::new(b), "window"))
    }

    fn print_groups(groups: &[AppGroup]) {
        for (i, g) in groups.iter().enumerate() {
            let flags: String = [(g.pinned, 'P'), (g.running, 'R'), (g.active, 'A'), (g.attention, '!')]
                .iter()
                .map(|(on, c)| if *on { *c } else { '-' })
                .collect();
            println!("{i:>2} [{flags}] {}  <{}>", g.name, g.key);
            for w in &g.windows {
                let min = if w.minimized { " (min)" } else { "" };
                println!("        {:#x} {}{min}", w.id, w.title.chars().take(70).collect::<String>());
            }
        }
    }

    /// (working set, private bytes)
    fn memory() -> (usize, usize) {
        let mut c = PROCESS_MEMORY_COUNTERS::default();
        // SAFETY: the struct and its size match.
        let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c, std::mem::size_of_val(&c) as u32) };
        (c.WorkingSetSize, c.PagefileUsage)
    }

    fn start_menu_links(limit: usize) -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                    out.push(p);
                }
            }
        }
        let mut out = Vec::new();
        for var in ["APPDATA", "ProgramData"] {
            if let Some(base) = std::env::var_os(var) {
                walk(&PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs"), &mut out);
            }
        }
        out.truncate(limit);
        out
    }

    fn measure(groups: &[AppGroup], work: &Path) {
        // A fresh directory per run, so that the first pass really is cold.
        let cache = work.join(format!("icon-mem-{}", std::process::id()));
        let links = start_menu_links(200);
        let before = memory();
        for pass in ["cold (no disk cache)", "warm (disk cache)"] {
            let svc = IconService::new(&cache, DEFAULT_MEMORY_BYTES);
            let t = Instant::now();
            let apps = groups.iter().filter(|g| icon_of(&svc, g).is_some()).count();
            let found = links.iter().filter(|l| svc.get(&IconSource::Lnk((*l).clone()), PX, true).is_some()).count();
            let now = memory();
            println!(
                "{pass}: {apps}/{} apps, {found}/{} shortcuts in {:?}; LRU {:.2} MiB; growth private {:+.2} MiB, working set {:+.2} MiB",
                groups.len(),
                links.len(),
                t.elapsed(),
                svc.memory_bytes() as f64 / MIB,
                (now.1 as f64 - before.1 as f64) / MIB,
                (now.0 as f64 - before.0 as f64) / MIB,
            );
        }
        let svc = IconService::new(&cache, DEFAULT_MEMORY_BYTES);
        for l in links.iter().filter(|l| svc.get(&IconSource::Lnk((*l).clone()), PX, true).is_none()) {
            let i = lnk::read(l).unwrap_or_default();
            println!("no icon: {} -> target '{}', icon '{}'", l.display(), i.target, i.icon_path);
        }
    }

    /// Icons on a grey board, 5 per row, each scaled 2x without smoothing so defects stay visible.
    fn sheet(icons: &[Arc<IconBitmap>]) -> IconBitmap {
        const CELL: u32 = 112;
        let (cols, rows) = (5, (icons.len() as u32).div_ceil(5).max(1));
        let mut s = IconBitmap { width: cols * CELL, height: rows * CELL, bgra: Vec::new() };
        s.bgra = [96u8, 96, 96, 255].repeat((s.width * s.height) as usize);
        for (i, b) in icons.iter().enumerate() {
            let (ox, oy) = (i as u32 % cols * CELL, i as u32 / cols * CELL);
            let (w, h) = ((b.width * 2).min(CELL), (b.height * 2).min(CELL));
            for y in 0..h {
                for x in 0..w {
                    let src = ((y / 2 * b.width + x / 2) * 4) as usize;
                    let dst = (((oy + (CELL - h) / 2 + y) * s.width + ox + (CELL - w) / 2 + x) * 4) as usize;
                    let inv = 255 - u32::from(b.bgra[src + 3]);
                    for c in 0..3 {
                        s.bgra[dst + c] = (u32::from(b.bgra[src + c]) + u32::from(s.bgra[dst + c]) * inv / 255) as u8;
                    }
                }
            }
        }
        s
    }

    fn dump(groups: &[AppGroup], pinned: &[PinnedApp], work: &Path) {
        let dir = work.join("icons");
        let _ = std::fs::create_dir_all(&dir);
        let svc = IconService::new(&work.join("icon-probe"), DEFAULT_MEMORY_BYTES);
        let mut icons: Vec<(String, &'static str, Arc<IconBitmap>)> =
            groups.iter().filter_map(|g| icon_of(&svc, g).map(|(b, how)| (g.name.clone(), how, b))).collect();
        for l in start_menu_links(400) {
            if icons.len() >= 20 {
                break;
            }
            let name = l.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some(b) = svc.get(&IconSource::Lnk(l), PX, true) {
                if !icons.iter().any(|i| i.2 == b) {
                    icons.push((name, "lnk", b));
                }
            }
        }
        icons.truncate(20);
        for (i, (name, how, b)) in icons.iter().enumerate() {
            let safe: String = name.chars().filter(|c| c.is_alphanumeric()).take(32).collect();
            let file = dir.join(format!("{i:02}-{safe}.png"));
            match wic::save_png(&file, b) {
                Ok(()) => println!("icon {i:02} {how:<6} {}x{} {name}", b.width, b.height),
                Err(e) => println!("icon {i:02} {name}: {e}"),
            }
        }
        let all: Vec<_> = icons.iter().map(|i| i.2.clone()).collect();
        if let Err(e) = wic::save_png(&dir.join("sheet.png"), &sheet(&all)) {
            println!("sheet: {e}");
        }
        println!("{} icons written to {} ({} pins read)", icons.len(), dir.display(), pinned.len());
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        let seconds: u64 = args
            .iter()
            .position(|a| a == "--seconds")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(20);
        let work = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.work");

        // Hooks first, so nothing that happens during the scan is lost.
        let (tx, rx) = mpsc::channel();
        let watcher = Watcher::start(move |c| {
            let _ = tx.send(c);
        });
        if let Err(e) = &watcher {
            println!("watcher failed: {e}");
        }
        let mut tracker = Tracker::new(info::WinSource::new());
        tracker.handle(WindowEvent::Foreground, info::foreground(), now_ms());
        tracker.resync(&info::enum_top_level(), true, now_ms());
        let pinned = pins::load(&pins::sources());
        let groups = tracker.groups(&pinned);
        print_groups(&groups);
        if args.iter().any(|a| a == "--mem") {
            measure(&groups, &work);
        } else {
            dump(&groups, &pinned, &work);
        }

        println!("--- watching for {seconds} s ---");
        let end = Instant::now() + Duration::from_secs(seconds);
        let mut events = 0u32;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            let Ok(change) = rx.recv_timeout(left) else { break };
            events += 1;
            let changed = match change {
                Change::Window { event, hwnd } => tracker.handle(event, hwnd, now_ms()),
                Change::Flash { hwnd, on } => {
                    let c = tracker.set_flashing(hwnd, on);
                    if c {
                        println!("flash {hwnd:#x} {on}");
                    }
                    c
                }
            };
            if changed {
                println!("--- {change:?}");
                print_groups(&tracker.groups(&pinned));
            }
        }
        println!("{events} messages received");
    }
}
