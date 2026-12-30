//! Records mic ("Me") and loopback ("Them") for N seconds into `.work/rec-me.wav` / `rec-them.wav`.
//! `cargo run -p echo-voice --profile fast --example rec [SECONDS] [--pause]`
//! Prints levels twice a second, and the process CPU/memory at the end.

#[cfg(windows)]
fn main() {
    use echo_voice::capture::recorder::Channel;
    use echo_voice::capture::session::{Recorder, RecorderOptions, StatusCallback};
    use echo_voice::wav::{read_wav, repair_wav};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().collect();
    let secs: u64 = args.iter().skip(1).find_map(|a| a.parse().ok()).unwrap_or(5);
    let pause_test = args.iter().any(|a| a == "--pause");
    let repair_only = args.iter().any(|a| a == "--repair");
    let dir = std::path::PathBuf::from(".work");
    std::fs::create_dir_all(&dir).expect("mkdir .work");
    let (me, them) = (dir.join("rec-me.wav"), dir.join("rec-them.wav"));
    if repair_only {
        for p in [&me, &them] {
            repair_wav(p).expect("repair");
            let w = read_wav(p).expect("read");
            println!("{}: {:.2} s", p.display(), w.samples.len() as f64 / 16000.0);
        }
        return;
    }

    let t0 = Instant::now();
    let status: StatusCallback =
        Arc::new(move |ch, ev| println!("  [{ch:?}] {ev:?} at {} ms", t0.elapsed().as_millis()));
    let rec = Recorder::start(
        RecorderOptions { me_path: me.clone(), them_path: Some(them.clone()), mic_device: None },
        Some(status),
    )
    .expect("start recorder");
    println!("recording {secs} s");
    let cpu0 = process_cpu();
    let mut peak_mem = 0;
    let mut paused = false;
    let mut resumed = false;
    while t0.elapsed() < Duration::from_secs(secs) {
        std::thread::sleep(Duration::from_millis(500));
        let (m, t) = (rec.level(Channel::Me), rec.level(Channel::Them));
        peak_mem = peak_mem.max(working_set());
        println!(
            "t={:4.1}s me rms {:.3} peak {:.3} | them rms {:.3} peak {:.3}  mem {} MB{}",
            t0.elapsed().as_secs_f32(),
            m.rms,
            m.peak,
            t.rms,
            t.peak,
            working_set() >> 20,
            if paused { " (paused)" } else { "" }
        );
        if pause_test && t0.elapsed() > Duration::from_secs(secs / 3) && !paused && !resumed && rec.pause() {
            paused = true;
        } else if pause_test && paused && t0.elapsed() > Duration::from_secs(2 * secs / 3) && rec.resume() {
            paused = false;
            resumed = true;
        }
    }
    let wall = t0.elapsed();
    println!("devices: me = {}, them = {}", rec.device_name(Channel::Me), rec.device_name(Channel::Them));
    let cpu = process_cpu() - cpu0;
    let summary = rec.stop().expect("stop");
    println!("summary: {summary:?}");
    println!(
        "CPU: {:.2} % of one core over {:.1} s, working set peak {} MB",
        cpu.as_secs_f64() / wall.as_secs_f64() * 100.0,
        wall.as_secs_f64(),
        peak_mem >> 20
    );
    for p in [&me, &them] {
        let w = read_wav(p).expect("read wav");
        let max = w.samples.iter().map(|s| i32::from(*s).abs()).max().unwrap_or(0);
        println!(
            "{}: {} Hz, {} ch, {:.3} s, {} bytes, max amplitude {}",
            p.display(),
            w.sample_rate,
            w.channels,
            w.samples.len() as f64 / f64::from(w.sample_rate),
            std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
            max
        );
    }
}

#[cfg(windows)]
fn process_cpu() -> Duration {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut c, mut e, mut k, mut u) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: out-pointers to locals, current process pseudo-handle.
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
    }
    let t = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) * 100;
    Duration::from_nanos(t(k) + t(u))
}

#[cfg(windows)]
fn working_set() -> usize {
    // PROCESS_MEMORY_COUNTERS via psapi is not enabled; read through the process status call.
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut c =
        PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: out-struct sized correctly, current process pseudo-handle.
    unsafe {
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
    }
    c.WorkingSetSize
}

#[cfg(not(windows))]
fn main() {}
#[cfg(windows)]
use std::time::Duration;
