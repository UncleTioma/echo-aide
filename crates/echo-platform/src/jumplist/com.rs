//! Windows Shell COM helpers for reading `IApplicationDocumentLists` and resolving serialized `ShellLink` streams.

use super::parse::KnownFolderPrefix;
use crate::windows::{ensure_com, from_wide, pcwstr, wide};
use ::windows::core::{Interface, GUID, PWSTR};
use ::windows::Win32::Foundation::{HGLOBAL, PROPERTYKEY};
use ::windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use ::windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, PropVariantToStringAlloc};
use ::windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, IPersistStream, CLSCTX_INPROC_SERVER, STREAM_SEEK_SET,
};
use ::windows::Win32::UI::Shell::Common::{IObjectArray, ITEMIDLIST};
use ::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use ::windows::Win32::UI::Shell::{
    IApplicationDocumentLists, ILFree, IShellItem, IShellLinkW, SHGetNameFromIDList, ShellLink, ADLT_FREQUENT,
    ADLT_RECENT, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
};
use echo_core::app_menu::JumpListItem;
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::PathBuf;

fn clsid_app_doc_lists() -> GUID {
    GUID::from_u128(0x86BEC222_30F2_47E0_9F25_60D11CD75C28)
}

fn pkey_title() -> PROPERTYKEY {
    PROPERTYKEY { fmtid: GUID::from_u128(0xF29F_85E0_4FF9_1068_AB91_0800_2B27_B3D9), pid: 2 }
}

pub(crate) fn known_folders() -> Vec<KnownFolderPrefix> {
    let mut out = Vec::new();
    let mut add = |guid: &str, env: &str, sub: &[&str]| {
        let Some(base) = std::env::var_os(env).filter(|v| !v.is_empty()) else {
            return;
        };
        let mut p = PathBuf::from(base);
        for part in sub {
            p.push(part);
        }
        out.push(KnownFolderPrefix { guid: guid.into(), path: p.to_string_lossy().into_owned() });
    };
    add("{6D809377-6AF0-444B-8957-A3773F02200E}", "ProgramFiles", &[]);
    add("{6D809377-6AF0-444B-8957-A3773F02200E}", "ProgramW6432", &[]);
    add("{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", "ProgramFiles(x86)", &[]);
    add("{6365D5A7-0F0D-45E5-87F6-0DA56B6A4F7D}", "CommonProgramFiles", &[]);
    add("{DE974D24-D9C6-4D3E-BF91-F4455120B917}", "CommonProgramFiles(x86)", &[]);
    add("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", "SystemRoot", &["System32"]);
    add("{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}", "SystemRoot", &["SysWOW64"]);
    add("{F38BF404-1D43-42F2-9305-67DE0B28FC23}", "SystemRoot", &[]);
    add("{5CD7AEE2-2219-4A67-B85D-6C9CE15660CB}", "LOCALAPPDATA", &["Programs"]);
    add("{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}", "LOCALAPPDATA", &[]);
    add("{3EB685DB-65F9-4CF6-A03A-E3EF65729F3D}", "APPDATA", &[]);
    add("{5E6C858F-0E22-4760-9AFE-EA3317B67173}", "USERPROFILE", &[]);
    add("{62AB5D82-FDC1-4DC3-A9DD-070D1D495D97}", "ProgramData", &[]);
    out
}

fn take_pwstr(p: PWSTR) -> String {
    // SAFETY: `p` is a NUL-terminated UTF-16 string allocated with CoTaskMemAlloc.
    let s = unsafe { p.to_string() }.unwrap_or_default();
    // SAFETY: `p` was allocated by the Shell with CoTaskMemAlloc.
    unsafe { CoTaskMemFree(Some(p.0.cast::<c_void>())) };
    s.trim().to_string()
}

fn shell_item_name(item: &IShellItem, sigdn: SIGDN) -> String {
    // SAFETY: `item` is a valid COM object on this apartment thread.
    match unsafe { item.GetDisplayName(sigdn) } {
        Ok(p) => take_pwstr(p),
        Err(_) => String::new(),
    }
}

fn shell_link_idlist_target(link: &IShellLinkW) -> (String, String) {
    // SAFETY: `link` is a valid COM object; returned PIDL is freed via `ILFree`.
    let Ok(pidl): Result<*mut ITEMIDLIST, _> = (unsafe { link.GetIDList() }) else {
        return (String::new(), String::new());
    };
    if pidl.is_null() {
        return (String::new(), String::new());
    }
    let mut target = String::new();
    for sigdn in [SIGDN_FILESYSPATH, SIGDN_DESKTOPABSOLUTEPARSING] {
        // SAFETY: `pidl` is valid until `ILFree` below.
        if let Ok(p) = unsafe { SHGetNameFromIDList(pidl.cast_const(), sigdn) } {
            let s = take_pwstr(p);
            if !s.is_empty() {
                target = s;
                break;
            }
        }
    }
    // SAFETY: `pidl` is valid until `ILFree` below.
    let label =
        unsafe { SHGetNameFromIDList(pidl.cast_const(), SIGDN_NORMALDISPLAY) }.map(take_pwstr).unwrap_or_default();
    // SAFETY: `pidl` was allocated by `IShellLinkW::GetIDList`.
    unsafe { ILFree(Some(pidl.cast_const())) };
    (target, label)
}

fn shell_link_to_item(link: &IShellLinkW) -> JumpListItem {
    let mut item = JumpListItem::default();
    let mut buf = [0u16; 1024];
    let mut fd = WIN32_FIND_DATAW::default();
    // SAFETY: all slices and pointers are valid for each COM call.
    unsafe {
        if link.GetPath(&mut buf, &mut fd, 0).is_ok() {
            item.target = from_wide(&buf).trim().to_string();
        }
        buf.fill(0);
        if link.GetArguments(&mut buf).is_ok() {
            item.args = from_wide(&buf).trim().to_string();
        }
        buf.fill(0);
        if link.GetWorkingDirectory(&mut buf).is_ok() {
            item.work_dir = from_wide(&buf).trim().to_string();
        }
        buf.fill(0);
        let mut idx = 0i32;
        if link.GetIconLocation(&mut buf, &mut idx).is_ok() {
            item.icon_path = from_wide(&buf).trim().to_string();
            item.icon_index = idx;
        }
        if let Ok(store) = link.cast::<IPropertyStore>() {
            if let Ok(v) = store.GetValue(&pkey_title()) {
                if let Ok(p) = PropVariantToStringAlloc(&v) {
                    item.label = take_pwstr(p);
                }
            }
        }
        if item.target.is_empty() {
            let (t, l) = shell_link_idlist_target(link);
            item.target = t;
            if item.label.is_empty() {
                item.label = l;
            }
        }
        if item.label.is_empty() {
            buf.fill(0);
            if link.GetDescription(&mut buf).is_ok() {
                item.label = from_wide(&buf).trim().to_string();
            }
        }
    }
    if item.label.is_empty() && !item.target.is_empty() {
        item.label = item.target.rsplit(['\\', '/']).next().unwrap_or(&item.target).to_string();
    }
    item
}

/// Resolves serialized `IShellLink` bytes using `CreateStreamOnHGlobal` + `IPersistStream::Load`.
pub(crate) fn resolve_shell_link_bytes(raw: &[u8]) -> Option<JumpListItem> {
    if raw.is_empty() || raw.len() > u32::MAX as usize {
        return None;
    }
    ensure_com();
    // SAFETY: COM is initialized; `raw` stays valid through `Write`.
    unsafe {
        let stm = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let mut written = 0u32;
        if stm.Write(raw.as_ptr().cast(), raw.len() as u32, Some(&mut written)).is_err() {
            return None;
        }
        stm.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let ps: IPersistStream = link.cast().ok()?;
        ps.Load(&stm).ok()?;
        let item = shell_link_to_item(&link);
        (!item.target.is_empty()).then_some(item)
    }
}

/// Reads frequent and recent items registered via `IApplicationDocumentLists` for `aumid`.
pub(crate) fn read_app_doc_lists(aumid: &str, max_total: usize) -> Vec<JumpListItem> {
    if aumid.trim().is_empty() || max_total == 0 {
        return Vec::new();
    }
    ensure_com();
    let app_id = wide(aumid);
    // SAFETY: COM is initialized; `app_id` outlives `SetAppID`.
    let adl: IApplicationDocumentLists =
        match unsafe { CoCreateInstance(&clsid_app_doc_lists(), None, CLSCTX_INPROC_SERVER) } {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        };
    // SAFETY: `app_id` is NUL-terminated.
    if unsafe { adl.SetAppID(pcwstr(&app_id)) }.is_err() {
        return Vec::new();
    }

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (list_type, category) in [(ADLT_FREQUENT, "Frequent"), (ADLT_RECENT, "Recent")] {
        // SAFETY: `adl` is valid on this apartment thread.
        let Ok(arr) = (unsafe { adl.GetList::<IObjectArray>(list_type, max_total as u32) }) else {
            continue;
        };
        // SAFETY: valid `IObjectArray`.
        let count = unsafe { arr.GetCount() }.unwrap_or(0);
        for i in 0..count {
            if out.len() >= max_total {
                break;
            }
            let mut entry = JumpListItem::default();
            // SAFETY: querying each item as IShellItem or IShellLinkW.
            if let Ok(item) = unsafe { arr.GetAt::<IShellItem>(i) } {
                entry.label = shell_item_name(&item, SIGDN_NORMALDISPLAY);
                entry.target = shell_item_name(&item, SIGDN_FILESYSPATH);
                if entry.target.is_empty() {
                    entry.target = shell_item_name(&item, SIGDN_DESKTOPABSOLUTEPARSING);
                }
            } else if let Ok(link) = unsafe { arr.GetAt::<IShellLinkW>(i) } {
                entry = shell_link_to_item(&link);
            }
            if entry.target.is_empty() {
                continue;
            }
            if entry.label.is_empty() {
                entry.label = entry.target.rsplit(['\\', '/']).next().unwrap_or(&entry.target).to_string();
            }
            if !seen.insert((entry.target.to_lowercase(), entry.args.clone())) {
                continue;
            }
            entry.category = category.to_string();
            out.push(entry);
        }
    }
    out
}
