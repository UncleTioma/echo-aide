//! Memory of one screen with its popups, on hidden windows: run on the hidden desktop with
//! `cargo test --release -p echo-app memory_bench -- --ignored --nocapture`.

use echo_gfx::windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use echo_gfx::windows::Win32::System::Threading::GetCurrentProcess;
use echo_gfx::windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};
use echo_gfx::Gfx;
use echo_ui::Theme;

use super::config::BarConfig;
use super::screen::{Context, IslandKind, Screen};
use super::view::{BarData, PanelKind};

pub(super) fn private_mb() -> f64 {
    let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut c = PROCESS_MEMORY_COUNTERS_EX { cb, ..Default::default() };
    // SAFETY: the struct the call fills, with its own size in `cb`.
    unsafe {
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast(), cb);
    }
    c.PrivateUsage as f64 / 1048576.0
}

/// The compositor commits from inside the message loop.
pub(super) fn pump() {
    let mut msg = MSG::default();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        // SAFETY: valid out pointer; this thread's messages only.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            // SAFETY: the message just peeked.
            unsafe { DispatchMessageW(&msg) };
        }
    }
}

fn show(screen: &mut Screen, gfx: &Gfx, theme: &Theme, data: &mut BarData) {
    screen.fit_panel(data);
    screen.arrange();
    let mut cx = Context { gfx, theme, data };
    for kind in [IslandKind::Bar, IslandKind::Panel] {
        screen.paint(&mut cx, kind).expect("paint");
    }
    pump();
}

#[test]
#[ignore = "measurement; needs a desktop of its own"]
fn memory_bench() {
    assert!(std::env::var_os("ECHO_TEST").is_some(), "run on the hidden desktop with ECHO_TEST=1");
    echo_platform::monitors::set_dpi_aware();
    let start = private_mb();
    let gfx = Gfx::new().expect("gfx");
    println!("process {start:.1} MB, devices {:.1} MB", private_mb());
    let monitor = echo_platform::monitors::enumerate().into_iter().find(|m| m.primary).expect("monitor");
    println!("monitor {:?} dpi {}", monitor.rect, monitor.dpi);
    let mut data = super::render::sample_data();
    let theme = Theme::dark();
    let config = BarConfig::new(&data.layout, true, |_| None);
    let mut screen = Screen::new(&gfx, monitor, &config, &theme).expect("screen");
    screen.sync_visibility(Default::default(), None, 0);
    show(&mut screen, &gfx, &theme, &mut data);
    println!("bar shown {:.1} MB", private_mb());
    let kinds = [PanelKind::Calendar, PanelKind::Quick, PanelKind::Volume, PanelKind::SystemLoad, PanelKind::Weather];
    for kind in kinds {
        screen.open_panel(kind);
        show(&mut screen, &gfx, &theme, &mut data);
        let open = private_mb();
        screen.close_panel();
        show(&mut screen, &gfx, &theme, &mut data);
        // What the app does once the closing is on screen.
        assert!(screen.take_released(), "a closed popup frees its picture");
        echo_gfx::release_thread_caches();
        gfx.trim();
        pump();
        println!("{kind:?}: open {open:.1} MB, closed {:.1} MB", private_mb());
    }
    // A window switch hands the bar a new list of buttons: with the same picture ids, and with
    // new ones (which rebuilds every icon layer).
    for fresh in [false, true] {
        let began = std::time::Instant::now();
        for i in 0..30u32 {
            let first = if fresh { 1000 + i * 10 } else { 900 };
            for (n, app) in data.apps.iter_mut().enumerate() {
                let id = echo_ui::ImageId(first + n as u32);
                let old = app.icon.and_then(|old| data.images.remove(&old));
                app.icon = old.map(|image| {
                    let (w, h) = image.size();
                    let image = if fresh { echo_gfx::Image::from_pbgra(w, h, image.pbgra().to_vec()) } else { image };
                    data.images.insert(id, image);
                    id
                });
            }
            let mut cx = Context { gfx: &gfx, theme: &theme, data: &mut data };
            screen.paint(&mut cx, IslandKind::Bar).expect("paint");
        }
        let each = began.elapsed().as_secs_f64() * 1000.0 / 30.0;
        pump();
        println!("30 updates, new picture ids {fresh}: {each:.2} ms each, {:.1} MB", private_mb());
    }
    echo_gfx::release_thread_caches();
    gfx.trim();
    pump();
    println!("after trim {:.1} MB", private_mb());
}
