//! System file/folder open dialogs for picking executables, folders and alias icon images.
//! Modal with its own message loop: call only from a worker thread, never on the UI thread.

use std::path::PathBuf;

use windows::{
    core::{Result, HSTRING, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::Shell::{
            Common::COMDLG_FILTERSPEC, FileOpenDialog, IFileOpenDialog, FILEOPENDIALOGOPTIONS,
            FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
        },
    },
};

pub fn pick_executable_file() -> Option<PathBuf> {
    pick_single(
        FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST,
        &[("Programs", "*.exe;*.bat;*.cmd;*.lnk"), ("All files", "*.*")],
    )
}

pub fn pick_folder() -> Option<PathBuf> {
    pick_single(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM, &[])
}

pub fn pick_image_file() -> Option<PathBuf> {
    pick_single(
        FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST,
        &[("Images", "*.png;*.jpg;*.jpeg;*.webp")],
    )
}

fn pick_single(options: FILEOPENDIALOGOPTIONS, filters: &[(&str, &str)]) -> Option<PathBuf> {
    if crate::quiet::quiet() {
        return None;
    }
    let _open = crate::save_dialog::Open::start();
    // SAFETY: COM is initialised for this worker thread and released after the dialog closes.
    unsafe {
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let path = show_single(options, filters).ok();
        if init.is_ok() {
            CoUninitialize();
        }
        path
    }
}

/// # Safety
/// COM must be initialised on this thread.
unsafe fn show_single(options: FILEOPENDIALOGOPTIONS, filters: &[(&str, &str)]) -> Result<PathBuf> {
    let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
    dialog.SetOptions(dialog.GetOptions()? | options)?;
    if !filters.is_empty() {
        let texts: Vec<(HSTRING, HSTRING)> =
            filters.iter().map(|(l, s)| (HSTRING::from(*l), HSTRING::from(*s))).collect();
        let specs: Vec<COMDLG_FILTERSPEC> = texts
            .iter()
            .map(|(l, s)| COMDLG_FILTERSPEC { pszName: PCWSTR(l.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) })
            .collect();
        dialog.SetFileTypes(&specs)?;
    }
    dialog.Show(None)?;
    let chosen = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
    let path = chosen.to_string().map(PathBuf::from);
    CoTaskMemFree(Some(chosen.0.cast_const().cast()));
    path.map_err(|_| windows::core::Error::from_thread())
}
