//! Pure calculations only. Win32 sampling belongs in echo-platform.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    pub incoming: u32,
    pub outgoing: u32,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct NetworkRates {
    pub download_bps: f64,
    pub upload_bps: f64,
}
pub fn network_rates(
    old: &BTreeMap<u32, Counters>,
    current: &BTreeMap<u32, Counters>,
    seconds: f64,
) -> Option<NetworkRates> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    let mut result = NetworkRates { download_bps: 0.0, upload_bps: 0.0 };
    for (id, row) in current {
        if let Some(prev) = old.get(id) {
            if row.incoming >= prev.incoming {
                result.download_bps += f64::from(row.incoming - prev.incoming) / seconds;
            }
            if row.outgoing >= prev.outgoing {
                result.upload_bps += f64::from(row.outgoing - prev.outgoing) / seconds;
            }
        }
    }
    Some(result)
}
pub fn percent(value: f64, total: f64) -> f64 {
    if !value.is_finite() || !total.is_finite() || total <= 0.0 {
        0.0
    } else {
        (value / total * 100.0).clamp(0.0, 100.0)
    }
}
pub fn ring_fraction(pct: f64) -> f64 {
    percent(pct, 100.0) / 100.0
}
pub fn bars(pct: f64, count: usize) -> usize {
    (ring_fraction(pct) * count as f64).round() as usize
}
pub fn cpu_percent(previous: (u64, u64, u64), current: (u64, u64, u64), last: f64) -> f64 {
    let (Some(idle), Some(kernel), Some(user)) =
        (current.0.checked_sub(previous.0), current.1.checked_sub(previous.1), current.2.checked_sub(previous.2))
    else {
        return percent(last, 100.0);
    };
    let total = kernel as f64 + user as f64;
    if total == 0.0 {
        return percent(last, 100.0);
    }
    percent(total - idle as f64, total)
}
pub fn format_percent(pct: f64) -> String {
    format!("{:.0}%", percent(pct, 100.0))
}
pub fn format_rate(bps: f64) -> String {
    let bps = if bps.is_finite() { bps.max(0.0) } else { 0.0 };
    if bps >= 1048576.0 {
        format!("{:.1} MB/s", bps / 1048576.0)
    } else if bps >= 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{bps:.0} B/s")
    }
}
/// ICMP_ECHO_REPLY fixed prefix: address, status, round-trip milliseconds.
pub fn parse_icmp_reply(bytes: &[u8]) -> Option<f64> {
    let status = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
    if status != 0 {
        return None;
    }
    Some(f64::from(u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?)))
}
pub fn parse_ping(text: &str) -> Option<f64> {
    for marker in ["time=", "time<", "час=", "час<", "время=", "время<"] {
        if let Some(rest) = text.split_once(marker).map(|(_, r)| r) {
            let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
            let n = number.replace(',', ".").parse::<f64>().ok()?;
            if n.is_finite() && n >= 0.0 {
                return Some(n);
            }
        }
    }
    None
}
#[derive(Debug, Clone, PartialEq)]
pub struct GpuStats {
    pub name: String,
    pub utilization: f64,
    pub memory_used_mb: f64,
    pub memory_total_mb: f64,
    pub temperature_c: f64,
}
pub fn parse_gpu_csv(text: &str) -> Option<GpuStats> {
    let parts: Vec<_> = text.lines().next()?.split(',').map(str::trim).collect();
    if parts.len() < 5 {
        return None;
    }
    let utilization = parts[1].parse::<f64>().ok()?;
    if !utilization.is_finite() || !(0.0..=100.0).contains(&utilization) {
        return None;
    }
    let number = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(0.0);
    Some(GpuStats {
        name: parts[0].into(),
        utilization,
        memory_used_mb: number(parts[2]),
        memory_total_mb: number(parts[3]),
        temperature_c: number(parts[4]),
    })
}
