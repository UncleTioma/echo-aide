//! A one-off CPU, memory and disk sample. Blocks for the CPU interval: call it on a worker.

use std::{thread, time::Duration};
use windows::core::PCWSTR;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

const DRIVE_FIXED: u32 = 3;
const GB: f64 = 1024.0 * 1024.0 * 1024.0;

#[derive(Clone, Debug, Default)]
pub struct Sample {
    pub cpu: f64,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
    /// Drive, used GB, total GB; fixed drives only.
    pub disks: Vec<(String, f64, f64)>,
}

/// Idle and busy+idle time of all cores since boot.
pub fn times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: three valid out pointers.
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    // Kernel time includes idle time.
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

/// Used and total physical memory in bytes.
pub fn memory() -> Option<(u64, u64)> {
    let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the structure carries its own size.
    unsafe { GlobalMemoryStatusEx(&mut memory) }.ok()?;
    Some((memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys), memory.ullTotalPhys))
}

pub fn sample(interval: Duration) -> Sample {
    let mut out = Sample::default();
    if let Some((idle0, total0)) = times() {
        thread::sleep(interval);
        if let Some((idle1, total1)) = times() {
            let total = total1.saturating_sub(total0);
            if total > 0 {
                out.cpu = 100.0 * (1.0 - idle1.saturating_sub(idle0) as f64 / total as f64).clamp(0.0, 1.0);
            }
        }
    }
    if let Some((used, total)) = memory() {
        out.ram_total_gb = total as f64 / GB;
        out.ram_used_gb = used as f64 / GB;
    }
    out.disks = disks().into_iter().map(|(n, used, total)| (n, used as f64 / GB, total as f64 / GB)).collect();
    out
}

/// Fixed drives: letter, used and total bytes.
pub fn disks() -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    // SAFETY: no arguments; returns a bit per drive letter.
    let mask = unsafe { GetLogicalDrives() };
    for bit in (0..26u8).filter(|b| mask & (1 << b) != 0) {
        let letter = char::from(b'A' + bit);
        let root: Vec<u16> = format!("{letter}:\\\0").encode_utf16().collect();
        let (mut total, mut free) = (0u64, 0u64);
        // SAFETY: `root` is NUL-terminated and outlives both calls; out pointers are valid.
        let ok = unsafe {
            GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED
                && GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, Some(&mut total), Some(&mut free)).is_ok()
        };
        if ok && total > 0 {
            out.push((format!("{letter}:"), total.saturating_sub(free), total));
        }
    }
    out
}

/// One startup baseline; later reads happen only for a visible consumer.
fn meter() -> &'static std::sync::Mutex<CpuMeter> {
    static METER: std::sync::OnceLock<std::sync::Mutex<CpuMeter>> = std::sync::OnceLock::new();
    METER.get_or_init(|| std::sync::Mutex::new(CpuMeter { times: times(), last: 0.0 }))
}
struct CpuMeter {
    times: Option<(u64, u64)>,
    last: f64,
}
pub fn baseline() {
    let _ = meter();
}

/// No sleep: CPU uses cumulative counters and retains its last valid value.
pub fn immediate() -> Sample {
    let cpu = {
        let mut meter = meter().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(now) = times() {
            if let Some(before) = meter.times {
                meter.last = echo_core::hub::cpu_percent(before, now).unwrap_or(meter.last);
            }
            meter.times = Some(now);
        }
        meter.last
    };
    let (used, total) = memory().unwrap_or_default();
    Sample {
        cpu,
        ram_used_gb: used as f64 / GB,
        ram_total_gb: total as f64 / GB,
        disks: disks().into_iter().map(|(n, u, t)| (n, u as f64 / GB, t as f64 / GB)).collect(),
    }
}
