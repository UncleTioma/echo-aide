//! Reading windows: facts, identity (explicit AUMID, package, exe) and display names.

use super::{ensure_com, filetime_ms, from_wide, pcwstr, wide, Process};
use ::windows::core::PWSTR;
use ::windows::Win32::Foundation::{ERROR_SUCCESS, FILETIME, HWND, LPARAM};
use ::windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use ::windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use ::windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use ::windows::Win32::Storage::Packaging::Appx::{GetApplicationUserModelId, GetPackageFamilyName};
use ::windows::Win32::System::Com::CoTaskMemFree;
use ::windows::Win32::System::Threading::{GetProcessTimes, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT};
use ::windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use ::windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
use ::windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, WS_CHILD, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use echo_core::apps::{Identity, Ms, WindowFacts, WindowId, WindowInfo, WindowSource};
use std::collections::HashMap;
use std::ffi::c_void;

pub fn hwnd(id: WindowId) -> HWND {
    HWND(id as usize as *mut c_void)
}

pub fn id_of(h: HWND) -> WindowId {
    h.0 as usize as WindowId
}

pub fn foreground() -> WindowId {
    // SAFETY: no arguments.
    id_of(unsafe { GetForegroundWindow() })
}

unsafe extern "system" fn collect_top(h: HWND, lp: LPARAM) -> ::windows::core::BOOL {
    // SAFETY: lp is the `&mut Vec<WindowId>` passed by `enum_top_level`, alive during the call.
    let v = unsafe { &mut *(lp.0 as *mut Vec<WindowId>) };
    v.push(id_of(h));
    true.into()
}

/// All top-level windows in Z-order (front first).
pub fn enum_top_level() -> Vec<WindowId> {
    let mut v: Vec<WindowId> = Vec::with_capacity(256);
    // SAFETY: the callback only touches the vector behind lp, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect_top), LPARAM(&mut v as *mut Vec<WindowId> as isize)) };
    v
}

pub fn is_minimized(id: WindowId) -> bool {
    // SAFETY: plain query; an invalid handle just returns false.
    unsafe { IsIconic(hwnd(id)) }.as_bool()
}

pub fn title(id: WindowId) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: the slice is valid for the call. For windows of other processes this reads the
    // stored caption and does not send WM_GETTEXT.
    let n = unsafe { GetWindowTextW(hwnd(id), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn class_name(id: WindowId) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: the slice is valid for the call.
    let n = unsafe { GetClassNameW(hwnd(id), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The language picker Win+Space shows for a moment.
pub fn is_language_picker(id: WindowId) -> bool {
    class_name(id) == "Shell_InputSwitchTopLevelWindow"
}

/// Echo's clipboard popup: like the picker it comes over a field and gives the focus back.
pub fn is_clipboard_popup(id: WindowId) -> bool {
    window_pid(id) == std::process::id() && class_name(id) == "Echo.Clipboard"
}

pub fn window_pid(id: WindowId) -> u32 {
    let mut pid = 0u32;
    // SAFETY: pid outlives the call.
    unsafe { GetWindowThreadProcessId(hwnd(id), Some(&mut pid)) };
    pid
}

pub(crate) fn is_cloaked(id: WindowId) -> bool {
    let mut v = 0u32;
    // SAFETY: the buffer is a u32 and its size is passed.
    let r = unsafe { DwmGetWindowAttribute(hwnd(id), DWMWA_CLOAKED, &mut v as *mut u32 as *mut c_void, 4) };
    r.is_ok() && v != 0
}

/// Facts for the taskbar rule; `None` for a child window. A hidden window answers cheaply with
/// `visible: false` (many hidden windows rename themselves).
pub fn facts(id: WindowId) -> Option<WindowFacts> {
    let h = hwnd(id);
    // SAFETY: plain queries on a handle that may have died; they then return 0/false.
    let style = unsafe { GetWindowLongPtrW(h, GWL_STYLE) } as u32;
    if style & WS_CHILD.0 != 0 {
        return None;
    }
    // SAFETY: as above.
    if !unsafe { IsWindowVisible(h) }.as_bool() {
        return Some(WindowFacts::default());
    }
    // SAFETY: as above.
    let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32;
    // SAFETY: as above; an error means "no owner".
    let owned = unsafe { GetWindow(h, GW_OWNER) }.map(|o| !o.0.is_null()).unwrap_or(false);
    Some(WindowFacts {
        visible: true,
        owned,
        tool_window: ex & WS_EX_TOOLWINDOW.0 != 0,
        app_window: ex & WS_EX_APPWINDOW.0 != 0,
        no_activate: ex & WS_EX_NOACTIVATE.0 != 0,
        cloaked: is_cloaked(id),
        title: title(id),
        class: class_name(id),
    })
}

/// Full path of a process image; `None` when it cannot be opened (protected process).
pub fn process_image_path(pid: u32) -> Option<String> {
    let p = Process::open(pid)?;
    image_path_of(&p)
}

fn image_path_of(p: &Process) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    loop {
        let mut len = buf.len() as u32;
        // SAFETY: buf and len are valid for the call; len is the capacity in chars.
        let r = unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len) };
        match r {
            Ok(()) => return Some(String::from_utf16_lossy(&buf[..len as usize])),
            Err(_) if buf.len() < 32 * 1024 => buf.resize(buf.len() * 2, 0),
            Err(_) => return None,
        }
    }
}

/// Process start time in FILETIME milliseconds (0 unknown).
fn process_start_ms(p: &Process) -> Ms {
    let (mut c, mut e, mut k, mut u) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: all four out-pointers are valid.
    if unsafe { GetProcessTimes(p.0, &mut c, &mut e, &mut k, &mut u) }.is_ok() {
        filetime_ms(c.dwLowDateTime, c.dwHighDateTime)
    } else {
        0
    }
}

/// When the process started, on the scale of `now_ms`; 0 when unknown.
pub(crate) fn started_ms(pid: u32) -> Ms {
    Process::open(pid).map_or(0, |p| process_start_ms(&p))
}

/// `(AppUserModelID, package family)` of a packaged process; empty strings for a plain one.
fn package_ids(p: &Process) -> (String, String) {
    let mut buf = [0u16; 160];
    let mut len = buf.len() as u32;
    // SAFETY: buffer and length are valid; non-packaged processes return an error code.
    let aumid = if unsafe { GetApplicationUserModelId(p.0, &mut len, Some(PWSTR(buf.as_mut_ptr()))) } == ERROR_SUCCESS {
        from_wide(&buf)
    } else {
        String::new()
    };
    let mut fam = [0u16; 80];
    let mut len = fam.len() as u32;
    // SAFETY: as above.
    let family = if unsafe { GetPackageFamilyName(p.0, &mut len, Some(PWSTR(fam.as_mut_ptr()))) } == ERROR_SUCCESS {
        from_wide(&fam)
    } else {
        String::new()
    };
    (aumid, family)
}

/// The AUMID an app set on its window (`System.AppUserModel.ID`). COM must be initialised.
pub fn explicit_aumid(id: WindowId) -> String {
    ensure_com();
    // SAFETY: COM calls on interfaces we own; the string is freed with CoTaskMemFree.
    unsafe {
        let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(hwnd(id)) else { return String::new() };
        let Ok(v) = store.GetValue(&PKEY_AppUserModel_ID) else { return String::new() };
        match ::windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&v) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const c_void));
                s
            }
            Err(_) => String::new(),
        }
    }
}

unsafe extern "system" fn find_core_window(h: HWND, lp: LPARAM) -> ::windows::core::BOOL {
    // SAFETY: lp points at the `(frame pid, found pid)` pair of `core_window_pid`.
    let st = unsafe { &mut *(lp.0 as *mut (u32, u32)) };
    if class_name(id_of(h)) == "Windows.UI.Core.CoreWindow" {
        let pid = window_pid(id_of(h));
        if pid != st.0 {
            st.1 = pid;
            return false.into();
        }
    }
    true.into()
}

/// A UWP app's window is an `ApplicationFrameWindow` owned by ApplicationFrameHost; the app
/// itself lives in the process of its `CoreWindow` child.
fn core_window_pid(frame: WindowId, frame_pid: u32) -> Option<u32> {
    let mut st = (frame_pid, 0u32);
    // SAFETY: the callback only touches `st`, which outlives the call.
    let _ = unsafe {
        EnumChildWindows(Some(hwnd(frame)), Some(find_core_window), LPARAM(&mut st as *mut (u32, u32) as isize))
    };
    (st.1 != 0).then_some(st.1)
}

/// Who a window is: explicit AUMID, else package AUMID, plus exe, family; and the start time of
/// the program (0 unknown) and its process id.
pub fn identify(id: WindowId) -> (Identity, Ms, u32) {
    let pid = window_pid(id);
    let mut app_pid = pid;
    if class_name(id) == "ApplicationFrameWindow" {
        if let Some(p) = core_window_pid(id, pid) {
            app_pid = p;
        }
    }
    let mut ident = Identity { aumid: explicit_aumid(id), ..Default::default() };
    let mut started = 0;
    if let Some(p) = Process::open(app_pid) {
        ident.exe_path = image_path_of(&p).unwrap_or_default();
        started = process_start_ms(&p);
        // A packaged desktop app (Spotify from the Store) has plain windows without an explicit
        // AUMID, while its pin is known only by the package AUMID.
        let (aumid, family) = package_ids(&p);
        if ident.aumid.is_empty() {
            ident.aumid = aumid;
        }
        ident.package_family = family;
    }
    (ident, started, app_pid)
}

/// Display name of a packaged app as the Start menu shows it (not an icon request).
pub fn aumid_display_name(aumid: &str) -> String {
    ensure_com();
    let path = wide(&format!("shell:AppsFolder\\{aumid}"));
    // SAFETY: COM calls on interfaces we own; the returned string is freed.
    unsafe {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(pcwstr(&path), None) else {
            return String::new();
        };
        match item.GetDisplayName(SIGDN_NORMALDISPLAY) {
            Ok(p) => {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const c_void));
                s
            }
            Err(_) => String::new(),
        }
    }
}

/// `FileDescription` of an executable ("" when it has none).
pub fn file_description(exe: &str) -> String {
    let path = wide(exe);
    // SAFETY: standard version-info calls; every pointer is into buffers alive for the call.
    unsafe {
        let size = GetFileVersionInfoSizeW(pcwstr(&path), None);
        if size == 0 {
            return String::new();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(pcwstr(&path), None, size, data.as_mut_ptr() as *mut c_void).is_err() {
            return String::new();
        }
        let query = |sub: &str| -> Option<(*const c_void, u32)> {
            let s = wide(sub);
            let mut p: *mut c_void = std::ptr::null_mut();
            let mut n = 0u32;
            (VerQueryValueW(data.as_ptr() as *const c_void, pcwstr(&s), &mut p, &mut n).as_bool()
                && n > 0
                && !p.is_null())
            .then_some((p as *const c_void, n))
        };
        let mut langs: Vec<String> = Vec::new();
        if let Some((p, n)) = query("\\VarFileInfo\\Translation") {
            for i in 0..(n as usize / 4) {
                let w = std::slice::from_raw_parts((p as *const u16).add(i * 2), 2);
                langs.push(format!("{:04x}{:04x}", w[0], w[1]));
            }
        }
        langs.extend(["040904b0".into(), "040904e4".into(), "04090000".into()]);
        for l in langs {
            if let Some((p, n)) = query(&format!("\\StringFileInfo\\{l}\\FileDescription")) {
                let s = std::slice::from_raw_parts(p as *const u16, n as usize);
                let d = from_wide(s).trim().to_string();
                if !d.is_empty() {
                    return d;
                }
            }
        }
        String::new()
    }
}

/// A human name for a program: Start-menu name of a packaged app, else the exe's description.
pub fn display_name(ident: &Identity) -> String {
    let mut name = String::new();
    if !ident.aumid.is_empty() {
        name = aumid_display_name(&ident.aumid);
    }
    if name.is_empty() && !ident.exe_path.is_empty() {
        name = file_description(&ident.exe_path);
    }
    name
}

/// The OS side of the tracker. Use on one thread (it initialises COM there).
pub struct WinSource {
    self_pid: u32,
    self_exe: String,
    names: HashMap<String, String>,
}

impl WinSource {
    pub fn new() -> WinSource {
        ensure_com();
        let self_pid = std::process::id();
        let self_exe = std::env::current_exe().ok().map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
        WinSource { self_pid, self_exe, names: HashMap::new() }
    }
}

impl Default for WinSource {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowSource for WinSource {
    fn facts(&mut self, id: WindowId) -> Option<WindowFacts> {
        facts(id)
    }
    fn minimized(&mut self, id: WindowId) -> bool {
        is_minimized(id)
    }
    fn title(&mut self, id: WindowId) -> String {
        title(id)
    }
    fn keeps_foreground(&mut self, id: WindowId) -> bool {
        window_pid(id) == self.self_pid || class_name(id) == "Shell_InputSwitchTopLevelWindow"
    }
    fn describe(&mut self, id: WindowId) -> WindowInfo {
        let (identity, launched, _) = identify(id);
        let key = identity.key();
        let app_name = if key.is_empty() {
            String::new()
        } else {
            self.names.entry(key).or_insert_with(|| display_name(&identity)).clone()
        };
        let is_echo = window_pid(id) == self.self_pid
            || (!self.self_exe.is_empty() && identity.exe_path.to_lowercase() == self.self_exe);
        WindowInfo { identity, app_name, is_echo, launched }
    }
}
