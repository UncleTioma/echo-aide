//! Windows toast notification listener and per-app banner hiding.
//!
//! Uses `UserNotificationListener` on a worker thread, falling back to `RegNotifyChangeKeyValue`
//! on `HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings` when
//! `NotificationChanged` fails for unpackaged apps. No polling timers. Notification contents are
//! never logged or written to disk.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_core::notifications::{is_own_aumid, BannerBackup, RestoreDecision};
use echo_core::paths::notification_banners_path;
use windows::core::{Result as WinResult, PCWSTR, PWSTR};
use windows::Foundation::{Size, TypedEventHandler};
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_ENUMERATE_SUB_KEYS, KEY_NOTIFY, KEY_READ, KEY_WRITE,
    REG_DWORD, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};

use crate::icons::{extract, wic, IconBitmap};

const NOTIF_SETTINGS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const SHOW_BANNER_VALUE: &str = "ShowBanner";
const MAX_LOGO_BYTES: u64 = 1024 * 1024;
const LOGO_PX: u32 = 48;
const REGWATCH_SETTLE: Duration = Duration::from_millis(120);

#[derive(Clone, Debug)]
pub struct NotificationEvent {
    pub items: Vec<echo_core::notifications::AppNotification>,
    pub logos: HashMap<String, IconBitmap>,
    pub access_denied: bool,
}

enum Request {
    Changed,
    Remove(u32),
    RemoveMany(Vec<u32>),
    Quit,
}

pub struct NotificationWorker {
    tx: Sender<Request>,
    pub rx: Receiver<NotificationEvent>,
    join: Option<JoinHandle<()>>,
}

impl NotificationWorker {
    pub fn start(data_dir: PathBuf, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        if crate::quiet::quiet() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "disabled in quiet mode"));
        }
        let (tx, requests) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let events = tx.clone();
        let join = std::thread::Builder::new().name("echo-notifications".into()).spawn(move || {
            // SAFETY: initializes WinRT MTA on this dedicated worker thread, matching RoUninitialize below.
            let apartment = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
            if let Err(e) = run(&data_dir, &requests, &events, &results, &wake) {
                crate::warn!("notifications worker: {e}");
            }
            if apartment.is_ok() {
                // SAFETY: balances the successful RoInitialize call above on the same thread.
                unsafe { RoUninitialize() };
            }
        })?;
        Ok(Self { tx, rx, join: Some(join) })
    }

    pub fn refresh(&self) {
        let _ = self.tx.send(Request::Changed);
    }

    pub fn remove(&self, id: u32) {
        let _ = self.tx.send(Request::Remove(id));
    }

    pub fn remove_many(&self, ids: Vec<u32>) {
        if !ids.is_empty() {
            let _ = self.tx.send(Request::RemoveMany(ids));
        }
    }
}

impl Drop for NotificationWorker {
    fn drop(&mut self) {
        let _ = self.tx.send(Request::Quit);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub fn launch_app(aumid: &str) {
    let trimmed = aumid.trim();
    if trimmed.is_empty() || crate::quiet::quiet() {
        return;
    }
    let target = format!(r"shell:AppsFolder\{trimmed}");
    if let Err(e) = crate::launcher::open(&target, "", None, false) {
        crate::warn!("notifications: launch app failed: {e}");
    }
}

fn run(
    data_dir: &Path,
    requests: &Receiver<Request>,
    events: &Sender<Request>,
    results: &Sender<NotificationEvent>,
    wake: &dyn Fn(),
) -> WinResult<()> {
    let listener = UserNotificationListener::Current()?;
    let mut access = listener.GetAccessStatus()?;
    if access == UserNotificationListenerAccessStatus::Unspecified {
        if let Ok(req) = listener.RequestAccessAsync() {
            if let Ok(updated) = req.join() {
                access = updated;
            }
        }
    }
    if access != UserNotificationListenerAccessStatus::Allowed {
        let _ = results.send(NotificationEvent { items: Vec::new(), logos: HashMap::new(), access_denied: true });
        wake();
        while let Ok(req) = requests.recv() {
            if matches!(req, Request::Quit) {
                break;
            }
        }
        return Ok(());
    }

    let mut hider = BannerHider::new(data_dir.to_path_buf(), HkcuBannerReg);
    if let Err(e) = hider.hide_existing() {
        crate::warn!("notifications: could not hide initial banners: {e}");
    }

    let changed_tx = events.clone();
    let changed_token = listener.NotificationChanged(&TypedEventHandler::new(move |_, _| {
        let _ = changed_tx.send(Request::Changed);
        Ok(())
    }));

    let _watch: Option<RegWatch> = match &changed_token {
        Ok(_) => None,
        Err(_) => start_reg_watch(events.clone()),
    };

    let mut seen_logos: HashSet<String> = HashSet::new();
    let mut request = Request::Changed;
    loop {
        match request {
            Request::Quit => break,
            Request::Remove(id) => {
                let _ = listener.RemoveNotification(id);
            }
            Request::RemoveMany(ids) => {
                for id in ids {
                    let _ = listener.RemoveNotification(id);
                }
            }
            Request::Changed => {
                let (items, logos) = read_snapshot(&listener, &mut hider, &mut seen_logos);
                if results.send(NotificationEvent { items, logos, access_denied: false }).is_err() {
                    break;
                }
                wake();
            }
        }
        let Ok(next) = requests.recv() else { break };
        request = next;
    }

    if let Ok(token) = changed_token {
        let _ = listener.RemoveNotificationChanged(token);
    }
    drop(_watch);
    if let Err(e) = hider.restore() {
        crate::warn!("notifications: could not restore banners on exit: {e}");
    }
    Ok(())
}

struct RegWatch {
    stop: usize,
    join: Option<JoinHandle<()>>,
}

impl Drop for RegWatch {
    fn drop(&mut self) {
        let stop = HANDLE(self.stop as *mut _);
        // SAFETY: `stop` stays valid until `join` completes below.
        unsafe {
            let _ = SetEvent(stop);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        // SAFETY: watcher thread has exited, so `stop` is closed once.
        unsafe {
            let _ = CloseHandle(stop);
        }
    }
}

fn start_reg_watch(events: Sender<Request>) -> Option<RegWatch> {
    let key = match reg_open(NOTIF_SETTINGS_KEY, KEY_NOTIFY) {
        Ok(Some(key)) => key,
        Ok(None) => match reg_create_with_access(NOTIF_SETTINGS_KEY, KEY_NOTIFY) {
            Ok(key) => key,
            Err(e) => {
                crate::warn!("notifications: could not create reg watch key: {e}");
                return None;
            }
        },
        Err(e) => {
            crate::warn!("notifications: could not open reg watch key: {e}");
            return None;
        }
    };
    // SAFETY: unnamed manual-reset event closed when RegWatch drops.
    let stop = match unsafe { CreateEventW(None, true, false, PCWSTR::null()) } {
        Ok(h) => h,
        Err(e) => {
            crate::warn!("notifications: reg watch stop event failed: {e}");
            return None;
        }
    };
    // SAFETY: unnamed auto-reset event closed when watcher thread exits.
    let change = match unsafe { CreateEventW(None, false, false, PCWSTR::null()) } {
        Ok(h) => h,
        Err(e) => {
            // SAFETY: `stop` is not shared yet.
            unsafe {
                let _ = CloseHandle(stop);
            }
            crate::warn!("notifications: reg watch change event failed: {e}");
            return None;
        }
    };

    let hkey_raw = key.0 .0 as usize;
    std::mem::forget(key);
    let stop_raw = stop.0 as usize;
    let change_raw = change.0 as usize;
    let settle = u32::try_from(REGWATCH_SETTLE.as_millis()).unwrap_or(120);

    let join = match std::thread::Builder::new().name("echo-notif-regwatch".into()).spawn(move || {
        let key = RegKey(HKEY(hkey_raw as *mut _));
        let stop = HANDLE(stop_raw as *mut _);
        let change = HANDLE(change_raw as *mut _);
        let filter = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        let arm = || -> bool {
            // SAFETY: `key.0` is open for KEY_NOTIFY, `change` is live until loop exit,
            // and this thread outlives async notifications until `stop` is signaled.
            let err = unsafe { RegNotifyChangeKeyValue(key.0, true, filter, Some(change), true) };
            if err != ERROR_SUCCESS {
                crate::warn!("notifications: RegNotifyChangeKeyValue failed: code {}", err.0);
                false
            } else {
                true
            }
        };
        if arm() {
            let handles = [stop, change];
            let mut pending = false;
            loop {
                let timeout = if pending { settle } else { INFINITE };
                // SAFETY: both event handles remain valid until this thread exits.
                let woke = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
                if woke.0 == WAIT_OBJECT_0.0 + 1 {
                    pending = true;
                    if !arm() {
                        break;
                    }
                } else if pending && woke == WAIT_TIMEOUT {
                    pending = false;
                    if events.send(Request::Changed).is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        // SAFETY: `change` belongs solely to this thread and is closed once on exit.
        unsafe {
            let _ = CloseHandle(change);
        }
    }) {
        Ok(join) => join,
        Err(e) => {
            // SAFETY: thread failed to spawn, so this thread still owns all three handles.
            unsafe {
                let _ = CloseHandle(change);
                let _ = CloseHandle(stop);
            }
            drop(RegKey(HKEY(hkey_raw as *mut _)));
            crate::warn!("notifications: reg watch thread failed: {e}");
            return None;
        }
    };

    Some(RegWatch { stop: stop_raw, join: Some(join) })
}

fn read_snapshot(
    listener: &UserNotificationListener,
    hider: &mut BannerHider<HkcuBannerReg>,
    seen_logos: &mut HashSet<String>,
) -> (Vec<echo_core::notifications::AppNotification>, HashMap<String, IconBitmap>) {
    let mut items = Vec::new();
    let mut logos = HashMap::new();
    let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) else {
        return (items, logos);
    };
    let Ok(list) = op.join() else {
        return (items, logos);
    };
    let count = list.Size().unwrap_or(0);
    let mut changed = false;
    for idx in 0..count {
        let Ok(raw) = list.GetAt(idx) else { continue };
        let Some(item) = extract_notification(&raw) else { continue };
        if echo_core::notifications::is_nudge_notification(&item) {
            let _ = listener.RemoveNotification(item.id);
            continue;
        }
        if !item.aumid.trim().is_empty() {
            match hider.hide_app_inner(&item.aumid) {
                Ok(wrote) => changed |= wrote,
                Err(e) => crate::warn!("notifications: could not hide banner for app: {e}"),
            }
            if seen_logos.insert(item.aumid.clone()) {
                if let Some(bmp) = read_app_logo(&raw, &item.aumid) {
                    logos.insert(item.aumid.clone(), bmp);
                }
            }
        }
        items.push(item);
    }
    if changed {
        hider.nudge();
    }
    (items, logos)
}

fn extract_notification(raw: &UserNotification) -> Option<echo_core::notifications::AppNotification> {
    let id = raw.Id().ok()?;
    let created_at_ms = raw.CreationTime().map(|dt| filetime_100ns_to_unix_ms(dt.UniversalTime)).unwrap_or(0);

    let (aumid, app_name) = match raw.AppInfo() {
        Ok(info) => {
            let aumid = info.AppUserModelId().map(|s| s.to_string()).unwrap_or_default();
            let app_name = info.DisplayInfo().and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default();
            (aumid, app_name)
        }
        Err(_) => (String::new(), String::new()),
    };

    let (title, body) = extract_texts(raw);
    Some(echo_core::notifications::AppNotification { id, aumid, app_name, title, body, created_at_ms })
}

fn extract_texts(raw: &UserNotification) -> (String, String) {
    let Ok(notif) = raw.Notification() else {
        return (String::new(), String::new());
    };
    let Ok(visual) = notif.Visual() else {
        return (String::new(), String::new());
    };
    let binding = KnownNotificationBindings::ToastGeneric()
        .and_then(|k| visual.GetBinding(&k))
        .or_else(|_| visual.Bindings()?.GetAt(0));
    let Ok(binding) = binding else {
        return (String::new(), String::new());
    };
    let Ok(elements) = binding.GetTextElements() else {
        return (String::new(), String::new());
    };
    let count = elements.Size().unwrap_or(0);
    let mut lines = Vec::new();
    for i in 0..count {
        if let Ok(text) = elements.GetAt(i).and_then(|e| e.Text()) {
            let s = text.to_string();
            if !s.trim().is_empty() {
                lines.push(s);
            }
        }
    }
    let mut iter = lines.into_iter();
    let title = iter.next().unwrap_or_default();
    let body = iter.collect::<Vec<_>>().join("\n");
    (title, body)
}

fn read_app_logo(raw: &UserNotification, aumid: &str) -> Option<IconBitmap> {
    if let Some(bmp) = read_winrt_logo(raw) {
        return Some(bmp);
    }
    if let Some(path) = extract::aumid_logo(aumid, LOGO_PX, true) {
        return extract::from_image(&path, LOGO_PX);
    }
    if is_own_aumid(aumid) {
        return std::env::current_exe().ok().and_then(|exe| extract::from_file(&exe, 0, LOGO_PX));
    }
    None
}

fn read_winrt_logo(raw: &UserNotification) -> Option<IconBitmap> {
    let display = raw.AppInfo().ok()?.DisplayInfo().ok()?;
    let stream_ref = display.GetLogo(Size { Width: LOGO_PX as f32, Height: LOGO_PX as f32 }).ok()?;
    let stream = stream_ref.OpenReadAsync().ok()?.join().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > MAX_LOGO_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    let read = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut bytes = vec![0u8; read as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    wic::decode_bytes(&bytes, LOGO_PX).ok()
}

pub trait BannerRegistry {
    fn list_aumids(&self) -> std::result::Result<Vec<String>, String>;
    fn read_show_banner(&self, aumid: &str) -> std::result::Result<Option<u32>, String>;
    fn write_show_banner(&self, aumid: &str, value: u32) -> std::result::Result<(), String>;
    fn delete_show_banner(&self, aumid: &str) -> std::result::Result<(), String>;
    fn nudge(&self) {}
}

pub struct HkcuBannerReg;

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` was opened via RegOpenKeyExW/RegCreateKeyExW and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn reg_open(subkey: &str, access: REG_SAM_FLAGS) -> std::result::Result<Option<RegKey>, String> {
    let key_w = wide_z(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: `key_w` is NUL-terminated; `hkey` receives the opened handle on success.
    let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), None, access, &mut hkey) };
    if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(format!("RegOpenKeyExW({}): code {}", subkey, err.0));
    }
    Ok(Some(RegKey(hkey)))
}

fn reg_create(subkey: &str) -> std::result::Result<RegKey, String> {
    reg_create_with_access(subkey, KEY_WRITE)
}

fn reg_create_with_access(subkey: &str, access: REG_SAM_FLAGS) -> std::result::Result<RegKey, String> {
    let key_w = wide_z(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: `key_w` is NUL-terminated; `hkey` receives the created/opened handle.
    let err = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            access,
            None,
            &mut hkey,
            None,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(format!("RegCreateKeyExW({}): code {}", subkey, err.0));
    }
    Ok(RegKey(hkey))
}

impl BannerRegistry for HkcuBannerReg {
    fn list_aumids(&self) -> std::result::Result<Vec<String>, String> {
        let Some(key) = reg_open(NOTIF_SETTINGS_KEY, KEY_ENUMERATE_SUB_KEYS)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            // SAFETY: `key.0` is open for enumeration; `buf` holds up to `len` UTF-16 code units.
            let err =
                unsafe { RegEnumKeyExW(key.0, idx, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) };
            if err == ERROR_NO_MORE_ITEMS {
                break;
            }
            if err != ERROR_SUCCESS {
                return Err(format!("RegEnumKeyExW: code {}", err.0));
            }
            let name = String::from_utf16_lossy(&buf[..len as usize]);
            if !name.is_empty() {
                out.push(name);
            }
            idx += 1;
        }
        Ok(out)
    }

    fn read_show_banner(&self, aumid: &str) -> std::result::Result<Option<u32>, String> {
        let subkey = format!(r"{NOTIF_SETTINGS_KEY}\{aumid}");
        let Some(key) = reg_open(&subkey, KEY_READ)? else {
            return Ok(None);
        };
        let val_w = wide_z(SHOW_BANNER_VALUE);
        let mut ty = REG_VALUE_TYPE(0);
        let mut data = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: `data` is 4 bytes matching `size`.
        let err = unsafe {
            RegQueryValueExW(
                key.0,
                PCWSTR(val_w.as_ptr()),
                None,
                Some(&mut ty),
                Some(std::ptr::from_mut(&mut data).cast::<u8>()),
                Some(&mut size),
            )
        };
        if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
            return Ok(None);
        }
        if err != ERROR_SUCCESS {
            return Err(format!("RegQueryValueExW: code {}", err.0));
        }
        Ok((ty == REG_DWORD).then_some(data))
    }

    fn write_show_banner(&self, aumid: &str, value: u32) -> std::result::Result<(), String> {
        let subkey = format!(r"{NOTIF_SETTINGS_KEY}\{aumid}");
        let key = reg_create(&subkey)?;
        let val_w = wide_z(SHOW_BANNER_VALUE);
        let bytes = value.to_le_bytes();
        // SAFETY: `val_w` is NUL-terminated and `bytes` holds 4 bytes for REG_DWORD.
        let err = unsafe { RegSetValueExW(key.0, PCWSTR(val_w.as_ptr()), None, REG_DWORD, Some(&bytes)) };
        if err != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW: code {}", err.0));
        }
        Ok(())
    }

    fn delete_show_banner(&self, aumid: &str) -> std::result::Result<(), String> {
        let subkey = format!(r"{NOTIF_SETTINGS_KEY}\{aumid}");
        let Some(key) = reg_open(&subkey, KEY_WRITE)? else {
            return Ok(());
        };
        let val_w = wide_z(SHOW_BANNER_VALUE);
        // SAFETY: `key.0` is open for write and `val_w` is NUL-terminated.
        let err = unsafe { RegDeleteValueW(key.0, PCWSTR(val_w.as_ptr())) };
        if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
            return Ok(());
        }
        if err != ERROR_SUCCESS {
            return Err(format!("RegDeleteValueW: code {}", err.0));
        }
        Ok(())
    }

    fn nudge(&self) {
        let _ = crate::notify::nudge_banner_cache();
    }
}

pub struct BannerHider<R: BannerRegistry> {
    dir: PathBuf,
    reg: R,
    backup: BannerBackup,
    guard_started: bool,
}

impl<R: BannerRegistry> BannerHider<R> {
    pub fn new(dir: PathBuf, reg: R) -> Self {
        let backup = read_journal(&dir).unwrap_or_default();
        Self { dir, reg, backup, guard_started: false }
    }

    pub fn hide_existing(&mut self) -> std::result::Result<(), String> {
        let aumids = self.reg.list_aumids()?;
        let mut changed = false;
        for aumid in aumids {
            match self.hide_app_inner(&aumid) {
                Ok(wrote) => changed |= wrote,
                Err(e) => {
                    if changed {
                        self.reg.nudge();
                    }
                    return Err(e);
                }
            }
        }
        if changed {
            self.reg.nudge();
        }
        Ok(())
    }

    pub fn hide_app(&mut self, aumid: &str) -> std::result::Result<(), String> {
        if self.hide_app_inner(aumid)? {
            self.reg.nudge();
        }
        Ok(())
    }

    fn hide_app_inner(&mut self, aumid: &str) -> std::result::Result<bool, String> {
        if aumid.trim().is_empty() || self.backup.contains(aumid) {
            return Ok(false);
        }
        let current = self.reg.read_show_banner(aumid)?;
        if current == Some(0) {
            return Ok(false);
        }
        if !self.backup.record(aumid.to_string(), current, 0) {
            return Ok(false);
        }
        if let Err(e) = write_journal(&self.dir, &self.backup) {
            self.backup.remove(aumid);
            return Err(e);
        }
        if !self.guard_started && !crate::quiet::quiet() {
            if let Err(e) = crate::taskbar::guard::ensure_started(&self.dir, std::process::id()) {
                crate::warn!("notifications: could not start guard: {e}");
            } else {
                self.guard_started = true;
            }
        }
        if let Err(e) = self.reg.write_show_banner(aumid, 0) {
            self.backup.remove(aumid);
            let _ = write_journal(&self.dir, &self.backup);
            return Err(e);
        }
        Ok(true)
    }

    fn nudge(&self) {
        self.reg.nudge();
    }

    pub fn restore(&mut self) -> std::result::Result<usize, String> {
        let n = restore_entries(&self.dir, &mut self.backup, &self.reg)?;
        Ok(n)
    }
}

pub fn journal_exists(dir: &Path) -> bool {
    notification_banners_path(dir).exists()
}

pub fn restore_from_journal(dir: &Path) -> std::result::Result<usize, String> {
    if crate::quiet::quiet() {
        return Ok(0);
    }
    restore_with(dir, &HkcuBannerReg)
}

pub fn restore_with<R: BannerRegistry>(dir: &Path, reg: &R) -> std::result::Result<usize, String> {
    let path = notification_banners_path(dir);
    if !path.exists() {
        return Ok(0);
    }
    let raw = match fs::read_to_string(&path) {
        Ok(r) => r,
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let mut backup = match BannerBackup::parse(&raw) {
        Ok(b) => b,
        Err(_) => {
            let _ = fs::remove_file(&path);
            return Ok(0);
        }
    };
    restore_entries(dir, &mut backup, reg)
}

fn restore_entries<R: BannerRegistry>(
    dir: &Path,
    backup: &mut BannerBackup,
    reg: &R,
) -> std::result::Result<usize, String> {
    if backup.is_empty() {
        let _ = fs::remove_file(notification_banners_path(dir));
        return Ok(0);
    }
    let mut restored = 0usize;
    let mut changed = false;
    let mut remaining = BannerBackup::default();
    let mut first_err: Option<String> = None;

    for entry in backup.entries.drain(..) {
        let res = match reg.read_show_banner(&entry.aumid) {
            Ok(current) => match BannerBackup::restore_decision(&entry, current) {
                RestoreDecision::Restore(prev) => {
                    let r = reg.write_show_banner(&entry.aumid, prev);
                    if r.is_ok() {
                        changed = true;
                    }
                    r
                }
                RestoreDecision::Delete => {
                    let r = reg.delete_show_banner(&entry.aumid);
                    if r.is_ok() {
                        changed = true;
                    }
                    r
                }
                RestoreDecision::LeaveUserChanged => Ok(()),
            },
            Err(e) => Err(e),
        };
        match res {
            Ok(()) => restored += 1,
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
                remaining.entries.push(entry);
            }
        }
    }

    *backup = remaining;
    if backup.is_empty() {
        let _ = fs::remove_file(notification_banners_path(dir));
    } else {
        let _ = write_journal(dir, backup);
    }

    if changed {
        reg.nudge();
    }

    if let Some(err) = first_err {
        Err(err)
    } else {
        Ok(restored)
    }
}

fn read_journal(dir: &Path) -> Option<BannerBackup> {
    let raw = fs::read_to_string(notification_banners_path(dir)).ok()?;
    BannerBackup::parse(&raw).ok()
}

fn write_journal(dir: &Path, backup: &BannerBackup) -> std::result::Result<(), String> {
    let path = notification_banners_path(dir);
    if backup.is_empty() {
        let _ = fs::remove_file(&path);
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| format!("create dir {}: {e}", dir.display()))?;
    let json = backup.to_json().map_err(|e| format!("serialize backup: {e}"))?;
    let tmp = dir.join("notification-banners.json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    let from = wide_z(&tmp.to_string_lossy());
    let to = wide_z(&path.to_string_lossy());
    // SAFETY: `from` and `to` are NUL-terminated UTF-16 paths outliving MoveFileExW.
    let res = unsafe {
        MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    };
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("MoveFileExW: {e}"));
    }
    Ok(())
}

/// Converts a Windows `DateTime::UniversalTime` (100 ns ticks since 1601-01-01 UTC)
/// to Unix epoch milliseconds.
fn filetime_100ns_to_unix_ms(ticks: i64) -> i64 {
    (ticks / 10_000) - 11_644_473_600_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    struct FakeReg {
        values: RefCell<BTreeMap<String, Option<u32>>>,
        fail_aumid: RefCell<Option<String>>,
        writes: RefCell<usize>,
        nudges: RefCell<usize>,
    }

    impl FakeReg {
        fn new(initial: &[(&str, Option<u32>)]) -> Self {
            let mut values = BTreeMap::new();
            for &(aumid, val) in initial {
                values.insert(aumid.to_string(), val);
            }
            Self {
                values: RefCell::new(values),
                fail_aumid: RefCell::new(None),
                writes: RefCell::new(0),
                nudges: RefCell::new(0),
            }
        }

        fn get(&self, aumid: &str) -> Option<Option<u32>> {
            self.values.borrow().get(aumid).copied()
        }

        fn writes(&self) -> usize {
            *self.writes.borrow()
        }

        fn nudges(&self) -> usize {
            *self.nudges.borrow()
        }
    }

    impl BannerRegistry for FakeReg {
        fn list_aumids(&self) -> std::result::Result<Vec<String>, String> {
            Ok(self.values.borrow().keys().cloned().collect())
        }

        fn read_show_banner(&self, aumid: &str) -> std::result::Result<Option<u32>, String> {
            Ok(self.values.borrow().get(aumid).copied().flatten())
        }

        fn write_show_banner(&self, aumid: &str, value: u32) -> std::result::Result<(), String> {
            if self.fail_aumid.borrow().as_deref() == Some(aumid) {
                return Err("injected failure".into());
            }
            *self.writes.borrow_mut() += 1;
            self.values.borrow_mut().insert(aumid.to_string(), Some(value));
            Ok(())
        }

        fn delete_show_banner(&self, aumid: &str) -> std::result::Result<(), String> {
            if self.fail_aumid.borrow().as_deref() == Some(aumid) {
                return Err("injected failure".into());
            }
            self.values.borrow_mut().insert(aumid.to_string(), None);
            Ok(())
        }

        fn nudge(&self) {
            *self.nudges.borrow_mut() += 1;
        }
    }

    impl BannerRegistry for &FakeReg {
        fn list_aumids(&self) -> std::result::Result<Vec<String>, String> {
            FakeReg::list_aumids(*self)
        }

        fn read_show_banner(&self, aumid: &str) -> std::result::Result<Option<u32>, String> {
            FakeReg::read_show_banner(*self, aumid)
        }

        fn write_show_banner(&self, aumid: &str, value: u32) -> std::result::Result<(), String> {
            FakeReg::write_show_banner(*self, aumid, value)
        }

        fn delete_show_banner(&self, aumid: &str) -> std::result::Result<(), String> {
            FakeReg::delete_show_banner(*self, aumid)
        }

        fn nudge(&self) {
            FakeReg::nudge(*self);
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("echo-notif-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn hides_existing_and_new_apps_including_echo_and_restores_cleanly() {
        let dir = temp_dir("hide-restore");
        let reg = FakeReg::new(&[
            ("Slack", Some(1)),
            ("AlreadyMuted", Some(0)),
            ("KeyWithoutValue", None),
            ("Echo.Aide", Some(1)),
        ]);
        let mut hider = BannerHider::new(dir.clone(), &reg);
        hider.hide_existing().unwrap();

        assert_eq!(reg.get("Slack"), Some(Some(0)));
        assert_eq!(reg.get("AlreadyMuted"), Some(Some(0)));
        assert_eq!(reg.get("KeyWithoutValue"), Some(Some(0)));
        assert_eq!(reg.get("Echo.Aide"), Some(Some(0)));
        assert_eq!(reg.nudges(), 1);
        assert!(journal_exists(&dir));

        // First notification from an app that had no key at startup.
        hider.hide_app("NewBrandApp").unwrap();
        assert_eq!(reg.get("NewBrandApp"), Some(Some(0)));
        assert_eq!(reg.nudges(), 2);

        // Re-reading after ShowBanner was written must write nothing so regwatch cannot loop.
        let writes_before_reread = reg.writes();
        hider.hide_app("Slack").unwrap();
        hider.hide_app("Echo.Aide").unwrap();
        hider.hide_app("AlreadyMuted").unwrap();
        hider.hide_app("NewBrandApp").unwrap();
        assert_eq!(reg.writes(), writes_before_reread);
        assert_eq!(reg.nudges(), 2);

        // Simulate the user re-enabling Slack banners while Echo was running.
        *reg.values.borrow_mut().get_mut("Slack").unwrap() = Some(1);

        let restored = restore_with(&dir, &reg).unwrap();
        assert_eq!(restored, 4);
        assert_eq!(reg.nudges(), 3);
        assert_eq!(reg.get("Slack"), Some(Some(1)));
        assert_eq!(reg.get("AlreadyMuted"), Some(Some(0)));
        assert_eq!(reg.get("KeyWithoutValue"), Some(None));
        assert_eq!(reg.get("Echo.Aide"), Some(Some(1)));
        assert_eq!(reg.get("NewBrandApp"), Some(None));
        assert!(!journal_exists(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_restore_keeps_remaining_entries_for_retry() {
        let dir = temp_dir("retry");
        let reg = FakeReg::new(&[("AppA", Some(1)), ("AppB", Some(1))]);
        let mut hider = BannerHider::new(dir.clone(), &reg);
        hider.hide_existing().unwrap();
        assert_eq!(reg.nudges(), 1);

        *reg.fail_aumid.borrow_mut() = Some("AppB".into());
        assert!(restore_with(&dir, &reg).is_err());
        assert_eq!(reg.get("AppA"), Some(Some(1)));
        assert_eq!(reg.get("AppB"), Some(Some(0)));
        assert_eq!(reg.nudges(), 2);
        assert!(journal_exists(&dir));

        *reg.fail_aumid.borrow_mut() = None;
        let retried = restore_with(&dir, &reg).unwrap();
        assert_eq!(retried, 1);
        assert_eq!(reg.get("AppB"), Some(Some(1)));
        assert_eq!(reg.nudges(), 3);
        assert!(!journal_exists(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_nudge_when_nothing_is_written_at_start_or_restore() {
        let dir = temp_dir("no-nudge");
        let reg = FakeReg::new(&[("AlreadyMuted", Some(0))]);
        let mut hider = BannerHider::new(dir.clone(), &reg);
        hider.hide_existing().unwrap();
        assert_eq!(reg.nudges(), 0);
        assert_eq!(restore_with(&dir, &reg).unwrap(), 0);
        assert_eq!(reg.nudges(), 0);

        reg.values.borrow_mut().insert("Slack".into(), Some(1));
        hider.hide_app("Slack").unwrap();
        assert_eq!(reg.nudges(), 1);
        *reg.values.borrow_mut().get_mut("Slack").unwrap() = Some(1);
        assert_eq!(restore_with(&dir, &reg).unwrap(), 1);
        assert_eq!(reg.nudges(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
