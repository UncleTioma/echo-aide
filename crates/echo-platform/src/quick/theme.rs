//! Windows light/dark mode.
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

pub fn dark() -> Option<bool> {
    let (mut light, mut size) = (0u32, 4u32);
    // SAFETY: a DWORD read into a DWORD-sized local.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    code.is_ok().then_some(light == 0)
}

pub fn set_dark(on: bool) -> Option<()> {
    if crate::quiet::quiet() {
        crate::quiet::blocked("theme", if on { "dark" } else { "light" }, "");
        return Some(());
    }
    let light = u32::from(!on);
    for name in [w!("SystemUsesLightTheme"), w!("AppsUseLightTheme")] {
        // SAFETY: writes one DWORD from a live local.
        let code =
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, KEY, name, REG_DWORD.0, Some((&raw const light).cast()), 4) };
        code.ok().ok()?;
    }
    let area = w!("ImmersiveColorSet");
    // SAFETY: the string is static; hung windows are skipped.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(area.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
    Some(())
}
