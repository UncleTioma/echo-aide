//! The system "Save as" dialog. It is modal and runs its own message loop, so call it from a
//! worker thread, never from the UI loop.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::{
    core::{Result, HSTRING, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog,
            FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    },
};

static OPEN: AtomicUsize = AtomicUsize::new(0);

/// One of Echo's file dialogs is on screen.
pub fn any_open() -> bool {
    OPEN.load(Ordering::SeqCst) > 0
}

/// Counts a dialog while it runs.
pub(crate) struct Open;

impl Open {
    pub(crate) fn start() -> Self {
        OPEN.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Asks where to save `name`. `filters` are (label, extension) pairs, the first is the default.
/// `None` when the user cancels, the dialog fails, or under `ECHO_TEST`.
pub fn pick_save_path(name: &str, filters: &[(&str, &str)]) -> Option<PathBuf> {
    if crate::quiet::quiet() {
        return None;
    }
    let _open = Open::start();
    // SAFETY: COM is initialised for this thread and released after the dialog is gone.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let path = show(name, filters).ok();
        if init.is_ok() {
            CoUninitialize();
        }
        path
    }
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn show(name: &str, filters: &[(&str, &str)]) -> Result<PathBuf> {
    let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
    let texts: Vec<(HSTRING, HSTRING)> =
        filters.iter().map(|(label, ext)| (HSTRING::from(*label), HSTRING::from(format!("*.{ext}")))).collect();
    let specs: Vec<COMDLG_FILTERSPEC> = texts
        .iter()
        .map(|(label, spec)| COMDLG_FILTERSPEC { pszName: PCWSTR(label.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) })
        .collect();
    dialog.SetFileTypes(&specs)?;
    if let Some((_, ext)) = filters.first() {
        dialog.SetDefaultExtension(&HSTRING::from(*ext))?;
    }
    dialog.SetFileName(&HSTRING::from(name))?;
    dialog.Show(None)?;
    let chosen = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = chosen.to_string().map(PathBuf::from);
    CoTaskMemFree(Some(chosen.0.cast_const().cast()));
    path.map_err(|_| windows::core::Error::from_thread())
}

/// Asks for files to open. Empty when cancelled or under `ECHO_TEST`; worker threads only.
pub fn pick_open_paths() -> Vec<PathBuf> {
    if crate::quiet::quiet() {
        return Vec::new();
    }
    let _open = Open::start();
    // SAFETY: COM is initialised for this thread and released after the dialog is gone.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let paths = show_open().unwrap_or_default();
        if init.is_ok() {
            CoUninitialize();
        }
        paths
    }
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn show_open() -> Result<Vec<PathBuf>> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    dialog.SetOptions(dialog.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FORCEFILESYSTEM)?;
    dialog.Show(None)?;
    let items = dialog.GetResults()?;
    let mut paths = Vec::new();
    for i in 0..items.GetCount()? {
        let chosen = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
        if let Ok(path) = chosen.to_string() {
            paths.push(PathBuf::from(path));
        }
        CoTaskMemFree(Some(chosen.0.cast_const().cast()));
    }
    Ok(paths)
}

/// Asks for a folder. `None` when cancelled, failed, or under `ECHO_TEST`; worker threads only.
pub fn pick_folder() -> Option<PathBuf> {
    if crate::quiet::quiet() {
        return None;
    }
    let _open = Open::start();
    // SAFETY: COM is initialised for this thread and released after the dialog is gone.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let path = show_folder().ok();
        if init.is_ok() {
            CoUninitialize();
        }
        path
    }
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn show_folder() -> Result<PathBuf> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
    dialog.Show(None)?;
    let chosen = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = chosen.to_string().map(PathBuf::from);
    CoTaskMemFree(Some(chosen.0.cast_const().cast()));
    path.map_err(|_| windows::core::Error::from_thread())
}
