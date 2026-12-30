//! Counters behind the bar's live widgets: network octets, ping, GPU load, random bytes.

use windows::core::{w, PCWSTR};
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY, MIB_IF_TABLE2,
};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
};

/// Received and sent bytes of all connected hardware adapters since boot.
pub fn net_octets() -> Option<(u64, u64)> {
    let mut table: *mut MIB_IF_TABLE2 = core::ptr::null_mut();
    // SAFETY: the API allocates a counted table; the slice is used only until FreeMibTable.
    unsafe {
        if GetIfTable2(&mut table).0 != 0 || table.is_null() {
            return None;
        }
        let rows = core::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        // Bit 0 marks a hardware interface; filter drivers repeat its counters.
        let sum = rows
            .iter()
            .filter(|r| r.OperStatus.0 == 1 && r.InterfaceAndOperStatusFlags._bitfield & 1 != 0)
            .fold((0u64, 0u64), |a, r| (a.0 + r.InOctets, a.1 + r.OutOctets));
        FreeMibTable(table.cast());
        Some(sum)
    }
}

/// ICMP round trip to 1.1.1.1 in milliseconds; blocks up to a second.
pub fn ping() -> Option<u32> {
    // SAFETY: the handle is closed below.
    let handle = unsafe { IcmpCreateFile() }.ok()?;
    let data = [0u8; 8];
    // Room for one reply, its data and an ICMP error, 8-byte aligned.
    let mut reply = [0u64; 32];
    // SAFETY: both buffers outlive the synchronous call and their sizes are passed.
    let count = unsafe {
        IcmpSendEcho(
            handle,
            u32::from_ne_bytes([1, 1, 1, 1]),
            data.as_ptr().cast(),
            data.len() as u16,
            None,
            reply.as_mut_ptr().cast(),
            size_of_val(&reply) as u32,
            1000,
        )
    };
    // SAFETY: opened above.
    let _ = unsafe { IcmpCloseHandle(handle) };
    // SAFETY: with a nonzero count the buffer starts with a reply structure.
    let echo = (count > 0).then(|| unsafe { &*reply.as_ptr().cast::<ICMP_ECHO_REPLY>() })?;
    (echo.Status == 0).then_some(echo.RoundTripTime)
}

/// The GPU engine counters of Performance Monitor.
pub struct GpuMeter {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

// SAFETY: PDH handles are process-wide and the meter has a single owner.
unsafe impl Send for GpuMeter {}

impl GpuMeter {
    pub fn new() -> Option<Self> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: valid out pointer; the query is closed in Drop.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let mut meter = Self { query, counter: PDH_HCOUNTER::default() };
        let path = w!("\\GPU Engine(*)\\Utilization Percentage");
        // SAFETY: live query and a static path.
        let added = unsafe { PdhAddEnglishCounterW(meter.query, path, 0, &mut meter.counter) };
        // SAFETY: live query. The first collection is the baseline.
        (added == 0 && unsafe { PdhCollectQueryData(meter.query) } == 0).then_some(meter)
    }

    /// Instance name and percent since the previous call.
    pub fn read(&mut self) -> Option<Vec<(String, f64)>> {
        let (mut bytes, mut count) = (0u32, 0u32);
        // SAFETY: live query and counter; the first array call only asks for the size.
        unsafe {
            if PdhCollectQueryData(self.query) != 0
                || PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, None)
                    != PDH_MORE_DATA
            {
                return None;
            }
        }
        // u64 storage keeps the items aligned; names live behind them in the same buffer.
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: the buffer holds `bytes` bytes as requested.
        unsafe {
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, Some(items)) != 0 {
                return None;
            }
            let items = core::slice::from_raw_parts(items, count as usize);
            Some(
                items
                    .iter()
                    .filter(|i| i.FmtValue.CStatus <= 1)
                    .filter_map(|i| Some((i.szName.to_string().ok()?, i.FmtValue.Anonymous.doubleValue)))
                    .collect(),
            )
        }
    }
}

impl Drop for GpuMeter {
    fn drop(&mut self) {
        // SAFETY: opened in `new`; closing frees its counters.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// Bytes from the system's random generator.
pub fn random_bytes<const N: usize>() -> Option<[u8; N]> {
    let mut out = [0u8; N];
    // SAFETY: the system generator needs no algorithm handle; the slice carries its length.
    unsafe { BCryptGenRandom(None, &mut out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().ok()?;
    Some(out)
}
