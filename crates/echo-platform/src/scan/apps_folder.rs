//! Packaged and desktop apps as the Start menu lists them: `shell:AppsFolder` enumeration.
//! Replaces the Go `Get-StartApps` PowerShell call (no process spawn, ~100 ms instead of seconds).

use windows::core::{Interface, GUID};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, SHGetKnownFolderItem,
    KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};

/// PKEY_AppUserModel_ID: {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5.
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY =
    PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

fn take(p: windows::core::PWSTR) -> String {
    // SAFETY: the shell allocates the string with CoTaskMemAlloc; we copy and free it once.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

fn enumerate() -> windows::core::Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    // SAFETY: plain COM calls on interfaces we own; strings are freed by `take`.
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let en: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut batch: [Option<IShellItem>; 32] = Default::default();
            let mut got = 0u32;
            let _ = en.Next(&mut batch, Some(&mut got));
            if got == 0 {
                break;
            }
            for item in batch.iter().take(got as usize).flatten() {
                let Ok(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else { continue };
                let name = take(name);
                // The parsing name is what Get-StartApps reports; AUMID is the fallback.
                let id = item
                    .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                    .or_else(|_| item.cast::<IShellItem2>()?.GetString(&PKEY_APP_USER_MODEL_ID))
                    .map(take)
                    .unwrap_or_default();
                if !name.is_empty() && !id.is_empty() {
                    out.push((name, id));
                }
            }
        }
    }
    Ok(out)
}

/// `(display name, AppUserModelID)`. Runs on its own COM apartment so callers need no setup.
pub fn apps_folder() -> Vec<(String, String)> {
    std::thread::scope(|s| {
        s.spawn(|| {
            // SAFETY: balanced with CoUninitialize below, on the same thread.
            let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let r = enumerate().unwrap_or_default();
            if init.is_ok() {
                // SAFETY: init succeeded on this thread.
                unsafe { CoUninitialize() };
            }
            r
        })
        .join()
        .unwrap_or_default()
    })
}
