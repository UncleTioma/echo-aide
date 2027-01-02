//! Per-user installation, Start Menu shortcut, HKCU Uninstall entry, autostart, and uninstall.
//! Data stays in `%LOCALAPPDATA%\EchoAide`; installation puts the binary in `%LOCALAPPDATA%\Programs\EchoAide`.

use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use windows::core::{Error as WinError, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemAlloc, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Programs, IShellLinkW, SHChangeNotify, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
    SHCNE_ASSOCCHANGED, SHCNF_FLUSH, SHCNF_IDLIST,
};

pub const APP_NAME: &str = "Echo Aide";
pub const APP_KEY: &str = "EchoAide";
pub const APP_AUMID: &str = "Echo.Aide";
pub const EXE_NAME: &str = "echo-aide.exe";
pub const SHORTCUT_NAME: &str = "Echo Aide.lnk";
pub const SHORTCUT_DESCRIPTION: &str = "Echo Voice Assistant";
pub const PUBLISHER: &str = "Echo";
pub const AUTOSTART_VALUE: &str = "EchoAide";
pub const LEGACY_AUTOSTART_VALUE: &str = "EchoAssistant";
pub const RUN_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const UNINSTALL_REG_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\EchoAide";

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

#[derive(Debug)]
pub enum InstallError {
    MissingFolder(&'static str),
    InvalidPath(String),
    Io(io::Error),
    Windows(WinError),
    Registry { op: &'static str, code: u32 },
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingFolder(name) => write!(f, "could not resolve {name} folder"),
            Self::InvalidPath(msg) => write!(f, "invalid path: {msg}"),
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Windows(err) => write!(f, "Windows error: {err}"),
            Self::Registry { op, code } => write!(f, "registry {op} failed (Win32 error {code})"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<io::Error> for InstallError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<WinError> for InstallError {
    fn from(err: WinError) -> Self {
        Self::Windows(err)
    }
}

/// `%LOCALAPPDATA%\Programs\EchoAide`.
pub fn install_dir(local_app_data: Option<&OsStr>) -> Option<PathBuf> {
    local_app_data.filter(|s| !s.is_empty()).map(|base| Path::new(base).join("Programs").join(APP_KEY))
}

pub fn install_dir_from_env() -> Option<PathBuf> {
    install_dir(std::env::var_os("LOCALAPPDATA").as_deref())
}

/// `%LOCALAPPDATA%\Programs\EchoAide\echo-aide.exe`.
pub fn installed_exe_path(local_app_data: Option<&OsStr>) -> Option<PathBuf> {
    install_dir(local_app_data).map(|dir| dir.join(EXE_NAME))
}

pub fn installed_exe_path_from_env() -> Option<PathBuf> {
    installed_exe_path(std::env::var_os("LOCALAPPDATA").as_deref())
}

pub fn start_menu_programs_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Programs).or_else(|| {
        std::env::var_os("APPDATA")
            .filter(|s| !s.is_empty())
            .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs"))
    })
}

pub fn desktop_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Desktop)
        .or_else(|| std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()).map(|p| PathBuf::from(p).join("Desktop")))
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    // SAFETY: `SHGetKnownFolderPath` allocates with CoTaskMemAlloc; we copy and free it once.
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.filter(|v| !v.is_empty()).map(PathBuf::from)
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_path_z(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

fn norm_path(p: &Path) -> String {
    let resolved = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = resolved.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\").unwrap_or(&s).trim_end_matches('\\').to_ascii_lowercase()
}

pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    norm_path(a) == norm_path(b)
}

struct RegKey(HKEY);

impl Drop for RegKey {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from RegCreateKeyExW/RegOpenKeyExW and is closed once.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn reg_create_hkcu(subkey: &str) -> Result<RegKey, InstallError> {
    let key_w = wide_z(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: `key_w` is NUL-terminated; `hkey` receives the opened handle.
    let err = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(key_w.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(InstallError::Registry { op: "RegCreateKeyExW", code: err.0 });
    }
    Ok(RegKey(hkey))
}

fn reg_open_hkcu(subkey: &str, access: REG_SAM_FLAGS) -> Result<Option<RegKey>, InstallError> {
    let key_w = wide_z(subkey);
    let mut hkey = HKEY::default();
    // SAFETY: `key_w` is NUL-terminated; `hkey` receives the opened handle on ERROR_SUCCESS.
    let err = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(key_w.as_ptr()), None, access, &mut hkey) };
    if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    if err != ERROR_SUCCESS {
        return Err(InstallError::Registry { op: "RegOpenKeyExW", code: err.0 });
    }
    Ok(Some(RegKey(hkey)))
}

fn reg_set_sz(key: &RegKey, name: &str, value: &str) -> Result<(), InstallError> {
    let name_w = wide_z(name);
    let value_w = wide_z(value);
    let bytes: Vec<u8> = value_w.iter().flat_map(|u| u.to_le_bytes()).collect();
    // SAFETY: `name_w` is NUL-terminated and `bytes` holds UTF-16LE with trailing NUL.
    let err = unsafe { RegSetValueExW(key.0, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(&bytes)) };
    if err != ERROR_SUCCESS {
        return Err(InstallError::Registry { op: "RegSetValueExW", code: err.0 });
    }
    Ok(())
}

fn reg_set_dword(key: &RegKey, name: &str, value: u32) -> Result<(), InstallError> {
    let name_w = wide_z(name);
    let bytes = value.to_le_bytes();
    // SAFETY: `name_w` is NUL-terminated and `bytes` is 4 bytes for REG_DWORD.
    let err = unsafe { RegSetValueExW(key.0, PCWSTR(name_w.as_ptr()), None, REG_DWORD, Some(&bytes)) };
    if err != ERROR_SUCCESS {
        return Err(InstallError::Registry { op: "RegSetValueExW", code: err.0 });
    }
    Ok(())
}

pub(crate) fn reg_delete_value_hkcu(subkey: &str, value_name: &str) -> Result<bool, InstallError> {
    let Some(key) = reg_open_hkcu(subkey, KEY_WRITE)? else {
        return Ok(false);
    };
    let name_w = wide_z(value_name);
    // SAFETY: `key.0` is open with KEY_WRITE and `name_w` is NUL-terminated.
    let err: WIN32_ERROR = unsafe { RegDeleteValueW(key.0, PCWSTR(name_w.as_ptr())) };
    if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
        return Ok(false);
    }
    if err != ERROR_SUCCESS {
        return Err(InstallError::Registry { op: "RegDeleteValueW", code: err.0 });
    }
    Ok(true)
}

fn reg_delete_tree_hkcu(subkey: &str) -> Result<bool, InstallError> {
    let subkey_w = wide_z(subkey);
    // SAFETY: `subkey_w` is NUL-terminated; deletes the subkey under HKCU recursively.
    let err = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(subkey_w.as_ptr())) };
    if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
        return Ok(false);
    }
    if err != ERROR_SUCCESS {
        return Err(InstallError::Registry { op: "RegDeleteTreeW", code: err.0 });
    }
    Ok(true)
}

pub(crate) fn reg_read_sz_hkcu(subkey: &str, value_name: &str) -> Option<String> {
    let key = reg_open_hkcu(subkey, KEY_READ).ok()??;
    let name_w = wide_z(value_name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut size = 0u32;
    // SAFETY: first call queries type and required buffer size.
    let err = unsafe { RegQueryValueExW(key.0, PCWSTR(name_w.as_ptr()), None, Some(&mut ty), None, Some(&mut size)) };
    if err != ERROR_SUCCESS || ty != REG_SZ || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let mut size2 = (buf.len() * 2) as u32;
    // SAFETY: `buf` holds `size2` bytes for the value data.
    let err = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr().cast::<u8>()),
            Some(&mut size2),
        )
    };
    if err != ERROR_SUCCESS {
        return None;
    }
    let units = (size2 as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..units]);
    Some(s.trim_end_matches('\0').to_string())
}

#[cfg(test)]
fn reg_read_dword_hkcu(subkey: &str, value_name: &str) -> Option<u32> {
    let key = reg_open_hkcu(subkey, KEY_READ).ok()??;
    let name_w = wide_z(value_name);
    let mut ty = REG_VALUE_TYPE(0);
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `value` is 4 bytes and `size` matches its byte length.
    let err = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut ty),
            Some(std::ptr::from_mut(&mut value).cast::<u8>()),
            Some(&mut size),
        )
    };
    (err == ERROR_SUCCESS && ty == REG_DWORD).then_some(value)
}

fn reg_has_non_empty_sz_hkcu(subkey: &str, value_name: &str) -> bool {
    reg_read_sz_hkcu(subkey, value_name).is_some_and(|s| !s.trim().is_empty())
}

fn set_shortcut_aumid(link: &IShellLinkW, aumid: &str) -> Result<(), WinError> {
    let id_w = wide_z(aumid);
    let byte_len = id_w.len() * std::mem::size_of::<u16>();
    // SAFETY: COM is initialized; `ptr` is allocated with CoTaskMemAlloc and freed by PropVariantClear.
    unsafe {
        let store: IPropertyStore = link.cast()?;
        let ptr = CoTaskMemAlloc(byte_len).cast::<u16>();
        if ptr.is_null() {
            return Err(WinError::from_thread());
        }
        std::ptr::copy_nonoverlapping(id_w.as_ptr(), ptr, id_w.len());
        let mut pv = PROPVARIANT::default();
        let inner = &mut *pv.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(ptr);
        let res = store.SetValue(&PKEY_AppUserModel_ID, &pv);
        let _ = PropVariantClear(&mut pv);
        res?;
        store.Commit()
    }
}

fn create_shortcut_with_aumid(
    lnk_path: &Path,
    target_exe: &Path,
    working_dir: &Path,
    description: &str,
    arguments: &str,
    aumid: Option<&str>,
) -> Result<(), InstallError> {
    if let Some(parent) = lnk_path.parent() {
        fs::create_dir_all(parent)?;
    }
    crate::windows::ensure_com();
    let target_w = wide_path_z(target_exe);
    let work_w = wide_path_z(working_dir);
    let desc_w = wide_z(description);
    let args_w = wide_z(arguments);
    let lnk_w = wide_path_z(lnk_path);

    // SAFETY: COM is initialized; all string slices are NUL-terminated and outlive each COM call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(PCWSTR(target_w.as_ptr()))?;
        link.SetWorkingDirectory(PCWSTR(work_w.as_ptr()))?;
        link.SetDescription(PCWSTR(desc_w.as_ptr()))?;
        link.SetIconLocation(PCWSTR(target_w.as_ptr()), 0)?;
        if !arguments.is_empty() {
            link.SetArguments(PCWSTR(args_w.as_ptr()))?;
        }
        if let Some(id) = aumid.filter(|s| !s.is_empty()) {
            set_shortcut_aumid(&link, id)?;
        }
        let persist: IPersistFile = link.cast()?;
        persist.Save(PCWSTR(lnk_w.as_ptr()), true)?;
    }
    Ok(())
}

pub fn create_shortcut(
    lnk_path: &Path,
    target_exe: &Path,
    working_dir: &Path,
    description: &str,
    arguments: &str,
) -> Result<(), InstallError> {
    create_shortcut_with_aumid(lnk_path, target_exe, working_dir, description, arguments, None)
}

pub fn remove_shortcut_if_points_to(lnk_path: &Path, expected_target: &Path) -> Result<bool, InstallError> {
    if !lnk_path.exists() {
        return Ok(false);
    }
    let Some(info) = crate::icons::lnk::read(lnk_path) else {
        return Ok(false);
    };
    if info.target.trim().is_empty() || !same_path(Path::new(&info.target), expected_target) {
        return Ok(false);
    }
    match fs::remove_file(lnk_path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(InstallError::Io(e)),
    }
}

pub fn refresh_shell_icons() {
    // SAFETY: standard Win32 notification with no pointer payloads.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST | SHCNF_FLUSH, None, None);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UninstallEntry {
    pub display_name: String,
    pub display_version: String,
    pub publisher: String,
    pub install_location: PathBuf,
    pub exe_path: PathBuf,
    pub estimated_size_kb: Option<u32>,
}

impl UninstallEntry {
    pub fn for_exe(exe_path: PathBuf, install_location: PathBuf, version: impl Into<String>) -> Self {
        let estimated_size_kb = fs::metadata(&exe_path).ok().and_then(|m| u32::try_from(m.len().div_ceil(1024)).ok());
        Self {
            display_name: APP_NAME.to_string(),
            display_version: version.into(),
            publisher: PUBLISHER.to_string(),
            install_location,
            exe_path,
            estimated_size_kb,
        }
    }
}

pub fn write_uninstall_entry(subkey: &str, entry: &UninstallEntry) -> Result<(), InstallError> {
    let key = reg_create_hkcu(subkey)?;
    let exe_str = entry.exe_path.to_string_lossy();
    let dir_str = entry.install_location.to_string_lossy();
    let uninstall_cmd = format!("\"{exe_str}\" --uninstall");
    let display_icon = format!("{exe_str},0");

    reg_set_sz(&key, "DisplayName", &entry.display_name)?;
    reg_set_sz(&key, "DisplayVersion", &entry.display_version)?;
    reg_set_sz(&key, "Publisher", &entry.publisher)?;
    reg_set_sz(&key, "DisplayIcon", &display_icon)?;
    reg_set_sz(&key, "InstallLocation", &dir_str)?;
    reg_set_sz(&key, "UninstallString", &uninstall_cmd)?;
    reg_set_sz(&key, "QuietUninstallString", &uninstall_cmd)?;
    reg_set_dword(&key, "NoModify", 1)?;
    reg_set_dword(&key, "NoRepair", 1)?;
    if let Some(kb) = entry.estimated_size_kb {
        reg_set_dword(&key, "EstimatedSize", kb)?;
    }
    Ok(())
}

pub fn delete_uninstall_entry(subkey: &str) -> Result<bool, InstallError> {
    reg_delete_tree_hkcu(subkey)
}

pub fn register_uninstall(entry: &UninstallEntry) -> Result<(), InstallError> {
    write_uninstall_entry(UNINSTALL_REG_PATH, entry)
}

pub fn unregister_uninstall() -> Result<bool, InstallError> {
    delete_uninstall_entry(UNINSTALL_REG_PATH)
}

pub fn set_autostart_at(run_key: &str, value_name: &str, exe_path: &Path, enabled: bool) -> Result<(), InstallError> {
    if enabled {
        let key = reg_create_hkcu(run_key)?;
        let quoted = format!("\"{}\"", exe_path.to_string_lossy());
        reg_set_sz(&key, value_name, &quoted)?;
        Ok(())
    } else {
        let _ = reg_delete_value_hkcu(run_key, value_name)?;
        Ok(())
    }
}

pub fn is_autostart_enabled_at(run_key: &str, value_name: &str) -> bool {
    reg_has_non_empty_sz_hkcu(run_key, value_name)
}

pub fn set_autostart(exe_path: &Path, enabled: bool) -> Result<(), InstallError> {
    if crate::quiet::quiet() {
        crate::quiet::blocked("autostart", &exe_path.to_string_lossy(), if enabled { "on" } else { "off" });
        return Ok(());
    }
    let _ = reg_delete_value_hkcu(RUN_REG_PATH, LEGACY_AUTOSTART_VALUE);
    set_autostart_at(RUN_REG_PATH, AUTOSTART_VALUE, exe_path, enabled)
}

pub fn is_autostart_enabled() -> bool {
    is_autostart_enabled_at(RUN_REG_PATH, AUTOSTART_VALUE)
}

pub fn copy_exe_atomic(source_exe: &Path, target_exe: &Path) -> Result<bool, InstallError> {
    if !source_exe.is_file() {
        return Err(InstallError::InvalidPath(format!("source executable not found: {}", source_exe.display())));
    }
    if target_exe.exists() && same_path(source_exe, target_exe) {
        return Ok(false);
    }
    let Some(parent) = target_exe.parent() else {
        return Err(InstallError::InvalidPath("target executable has no parent directory".into()));
    };
    fs::create_dir_all(parent)?;

    let stage = parent.join(format!("{EXE_NAME}.staging.tmp"));
    let _ = fs::remove_file(&stage);
    fs::copy(source_exe, &stage)?;
    if let Ok(f) = fs::OpenOptions::new().write(true).open(&stage) {
        let _ = f.sync_all();
    }

    let from = wide_path_z(&stage);
    let to = wide_path_z(target_exe);
    // SAFETY: both wide path buffers are NUL-terminated and live through the call.
    let res = unsafe {
        MoveFileExW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)
    };
    if let Err(err) = res {
        let _ = fs::remove_file(&stage);
        return Err(InstallError::Windows(err));
    }
    Ok(true)
}

#[derive(Clone, Debug)]
pub struct InstallOptions {
    pub source_exe: PathBuf,
    pub install_dir: PathBuf,
    pub start_menu_dir: Option<PathBuf>,
    pub desktop_dir: Option<PathBuf>,
    pub version: String,
    pub autostart: bool,
    pub register_uninstall: bool,
    pub uninstall_subkey: String,
    pub run_subkey: String,
    pub notify_shell: bool,
}

impl InstallOptions {
    pub fn for_current_user(
        source_exe: PathBuf,
        version: impl Into<String>,
        autostart: bool,
    ) -> Result<Self, InstallError> {
        let dir = install_dir_from_env().ok_or(InstallError::MissingFolder("LOCALAPPDATA"))?;
        Ok(Self {
            source_exe,
            install_dir: dir,
            start_menu_dir: start_menu_programs_dir(),
            desktop_dir: None,
            version: version.into(),
            autostart,
            register_uninstall: true,
            uninstall_subkey: UNINSTALL_REG_PATH.to_string(),
            run_subkey: RUN_REG_PATH.to_string(),
            notify_shell: true,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOutcome {
    pub installed_exe: PathBuf,
    pub copied_binary: bool,
    pub start_menu_shortcut: Option<PathBuf>,
    pub desktop_shortcut: Option<PathBuf>,
}

pub fn install(opts: &InstallOptions) -> Result<InstallOutcome, InstallError> {
    let target_exe = opts.install_dir.join(EXE_NAME);
    let copied_binary = copy_exe_atomic(&opts.source_exe, &target_exe)?;

    let mut start_menu_shortcut = None;
    if let Some(dir) = opts.start_menu_dir.as_deref() {
        let lnk = dir.join(SHORTCUT_NAME);
        create_shortcut_with_aumid(&lnk, &target_exe, &opts.install_dir, SHORTCUT_DESCRIPTION, "", Some(APP_AUMID))?;
        start_menu_shortcut = Some(lnk);
    }

    let mut desktop_shortcut = None;
    if let Some(dir) = opts.desktop_dir.as_deref() {
        let lnk = dir.join(SHORTCUT_NAME);
        create_shortcut_with_aumid(&lnk, &target_exe, &opts.install_dir, SHORTCUT_DESCRIPTION, "", Some(APP_AUMID))?;
        desktop_shortcut = Some(lnk);
    }

    if opts.register_uninstall {
        let entry = UninstallEntry::for_exe(target_exe.clone(), opts.install_dir.clone(), opts.version.clone());
        write_uninstall_entry(&opts.uninstall_subkey, &entry)?;
    }

    if opts.run_subkey == RUN_REG_PATH {
        set_autostart(&target_exe, opts.autostart)?;
    } else {
        set_autostart_at(&opts.run_subkey, AUTOSTART_VALUE, &target_exe, opts.autostart)?;
    }

    if opts.notify_shell {
        refresh_shell_icons();
    }

    Ok(InstallOutcome { installed_exe: target_exe, copied_binary, start_menu_shortcut, desktop_shortcut })
}

/// [`install`], waiting up to 3 s for a file in use: the taskbar guard of a copy that has just quit may
/// hold the exe for a moment longer.
pub fn install_patiently(opts: &InstallOptions) -> Result<InstallOutcome, InstallError> {
    let mut tries = 0;
    loop {
        match install(opts) {
            Err(_) if tries < 10 => tries += 1,
            done => return done,
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
}

#[derive(Clone, Debug)]
pub struct UninstallOptions {
    pub install_dir: PathBuf,
    pub data_dir: Option<PathBuf>,
    pub start_menu_dir: Option<PathBuf>,
    pub desktop_dir: Option<PathBuf>,
    pub uninstall_subkey: String,
    pub run_subkey: String,
    pub notify_shell: bool,
    pub schedule_self_delete: bool,
}

impl UninstallOptions {
    pub fn for_current_user(data_dir: Option<PathBuf>) -> Result<Self, InstallError> {
        let dir = install_dir_from_env().ok_or(InstallError::MissingFolder("LOCALAPPDATA"))?;
        Ok(Self {
            install_dir: dir,
            data_dir,
            start_menu_dir: start_menu_programs_dir(),
            desktop_dir: desktop_dir(),
            uninstall_subkey: UNINSTALL_REG_PATH.to_string(),
            run_subkey: RUN_REG_PATH.to_string(),
            notify_shell: true,
            schedule_self_delete: true,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UninstallOutcome {
    pub taskbar_restored: bool,
    pub removed_exe: bool,
    pub scheduled_self_delete: bool,
    pub removed_start_menu_shortcut: bool,
    pub removed_desktop_shortcut: bool,
    pub removed_uninstall_entry: bool,
    pub removed_autostart: bool,
}

pub fn uninstall(opts: &UninstallOptions) -> Result<UninstallOutcome, InstallError> {
    let mut out = UninstallOutcome::default();

    if let Some(dir) = opts.data_dir.as_deref() {
        if crate::taskbar::journal::exists(dir) {
            if let Ok(r) = crate::taskbar::restore_from_journal(dir, crate::taskbar::api_from_env().as_ref()) {
                out.taskbar_restored = r != crate::taskbar::Restored::NothingToDo;
            }
        }
        if crate::notifications::journal_exists(dir) {
            let _ = crate::notifications::restore_from_journal(dir);
        }
    }

    out.removed_autostart = reg_delete_value_hkcu(&opts.run_subkey, AUTOSTART_VALUE)?;
    if opts.run_subkey == RUN_REG_PATH {
        let _ = reg_delete_value_hkcu(RUN_REG_PATH, LEGACY_AUTOSTART_VALUE);
    }

    let target_exe = opts.install_dir.join(EXE_NAME);
    if let Some(dir) = opts.start_menu_dir.as_deref() {
        out.removed_start_menu_shortcut = remove_shortcut_if_points_to(&dir.join(SHORTCUT_NAME), &target_exe)?;
    }
    if let Some(dir) = opts.desktop_dir.as_deref() {
        out.removed_desktop_shortcut = remove_shortcut_if_points_to(&dir.join(SHORTCUT_NAME), &target_exe)?;
    }

    out.removed_uninstall_entry = delete_uninstall_entry(&opts.uninstall_subkey)?;

    if target_exe.exists() {
        match fs::remove_file(&target_exe) {
            Ok(()) => {
                out.removed_exe = true;
            }
            Err(_) if opts.schedule_self_delete => {
                out.scheduled_self_delete = schedule_delayed_delete(&target_exe, &opts.install_dir);
            }
            Err(e) => return Err(InstallError::Io(e)),
        }
    }

    if !out.scheduled_self_delete && opts.install_dir.is_dir() {
        let _ = fs::remove_dir(&opts.install_dir);
    }

    if opts.notify_shell {
        refresh_shell_icons();
    }

    Ok(out)
}

fn schedule_delayed_delete(exe_path: &Path, install_dir: &Path) -> bool {
    let Some(sys_root) = std::env::var_os("SystemRoot").filter(|s| !s.is_empty()) else {
        return false;
    };
    let cmd_exe = PathBuf::from(sys_root).join("System32").join("cmd.exe");
    if !cmd_exe.is_file() {
        return false;
    }
    let exe_q = exe_path.to_string_lossy().replace('"', "");
    let dir_q = install_dir.to_string_lossy().replace('"', "");
    let script = format!("ping -n 2 127.0.0.1 >nul & del /f /q \"{exe_q}\" & rmdir \"{dir_q}\"");
    Command::new(cmd_exe)
        .args(["/c", &script])
        .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("echo-install-test-{label}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct RegCleanup(String);

    impl Drop for RegCleanup {
        fn drop(&mut self) {
            let _ = reg_delete_tree_hkcu(&self.0);
        }
    }

    #[test]
    fn install_dir_and_exe_paths() {
        let local = OsStr::new(r"C:\Users\Test\AppData\Local");
        assert_eq!(install_dir(Some(local)), Some(PathBuf::from(r"C:\Users\Test\AppData\Local\Programs\EchoAide")));
        assert_eq!(
            installed_exe_path(Some(local)),
            Some(PathBuf::from(r"C:\Users\Test\AppData\Local\Programs\EchoAide\echo-aide.exe"))
        );
        assert_eq!(install_dir(Some(OsStr::new(""))), None);
        assert_eq!(install_dir(None), None);
    }

    #[test]
    fn install_and_uninstall_roundtrip_preserves_data_dir() {
        let root = TempDir::new("roundtrip");
        let src_exe = root.path().join("build").join("echo-aide.exe");
        let install_dir = root.path().join("LocalAppData").join("Programs").join("EchoAide");
        let data_dir = root.path().join("LocalAppData").join("EchoAide");
        let start_menu = root.path().join("StartMenu");
        let desktop = root.path().join("Desktop");

        fs::create_dir_all(src_exe.parent().unwrap()).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(&src_exe, b"MZ-fake-echo-binary").unwrap();
        let user_data_file = data_dir.join("settings.json");
        fs::write(&user_data_file, b"{\"language\":\"uk\"}").unwrap();

        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let test_root_key = format!(r"Software\EchoAideTest_{}_{n}", std::process::id());
        let _reg_cleanup = RegCleanup(test_root_key.clone());
        let uninstall_subkey = format!(r"{test_root_key}\Uninstall\EchoAide");
        let run_subkey = format!(r"{test_root_key}\Run");

        let install_opts = InstallOptions {
            source_exe: src_exe,
            install_dir: install_dir.clone(),
            start_menu_dir: Some(start_menu.clone()),
            desktop_dir: Some(desktop.clone()),
            version: "0.51.0".into(),
            autostart: true,
            register_uninstall: true,
            uninstall_subkey: uninstall_subkey.clone(),
            run_subkey: run_subkey.clone(),
            notify_shell: false,
        };

        let installed = install(&install_opts).unwrap();
        assert!(installed.copied_binary);
        assert_eq!(fs::read(&installed.installed_exe).unwrap(), b"MZ-fake-echo-binary");

        let start_lnk = start_menu.join(SHORTCUT_NAME);
        let desktop_lnk = desktop.join(SHORTCUT_NAME);
        assert!(start_lnk.is_file());
        assert!(desktop_lnk.is_file());

        let lnk_info = crate::icons::lnk::read(&start_lnk).unwrap();
        assert!(same_path(Path::new(&lnk_info.target), &installed.installed_exe));
        assert_eq!(lnk_info.aumid, APP_AUMID);

        assert!(is_autostart_enabled_at(&run_subkey, AUTOSTART_VALUE));
        assert!(reg_open_hkcu(&uninstall_subkey, KEY_READ).unwrap().is_some());
        assert_eq!(reg_read_sz_hkcu(&uninstall_subkey, "DisplayName").as_deref(), Some(APP_NAME));
        assert_eq!(reg_read_sz_hkcu(&uninstall_subkey, "DisplayVersion").as_deref(), Some("0.51.0"));
        assert_eq!(reg_read_dword_hkcu(&uninstall_subkey, "NoModify"), Some(1));

        let install_again = install(&install_opts).unwrap();
        assert!(install_again.copied_binary || same_path(&install_again.installed_exe, &installed.installed_exe));

        let uninstall_opts = UninstallOptions {
            install_dir: install_dir.clone(),
            data_dir: Some(data_dir.clone()),
            start_menu_dir: Some(start_menu),
            desktop_dir: Some(desktop),
            uninstall_subkey: uninstall_subkey.clone(),
            run_subkey: run_subkey.clone(),
            notify_shell: false,
            schedule_self_delete: false,
        };

        let removed = uninstall(&uninstall_opts).unwrap();
        assert!(removed.removed_exe);
        assert!(removed.removed_start_menu_shortcut);
        assert!(removed.removed_desktop_shortcut);
        assert!(removed.removed_uninstall_entry);
        assert!(removed.removed_autostart);
        assert!(!removed.taskbar_restored);

        assert!(!installed.installed_exe.exists());
        assert!(!install_dir.exists());
        assert!(!start_lnk.exists());
        assert!(!desktop_lnk.exists());
        assert!(!is_autostart_enabled_at(&run_subkey, AUTOSTART_VALUE));
        assert!(reg_open_hkcu(&uninstall_subkey, KEY_READ).unwrap().is_none());
        assert_eq!(fs::read(&user_data_file).unwrap(), b"{\"language\":\"uk\"}");
    }

    #[test]
    fn install_same_path_skips_copy_and_uninstall_keeps_unrelated_shortcut() {
        let root = TempDir::new("samepath");
        let install_dir = root.path().join("Programs").join("EchoAide");
        let exe = install_dir.join(EXE_NAME);
        let other_exe = root.path().join("OtherApp.exe");
        let start_menu = root.path().join("StartMenu");

        fs::create_dir_all(&install_dir).unwrap();
        fs::write(&exe, b"binary").unwrap();
        fs::write(&other_exe, b"other").unwrap();

        assert!(!copy_exe_atomic(&exe, &exe).unwrap());

        let unrelated_lnk = start_menu.join(SHORTCUT_NAME);
        create_shortcut(&unrelated_lnk, &other_exe, root.path(), "Other", "").unwrap();
        assert!(!remove_shortcut_if_points_to(&unrelated_lnk, &exe).unwrap());
        assert!(unrelated_lnk.is_file());
    }
}
