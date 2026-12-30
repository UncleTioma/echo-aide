//! Echo's own notification-area icon with its menu, present in every mode: without the bar it is
//! the way to Settings and Exit. Lives on the UI thread; the menu posts ordinary events.

use std::cell::RefCell;
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, GetCursorPos, GetSystemMetrics, PostMessageW, RegisterClassExW, RegisterWindowMessageW,
    SetForegroundWindow, TrackPopupMenu, HICON, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSGFLT_ALLOW, SM_CXSMICON, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_NULL, WNDCLASSEXW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};

const ICON: &[u8] = include_bytes!("../assets/echo.ico");
const CALLBACK: u32 = WM_APP + 7;
const OPEN: usize = 1;
const SETTINGS: usize = 2;
const EXIT: usize = 3;
const UPDATE: usize = 4;

struct State {
    /// Open, settings, exit.
    labels: [String; 3],
    /// The row that opens the update card, while there is an update.
    update: Option<String>,
    icon: HICON,
    created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub struct TrayIcon(HWND);

impl TrayIcon {
    pub fn new(labels: [String; 3]) -> Result<TrayIcon> {
        // SAFETY: registers a system-wide message by name.
        let created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let icon = load_icon()?;
        STATE.with(|s| *s.borrow_mut() = Some(State { labels, update: None, icon, created }));
        let class = w!("Echo.TrayIcon");
        // SAFETY: the class and window live on this thread; pointers outlive the calls.
        let hwnd = unsafe {
            let hinst = GetModuleHandleW(None)?;
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            // Top-level, not message-only: `TaskbarCreated` is broadcast.
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(hinst.into()),
                None,
            )?
        };
        // An elevated Echo would not hear of a new tray otherwise.
        // SAFETY: lets one shell message through to our own window.
        unsafe {
            let _ = ChangeWindowMessageFilterEx(hwnd, created, MSGFLT_ALLOW, None);
        }
        add(hwnd, icon);
        Ok(TrayIcon(hwnd))
    }

    /// The interface language may have changed, or there is an update now.
    pub fn set_labels(&self, labels: [String; 3], update: Option<String>) {
        STATE.with(|s| {
            if let Some(state) = s.borrow_mut().as_mut() {
                (state.labels, state.update) = (labels, update);
            }
        });
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        let data = data(self.0);
        // SAFETY: removes our own icon, window and icon handle.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
            let _ = DestroyWindow(self.0);
        }
        if let Some(state) = STATE.with(|s| s.borrow_mut().take()) {
            // SAFETY: created by `load_icon`, no longer shown.
            let _ = unsafe { DestroyIcon(state.icon) };
        }
    }
}

/// The offset and length of the image in an `.ico` file closest to `wanted` pixels, not smaller if possible.
fn pick(ico: &[u8], wanted: u32) -> Option<(usize, usize)> {
    let u32_at = |at: usize| Some(u32::from_le_bytes(ico.get(at..at + 4)?.try_into().ok()?) as usize);
    let count = usize::from(*ico.get(4)?);
    (0..count)
        .filter_map(|i| {
            let entry = 6 + 16 * i;
            let width = match *ico.get(entry)? {
                0 => 256,
                w => u32::from(w),
            };
            Some((width, u32_at(entry + 12)?, u32_at(entry + 8)?))
        })
        .min_by_key(|&(width, ..)| (width < wanted, width.abs_diff(wanted)))
        .map(|(_, offset, len)| (offset, len))
}

fn load_icon() -> Result<HICON> {
    // SAFETY: no pointers.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
    let image = pick(ICON, size as u32).and_then(|(at, len)| ICON.get(at..at + len)).ok_or_else(Error::from_thread)?;
    // SAFETY: `image` is one icon image in resource format, as an .ico file stores it.
    unsafe { CreateIconFromResourceEx(image, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR) }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

fn add(hwnd: HWND, icon: HICON) {
    let mut d = data(hwnd);
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = CALLBACK;
    d.hIcon = icon;
    for (to, from) in d.szTip.iter_mut().zip("Echo".encode_utf16()) {
        *to = from;
    }
    d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    // SAFETY: `d` is a sized structure that lives for the calls.
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
            crate::warn!("tray icon: the notification area did not take it");
        }
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

fn menu(hwnd: HWND, labels: &[String; 3], update: Option<&String>) -> usize {
    // SAFETY: a menu of our own, destroyed before returning; the strings outlive `AppendMenuW`.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        let rows = update.map(|l| (UPDATE, l)).into_iter().chain([OPEN, SETTINGS, EXIT].into_iter().zip(labels));
        for (id, label) in rows {
            if id == EXIT {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            let text: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
            let _ = AppendMenuW(menu, MF_STRING, id, PCWSTR(text.as_ptr()));
            if id == UPDATE {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without the foreground the menu would not close on a click outside it.
        let _ = SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(menu, flags, at.x, at.y, None, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        picked.0 as usize
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use crate::uiloop::{self, Dialog, Event};
    if msg == CALLBACK {
        if matches!((lp.0 as u32) & 0xffff, WM_CONTEXTMENU | WM_LBUTTONUP) {
            // Copied out: the menu runs a message loop of its own.
            let labels = STATE.with(|s| s.borrow().as_ref().map(|s| (s.labels.clone(), s.update.clone())));
            match labels.map(|(l, u)| menu(hwnd, &l, u.as_ref())) {
                Some(OPEN) => uiloop::post(Event::ChatShow { anchor: None, toggle: false }),
                Some(SETTINGS) => uiloop::post(Event::OpenDialog(Dialog::Settings)),
                Some(UPDATE) => uiloop::post(Event::OpenDialog(Dialog::Update)),
                Some(EXIT) => crate::msgwin::request_quit(0),
                _ => {}
            }
        }
        return LRESULT(0);
    }
    let again = STATE.with(|s| s.borrow().as_ref().filter(|s| s.created == msg).map(|s| s.icon));
    if let Some(icon) = again {
        add(hwnd, icon);
    }
    // SAFETY: default handling of the same message.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_an_image_of_the_wanted_size_from_the_icon() {
        for size in [16, 20, 32, 48, 64] {
            let (at, len) = pick(ICON, size).unwrap();
            let image = &ICON[at..at + len];
            // A BITMAPINFOHEADER whose width is the icon size.
            assert_eq!(u32::from_le_bytes(image[4..8].try_into().unwrap()), size.min(48));
        }
    }
}
