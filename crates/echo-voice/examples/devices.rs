//! Lists audio endpoints and prints device change notifications for a few seconds.
//! `cargo run -p echo-voice --example devices [--watch SECONDS]`

#[cfg(windows)]
fn main() {
    use echo_voice::devices::{default_device, list_devices, DeviceKind, DeviceMonitor, Role};
    use std::time::{Duration, Instant};

    for (kind, title) in [(DeviceKind::Capture, "Capture (microphones)"), (DeviceKind::Render, "Render (playback)")] {
        println!("{title}");
        let t = Instant::now();
        match list_devices(kind) {
            Ok(list) => {
                for d in list {
                    let mark = match (d.is_default, d.is_default_communications) {
                        (true, true) => " [default, communications]",
                        (true, false) => " [default]",
                        (false, true) => " [communications]",
                        _ => "",
                    };
                    println!("  {}{mark}\n      {}", d.name, d.id);
                }
            }
            Err(e) => println!("  error: {e}"),
        }
        println!("  ({} ms)", t.elapsed().as_millis());
        for role in [Role::Console, Role::Communications] {
            match default_device(kind, role) {
                Ok(d) => println!("  default {role:?}: {}", d.name),
                Err(e) => println!("  default {role:?}: none ({e})"),
            }
        }
    }

    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--watch") {
        let secs: u64 = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(10);
        println!("watching device changes for {secs} s...");
        let _m = DeviceMonitor::start(|e| println!("  event: {e:?}")).expect("monitor");
        std::thread::sleep(Duration::from_secs(secs));
    }
}

#[cfg(not(windows))]
fn main() {}
