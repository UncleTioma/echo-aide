//! Brightness (internal panel and DDC/CI), HDR, projection and the power mode slider.
use echo_core::quick::{ddc_percent, ddc_value, nearest_level, Display, PowerMode, Projection};
use windows::core::{w, BOOL, GUID};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;

const QUERY_LEVELS: u32 = 0x0023_0494;
const QUERY_LEVEL: u32 = 0x0023_0498;
const SET_LEVEL: u32 = 0x0023_049C;

/// Runs `f` with the internal panel's driver open; `None` on desktops.
fn with_panel<T>(f: impl FnOnce(HANDLE) -> Option<T>) -> Option<T> {
    // SAFETY: opening a device by its static name; closed below.
    let handle = unsafe {
        CreateFileW(
            w!("\\\\.\\LCD"),
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .ok()?;
    let out = f(handle);
    // SAFETY: closing the handle opened above.
    let _ = unsafe { CloseHandle(handle) };
    out
}

fn ioctl(handle: HANDLE, code: u32, input: &[u8], output: &mut [u8]) -> Option<usize> {
    let mut read = 0;
    // SAFETY: buffers are passed with their own lengths.
    unsafe {
        DeviceIoControl(
            handle,
            code,
            (!input.is_empty()).then_some(input.as_ptr().cast()),
            input.len() as u32,
            (!output.is_empty()).then_some(output.as_mut_ptr().cast()),
            output.len() as u32,
            Some(&mut read),
            None,
        )
    }
    .ok()?;
    Some(read as usize)
}

/// Supported levels and the current one, in percent.
fn panel_levels(handle: HANDLE) -> Option<(Vec<u8>, u8)> {
    let mut levels = [0u8; 256];
    let count = ioctl(handle, QUERY_LEVELS, &[], &mut levels)?;
    // DISPLAY_BRIGHTNESS: policy, AC level, DC level.
    let mut current = [0u8; 3];
    ioctl(handle, QUERY_LEVEL, &[], &mut current)?;
    let level = if current[0] == 2 { current[2] } else { current[1] };
    (count > 0).then(|| (levels[..count].to_vec(), level))
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the vector `monitors` passes for the duration of the enumeration.
    unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(monitor) };
    true.into()
}

/// Calls `f` for every physical monitor with its number in enumeration order and the screen it is
/// the only one of.
fn monitors(mut f: impl FnMut(usize, &PHYSICAL_MONITOR, Option<HMONITOR>)) {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only runs during this call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM((&raw mut handles) as isize)) };
    let mut index = 0;
    for monitor in handles {
        let mut count = 0;
        // SAFETY: the array has the size Windows asked for and is destroyed after use.
        unsafe {
            if GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).is_err() || count == 0 {
                continue;
            }
            let mut physical = vec![PHYSICAL_MONITOR::default(); count as usize];
            if GetPhysicalMonitorsFromHMONITOR(monitor, &mut physical).is_err() {
                continue;
            }
            for p in &physical {
                f(index, p, (count == 1).then_some(monitor));
                index += 1;
            }
            let _ = DestroyPhysicalMonitors(&physical);
        }
    }
}

fn ddc_range(handle: HANDLE) -> Option<(u32, u32, u32)> {
    let (mut min, mut current, mut max) = (0, 0, 0);
    // SAFETY: three out parameters.
    let ok = unsafe { GetMonitorBrightness(handle, &mut min, &mut current, &mut max) };
    (ok != 0 && max > min).then_some((min, current, max))
}

fn text(wide: &[u16]) -> String {
    let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len]).trim().to_owned()
}

/// The name Windows' settings show, as the monitor itself tells it. `None` where several show the
/// same picture: which of them is meant is not known.
fn friendly_name(monitor: HMONITOR, paths: &[DISPLAYCONFIG_PATH_INFO]) -> Option<String> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `cbSize` tells Windows that the longer struct is there.
    if !unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast()) }.as_bool() {
        return None;
    }
    let mut of_screen = paths.iter().filter(|path| {
        let header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        };
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header, ..Default::default() };
        // SAFETY: the header states the full size of the struct it starts.
        unsafe { DisplayConfigGetDeviceInfo(&mut source.header) == 0 && source.viewGdiDeviceName == info.szDevice }
    });
    let path = of_screen.next().filter(|_| of_screen.next().is_none())?;
    let size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>();
    let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: header(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size, path),
        ..Default::default()
    };
    // SAFETY: as above.
    let known = unsafe { DisplayConfigGetDeviceInfo(&mut target.header) } == 0;
    Some(text(&target.monitorFriendlyDeviceName)).filter(|name| known && !name.is_empty())
}

pub fn brightness() -> Vec<Display> {
    let mut out = Vec::new();
    if let Some((_, level)) = with_panel(panel_levels) {
        out.push(Display { id: "lcd".into(), name: String::new(), level });
    }
    let paths = paths(QDC_ONLY_ACTIVE_PATHS).map_or_else(Vec::new, |(paths, _)| paths);
    monitors(|index, monitor, screen| {
        if let Some((min, current, max)) = ddc_range(monitor.hPhysicalMonitor) {
            // The struct is packed: copy the name out before reading it. It is the driver's,
            // often the same for all.
            let name = monitor.szPhysicalMonitorDescription;
            out.push(Display {
                id: format!("ddc:{index}"),
                name: screen.and_then(|s| friendly_name(s, &paths)).unwrap_or_else(|| text(&name)),
                level: ddc_percent(min, current, max),
            });
        }
    });
    out
}

pub fn set_brightness(id: &str, percent: u8) -> Option<()> {
    if id == "lcd" {
        return with_panel(|handle| {
            let (levels, _) = panel_levels(handle)?;
            let level = nearest_level(percent, &levels)?;
            // Policy 3: both on mains and on battery.
            ioctl(handle, SET_LEVEL, &[3, level, level], &mut []).map(|_| ())
        });
    }
    let wanted: usize = id.strip_prefix("ddc:")?.parse().ok()?;
    let mut done = None;
    monitors(|index, monitor, _| {
        if index == wanted {
            let handle = monitor.hPhysicalMonitor;
            if let Some((min, _, max)) = ddc_range(handle) {
                // SAFETY: a live physical monitor handle.
                if unsafe { SetMonitorBrightness(handle, ddc_value(min, max, percent)) } != 0 {
                    done = Some(());
                }
            }
        }
    });
    done
}

/// Active paths and the current topology.
fn paths(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> Option<(Vec<DISPLAYCONFIG_PATH_INFO>, DISPLAYCONFIG_TOPOLOGY_ID)> {
    let (mut path_count, mut mode_count) = (0, 0);
    // SAFETY: arrays are sized by the first call; the topology id is only passed for the database query.
    unsafe {
        GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count).ok().ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let mut topology = DISPLAYCONFIG_TOPOLOGY_ID::default();
        let wants_topology = (flags == QDC_DATABASE_CURRENT).then_some(&raw mut topology);
        QueryDisplayConfig(
            flags,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            wants_topology,
        )
        .ok()
        .ok()?;
        paths.truncate(path_count as usize);
        Some((paths, topology))
    }
}

pub fn projection() -> Option<Projection> {
    let (_, topology) = paths(QDC_DATABASE_CURRENT)?;
    match topology {
        DISPLAYCONFIG_TOPOLOGY_INTERNAL => Some(Projection::Internal),
        DISPLAYCONFIG_TOPOLOGY_CLONE => Some(Projection::Clone),
        DISPLAYCONFIG_TOPOLOGY_EXTEND => Some(Projection::Extend),
        DISPLAYCONFIG_TOPOLOGY_EXTERNAL => Some(Projection::External),
        _ => None,
    }
}

pub fn project(mode: Projection) -> Option<()> {
    let topology = match mode {
        Projection::Internal => SDC_TOPOLOGY_INTERNAL,
        Projection::Clone => SDC_TOPOLOGY_CLONE,
        Projection::Extend => SDC_TOPOLOGY_EXTEND,
        Projection::External => SDC_TOPOLOGY_EXTERNAL,
    };
    // SAFETY: a topology switch takes no arrays.
    (unsafe { SetDisplayConfig(None, None, SDC_APPLY | topology) } == 0).then_some(())
}

fn header(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    size: usize,
    path: &DISPLAYCONFIG_PATH_INFO,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size as u32,
        adapterId: path.targetInfo.adapterId,
        id: path.targetInfo.id,
    }
}

/// `(path, enabled)` of every screen that can do HDR.
fn hdr_targets() -> Vec<(DISPLAYCONFIG_PATH_INFO, bool)> {
    let Some((paths, _)) = paths(QDC_ONLY_ACTIVE_PATHS) else { return Vec::new() };
    paths
        .into_iter()
        .filter_map(|path| {
            let size = std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>();
            let mut info = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
                header: header(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, size, &path),
                ..Default::default()
            };
            // SAFETY: the header states the full size of the struct it starts.
            let code = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
            // SAFETY: the union is a plain bit field.
            let bits = unsafe { info.Anonymous.value };
            // Bit 0: supported, bit 1: enabled.
            (code == 0 && bits & 1 != 0).then_some((path, bits & 2 != 0))
        })
        .collect()
}

pub fn hdr() -> Option<bool> {
    let targets = hdr_targets();
    (!targets.is_empty()).then(|| targets.iter().any(|t| t.1))
}

pub fn set_hdr(on: bool) -> Option<()> {
    let targets = hdr_targets();
    if targets.is_empty() {
        return None;
    }
    for (path, _) in targets {
        let size = std::mem::size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>();
        let mut state = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE {
            header: header(DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE, size, &path),
            ..Default::default()
        };
        state.Anonymous.value = u32::from(on);
        // SAFETY: as above.
        if unsafe { DisplayConfigSetDeviceInfo(&state.header) } != 0 {
            return None;
        }
    }
    Some(())
}

// The overlay ("power mode") calls are exported by powrprof but missing from the metadata.
windows::core::link!("powrprof.dll" "system" fn PowerGetEffectiveOverlayScheme(scheme: *mut GUID) -> u32);
windows::core::link!("powrprof.dll" "system" fn PowerSetActiveOverlayScheme(scheme: GUID) -> u32);

fn overlay(mode: PowerMode) -> GUID {
    match mode {
        PowerMode::Efficiency => GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a),
        PowerMode::Balanced => GUID::zeroed(),
        PowerMode::Performance => GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238),
    }
}

pub fn power_mode() -> Option<PowerMode> {
    let mut scheme = GUID::zeroed();
    // SAFETY: one GUID out parameter.
    if unsafe { PowerGetEffectiveOverlayScheme(&mut scheme) } != 0 {
        return None;
    }
    PowerMode::ALL.into_iter().find(|&m| overlay(m) == scheme)
}

pub fn set_power_mode(mode: PowerMode) -> Option<()> {
    // SAFETY: the GUID is passed by value.
    (unsafe { PowerSetActiveOverlayScheme(overlay(mode)) } == 0).then_some(())
}
