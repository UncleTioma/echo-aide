//! A window, with or without a caption, that shows one immediate-mode page (settings, setup wizard).
//! It repaints only on input or when the page says something changed.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
};

use super::canvas::{replay, PainterCanvas};
use super::chat::{view::paint_tooltip, MeasureCanvas, Widths};
use echo_core::keys::{MOD_ALT, MOD_CTRL, MOD_SHIFT, MOD_WIN};
use echo_gfx::{
    windows::{
        core::{w, Result, BOOL, PCWSTR},
        Win32::{
            Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
            Graphics::{
                Dwm::{
                    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
                },
                Gdi::{MonitorFromWindow, ScreenToClient, MONITOR_DEFAULTTONEAREST},
            },
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow},
                Input::KeyboardAndMouse::*,
                WindowsAndMessaging::*,
            },
        },
    },
    Gfx, Surface, WindowTarget,
};
use echo_platform::{
    monitors::Monitor,
    uiloop::{self, Event},
    warn,
};
use echo_ui::{Button, Input, Key, KeyPress, Mods, Point, RecordingCanvas, Rect, Session, Theme, Ui};
use windows_numerics::Vector2;

/// What a window shows. All coordinates are logical px.
pub trait Page {
    fn title(&self) -> String;
    /// May change with the content; the window follows.
    fn size(&self) -> (f32, f32);
    /// How tall a window the screen has room for; a taller page scrolls.
    fn set_max_height(&mut self, _height: f32) {}
    fn theme(&self) -> Theme;
    /// Draws and reacts to this frame's clicks and keys.
    fn view(&mut self, ui: &mut Ui<'_, ()>);
    /// True while a hotkey field waits for keys: they come to [`Page::key`] untouched.
    fn capturing(&self) -> bool {
        false
    }
    fn key(&mut self, _vk: u16, _mods: u8) {}
    /// The window lost the keyboard.
    fn blur(&mut self) {}
    /// Picks up background results; true if the picture changed.
    fn poll(&mut self) -> bool {
        false
    }
    /// The keyboard moved to `rect`: scroll it into view. True if anything moved.
    fn reveal(&mut self, _rect: Rect) -> bool {
        false
    }
    fn wants_close(&self) -> bool {
        false
    }
    /// Stays on top and never takes the focus (a notice the user did not ask for).
    fn quiet(&self) -> bool {
        false
    }
    /// When the window wants to be polled again, while something in it moves on its own.
    fn wake(&self) -> Option<std::time::Duration> {
        None
    }
    /// The page draws its own close button and the window has no caption.
    fn frameless(&self) -> bool {
        false
    }
    /// The part of a frameless window that moves it, except for the controls in it.
    fn drag_zone(&self) -> Rect {
        Rect::default()
    }
    /// The window is going away: keep what was typed, stop background work.
    fn close(&mut self) {}
}

enum WindowEvent {
    Input(Input),
    Raw(u16, u8),
    Leave,
    Blur,
    Close,
    /// The new DPI, and where a frameless window has to go with it.
    Dpi(u32, Option<(i32, i32)>),
    /// Moved by the user, or back from the taskbar: the screen may have another height.
    Placed,
}

/// What the window procedure of a frameless window needs to know, in physical px.
#[derive(Default)]
struct Outline {
    size: (i32, i32),
    zone: RECT,
    holes: Vec<RECT>,
    /// Inside Windows' move loop, where the app's own loop gets no turn.
    moving: bool,
}

thread_local! {
    static EVENTS: RefCell<VecDeque<(isize, WindowEvent)>> = const { RefCell::new(VecDeque::new()) };
    static HIGH_SURROGATE: RefCell<Option<u16>> = const { RefCell::new(None) };
    static OUTLINES: RefCell<HashMap<isize, Outline>> = RefCell::default();
}

fn outline<T: Default>(hwnd: HWND, f: impl FnOnce(&mut Outline) -> T) -> T {
    OUTLINES.with_borrow_mut(|all| all.get_mut(&(hwnd.0 as isize)).map(f).unwrap_or_default())
}

/// Whether a press at `p` moves the window: inside `zone` and on none of its controls.
pub(crate) fn drags(p: POINT, zone: &RECT, holes: &[RECT]) -> bool {
    let inside = |r: &RECT| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    inside(zone) && !holes.iter().any(inside)
}

pub(crate) fn px_rect(r: Rect, scale: f32) -> RECT {
    let px = |v: f32| (v * scale) as i32;
    RECT { left: px(r.x), top: px(r.y), right: px(r.right()), bottom: px(r.bottom()) }
}

/// Asks for the rounded corners, border and shadow of Windows 11. False on Windows 10.
pub(crate) fn round_corners(hwnd: HWND) -> bool {
    // SAFETY: the preference is one enum value; older Windows rejects it harmlessly.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            std::ptr::from_ref(&DWMWCP_ROUND).cast(),
            std::mem::size_of_val(&DWMWCP_ROUND) as u32,
        )
    }
    .is_ok()
}

fn post(hwnd: HWND, event: WindowEvent) {
    EVENTS.with(|q| q.borrow_mut().push_back((hwnd.0 as isize, event)));
    // Only wakes the loop; the app looks at the windows in every update.
    uiloop::post(Event::DialogInput);
}

fn held(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: reads the current thread's key state only.
    unsafe { GetKeyState(i32::from(vk.0)) < 0 }
}

fn mods() -> Mods {
    Mods { shift: held(VK_SHIFT), ctrl: held(VK_CONTROL), alt: held(VK_MENU) }
}

fn mod_bits() -> u8 {
    let m = mods();
    let win = held(VK_LWIN) || held(VK_RWIN);
    (if win { MOD_WIN } else { 0 })
        | (if m.ctrl { MOD_CTRL } else { 0 })
        | (if m.alt { MOD_ALT } else { 0 })
        | (if m.shift { MOD_SHIFT } else { 0 })
}

pub(crate) fn map_key(vk: u16) -> Option<Key> {
    Some(match vk {
        0x1b => Key::Escape,
        0x09 => Key::Tab,
        0x0d => Key::Enter,
        0x20 => Key::Space,
        0x26 => Key::Up,
        0x28 => Key::Down,
        0x25 => Key::Left,
        0x27 => Key::Right,
        0x24 => Key::Home,
        0x23 => Key::End,
        0x08 => Key::Backspace,
        0x2e => Key::Delete,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x41..=0x5a => Key::Char(char::from(vk as u8)),
        _ => return None,
    })
}

fn point(lp: LPARAM) -> Point {
    Point::new((lp.0 as i16) as f32, ((lp.0 >> 16) as i16) as f32)
}

/// True while the window is being created too, when nothing else is known about it yet.
fn is_frameless(hwnd: HWND) -> bool {
    // SAFETY: reads the style of our own window.
    unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_POPUP.0 != 0 }
}

/// What a frameless window does differently; `None`: like any other.
fn frameless_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        // All of the window is ours to draw.
        WM_NCCALCSIZE if wp.0 != 0 => return Some(LRESULT(0)),
        WM_NCHITTEST => {
            let mut p = POINT { x: i32::from(lp.0 as i16), y: i32::from((lp.0 >> 16) as i16) };
            // SAFETY: valid out pointer for our own window.
            let _ = unsafe { ScreenToClient(hwnd, &mut p) };
            let drag = outline(hwnd, |o| drags(p, &o.zone, &o.holes));
            return Some(LRESULT(if drag { HTCAPTION } else { HTCLIENT } as isize));
        }
        // The frame that gives the shadow also lets Windows snap and size the window.
        WM_GETMINMAXINFO => {
            let (w, h) = outline(hwnd, |o| o.size);
            if w > 0 && h > 0 {
                // SAFETY: for WM_GETMINMAXINFO lparam points at a writable MINMAXINFO.
                let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
                (info.ptMinTrackSize, info.ptMaxTrackSize) = (POINT { x: w, y: h }, POINT { x: w, y: h });
                return Some(LRESULT(0));
            }
        }
        WM_ENTERSIZEMOVE => outline(hwnd, |o| o.moving = true),
        WM_EXITSIZEMOVE => {
            outline(hwnd, |o| o.moving = false);
            post(hwnd, WindowEvent::Placed);
        }
        WM_SIZE if wp.0 == SIZE_RESTORED as usize => post(hwnd, WindowEvent::Placed),
        WM_DPICHANGED => {
            // SAFETY: for WM_DPICHANGED lparam points at the suggested window rectangle.
            let r = unsafe { *(lp.0 as *const RECT) };
            post(hwnd, WindowEvent::Dpi((wp.0 & 0xffff) as u32, Some((r.left, r.top))));
            // Dragged to another screen: size and picture change together, before the mouse is let go.
            if outline(hwnd, |o| o.moving) {
                uiloop::pump();
            }
            return Some(LRESULT(0));
        }
        _ => {}
    }
    None
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if is_frameless(hwnd) {
        if let Some(result) = frameless_proc(hwnd, msg, wp, lp) {
            return result;
        }
    }
    match msg {
        WM_GETOBJECT => {
            if let Some(result) = crate::shell::uia::get_object(hwnd, wp, lp) {
                return result;
            }
        }
        WM_DESTROY => crate::shell::uia::remove(hwnd),
        WM_CLOSE => {
            post(hwnd, WindowEvent::Close);
            return LRESULT(0);
        }
        WM_ACTIVATE if wp.0 & 0xffff == WA_INACTIVE as usize => post(hwnd, WindowEvent::Blur),
        WM_DPICHANGED => {
            // SAFETY: for WM_DPICHANGED lparam points at the suggested window rectangle.
            unsafe {
                let r = *(lp.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            post(hwnd, WindowEvent::Dpi((wp.0 & 0xffff) as u32, None));
            return LRESULT(0);
        }
        // Alt and Alt+Space must not open the window menu: they are hotkeys being typed.
        WM_SYSCOMMAND if wp.0 & 0xfff0 == SC_KEYMENU as usize => return LRESULT(0),
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wp.0 as u16;
            post(hwnd, WindowEvent::Raw(vk, mod_bits()));
            if msg == WM_KEYDOWN {
                if let Some(key) = map_key(vk) {
                    let mut input = Input::default().with_key(KeyPress { key, mods: mods() });
                    if key == Key::Char('V') && mods().ctrl {
                        input.paste = echo_platform::screen::get_clipboard_text().ok().flatten();
                    }
                    post(hwnd, WindowEvent::Input(input));
                }
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            let text = HIGH_SURROGATE.with(|pending| {
                let mut pending = pending.borrow_mut();
                if (0xd800..=0xdbff).contains(&unit) {
                    *pending = Some(unit);
                    return None;
                }
                let units = pending.take().map_or_else(|| vec![unit], |high| vec![high, unit]);
                Some(String::from_utf16_lossy(&units))
            });
            if let Some(text) = text.filter(|s| !s.chars().any(char::is_control)) {
                post(hwnd, WindowEvent::Input(Input::default().with_text(&text)));
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
            let input = Input::at(point(lp));
            // SAFETY: capture and leave tracking of our own window.
            unsafe {
                match msg {
                    WM_LBUTTONDOWN => {
                        SetCapture(hwnd);
                    }
                    WM_LBUTTONUP => {
                        let _ = ReleaseCapture();
                    }
                    _ => {
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut track);
                    }
                }
            }
            post(
                hwnd,
                WindowEvent::Input(match msg {
                    WM_LBUTTONDOWN => input.press(Button::Left),
                    WM_LBUTTONUP => input.release(Button::Left),
                    _ if wp.0 & 1 != 0 => input.hold(Button::Left),
                    _ => input,
                }),
            );
        }
        // WM_MOUSELEAVE
        0x02a3 => post(hwnd, WindowEvent::Leave),
        WM_MOUSEWHEEL => {
            // The pointer of the last move still holds; positive means "scroll down" for the views.
            post(hwnd, WindowEvent::Input(Input::default().with_wheel(0.0, wheel_notches(wp.0))));
        }
        _ => {}
    }
    // SAFETY: forwards messages not consumed above to the standard window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// `WM_MOUSEWHEEL`'s wParam as echo-ui notches: positive scrolls towards the end of the content.
pub(crate) fn wheel_notches(wparam: usize) -> f32 {
    -f32::from((wparam >> 16) as i16) / 120.0
}

const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);
/// Like the chat window: the frame is only there for the shadow, border and corners.
const FRAMELESS: WINDOW_STYLE = WINDOW_STYLE(WS_POPUP.0 | WS_THICKFRAME.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);

/// Echo's icon from the exe (`build.rs` puts it there under 1); none in test binaries.
pub(crate) fn app_icon(instance: HINSTANCE) -> HICON {
    // SAFETY: a numeric resource name; the shared icon is never freed.
    unsafe { LoadIconW(Some(instance), PCWSTR(std::ptr::without_provenance(1))) }.unwrap_or_default()
}

pub struct Host<P: Page> {
    surface: Option<Surface>,
    target: WindowTarget,
    hwnd: HWND,
    pub page: P,
    session: Session<()>,
    ops: Vec<echo_ui::DrawOp>,
    widths: Widths,
    scale: f32,
    /// The client size the window was last given.
    size: (f32, f32),
    pointer: Option<Point>,
    started: std::time::Instant,
    dirty: bool,
    animating: bool,
    frameless: bool,
    /// Windows draws no border around the frameless window, so the picture has one.
    bordered: bool,
    /// Where Windows wants the window after a change of scale.
    place: Option<(i32, i32)>,
}

/// Logical height a window's content can have on `monitor`, its caption and frame left out.
fn room(monitor: &Monitor, scale: f32, frameless: bool) -> f32 {
    let around = if frameless { 16.0 } else { 44.0 };
    (monitor.work.height() as f32 / scale - around).max(200.0)
}

/// The window around a page of this size, in physical px.
fn outer(w: f32, h: f32, scale: f32, dpi: u32, frameless: bool) -> Result<(i32, i32)> {
    let (cw, ch) = echo_gfx::metrics::surface_px(w, h, scale);
    let mut frame = RECT { left: 0, top: 0, right: cw as i32, bottom: ch as i32 };
    if !frameless {
        // SAFETY: a valid out rectangle.
        unsafe { AdjustWindowRectExForDpi(&mut frame, STYLE, false, WS_EX_NOREDIRECTIONBITMAP, dpi)? };
    }
    Ok((frame.right - frame.left, frame.bottom - frame.top))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

impl<P: Page> Host<P> {
    pub fn new(gfx: &Gfx, mut page: P, monitor: Monitor) -> Result<Self> {
        let scale = echo_gfx::metrics::dpi_scale(monitor.dpi);
        let frameless = page.frameless();
        page.set_max_height(room(&monitor, scale, frameless));
        let (w, h) = page.size();
        let (outer_w, outer_h) = outer(w, h, scale, monitor.dpi, frameless)?;
        let (style, ex_style) = if frameless { (FRAMELESS, WS_EX_APPWINDOW) } else { (STYLE, WINDOW_EX_STYLE(0)) };
        let title = wide(&page.title());
        // SAFETY: static class; the window is owned and destroyed by this thread.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                hIcon: app_icon(instance.into()),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                lpszClassName: w!("Echo.Dialog"),
                ..Default::default()
            });
            let x = monitor.work.left + (monitor.work.width() - outer_w) / 2;
            let y = monitor.work.top + ((monitor.work.height() - outer_h) / 2).max(0);
            CreateWindowExW(
                ex_style | WS_EX_NOREDIRECTIONBITMAP,
                w!("Echo.Dialog"),
                PCWSTR(title.as_ptr()),
                style,
                x,
                y,
                outer_w,
                outer_h,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let target = WindowTarget::new(gfx, hwnd, false)?;
        if frameless {
            let known = Outline { size: (outer_w, outer_h), ..Outline::default() };
            OUTLINES.with_borrow_mut(|all| all.insert(hwnd.0 as isize, known));
            // SAFETY: takes what this window cannot do out of its own menu.
            unsafe {
                let menu = GetSystemMenu(hwnd, false);
                for command in [SC_SIZE, SC_MAXIMIZE] {
                    let _ = DeleteMenu(menu, command, MF_BYCOMMAND);
                }
            }
        }
        let mut host = Self {
            surface: None,
            target,
            hwnd,
            page,
            session: Session::new(),
            ops: Vec::new(),
            widths: Widths::new(),
            scale,
            size: (w, h),
            pointer: None,
            started: std::time::Instant::now(),
            dirty: false,
            animating: false,
            frameless,
            bordered: frameless && !round_corners(hwnd),
            place: None,
        };
        host.paint(gfx, Input::default())?;
        // ECHO_TEST keeps the user's focus.
        let quiet = std::env::var_os("ECHO_TEST").is_some() || host.page.quiet();
        // SAFETY: our own window.
        unsafe {
            if host.page.quiet() {
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                let _ = SetWindowPos(host.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            }
            let _ = ShowWindow(host.hwnd, if quiet { SW_SHOWNOACTIVATE } else { SW_SHOW });
            if !quiet {
                let _ = SetForegroundWindow(host.hwnd);
            }
        }
        Ok(host)
    }

    #[cfg(test)]
    pub(crate) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn focus(&self) {
        // SAFETY: our own window.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Handles queued input and repaints. `false`: the window is done and can be dropped.
    pub fn update(&mut self, gfx: &Gfx) -> bool {
        let id = self.hwnd.0 as isize;
        let mine: Vec<_> = EVENTS.with(|q| {
            let mut q = q.borrow_mut();
            let (mine, rest): (VecDeque<_>, VecDeque<_>) = q.drain(..).partition(|(h, _)| *h == id);
            *q = rest;
            mine.into_iter().map(|(_, e)| e).collect()
        });
        if self.page.poll() {
            self.dirty = true;
        }
        let tip = self.session.tooltip.next_deadline().filter(|_| self.frameless);
        self.dirty |= tip.is_some_and(|at| at <= self.started.elapsed().as_millis() as u64);
        let mut swallow = false;
        for event in mine {
            match event {
                WindowEvent::Close => return self.finish(),
                WindowEvent::Blur => {
                    self.page.blur();
                    self.dirty = true;
                }
                WindowEvent::Dpi(dpi, place) => {
                    self.scale = echo_gfx::metrics::dpi_scale(dpi);
                    self.fit_screen();
                    if place.is_some() {
                        // The same logical size is another physical one now.
                        self.place = place;
                        self.size = (0.0, 0.0);
                    }
                    self.surface = None;
                }
                WindowEvent::Placed => self.fit_screen(),
                WindowEvent::Leave => {
                    self.pointer = None;
                    self.dirty = true;
                }
                WindowEvent::Raw(vk, mods) => {
                    swallow = self.page.capturing();
                    if swallow {
                        self.page.key(vk, mods);
                        self.dirty = true;
                    }
                }
                WindowEvent::Input(input) => {
                    // The raw key was already given to the hotkey field.
                    if std::mem::take(&mut swallow) && !input.keys.is_empty() {
                        continue;
                    }
                    if let Err(e) = self.paint(gfx, input) {
                        warn!("window input: {e}");
                    }
                }
            }
        }
        if self.page.wants_close() {
            return self.finish();
        }
        if self.dirty || self.animating || self.surface.as_ref().is_some_and(|s| s.is_stale(gfx)) {
            if let Err(e) = self.paint(gfx, Input::default()) {
                warn!("window paint: {e}");
            }
        }
        echo_platform::keys::suspend(self.page.capturing());
        true
    }

    fn finish(&mut self) -> bool {
        self.page.close();
        echo_platform::keys::suspend(false);
        false
    }

    fn fit_screen(&mut self) {
        if let Some(m) = self.monitor() {
            self.page.set_max_height(room(&m, self.scale, self.frameless));
        }
        self.dirty = true;
    }

    /// Only a moving scroll list and a tooltip need a timer.
    pub fn next_wait(&self) -> Option<std::time::Duration> {
        use std::time::Duration;
        if self.animating {
            return Some(Duration::from_millis(16));
        }
        let tip = self.session.tooltip.next_deadline().filter(|_| self.frameless);
        let tip = tip.map(|at| Duration::from_millis(at + 1).saturating_sub(self.started.elapsed()));
        tip.into_iter().chain(self.page.wake()).min()
    }

    fn paint(&mut self, gfx: &Gfx, mut input: Input) -> Result<()> {
        self.dirty = false;
        // Messages without a position (keys, wheel, repaints) keep the last one.
        if let Some(p) = input.pointer {
            self.pointer = Some(Point::new(p.x / self.scale, p.y / self.scale));
        }
        input.pointer = self.pointer;
        input.time_ms = self.started.elapsed().as_millis() as u64;
        let theme = self.page.theme();
        let (mut w, mut h) = self.page.size();
        let mut bounds = Rect::new(0.0, 0.0, w, h);
        let events = self.session.step(&input);
        let keyboard = events.iter().any(|e| matches!(e, echo_ui::Event::FocusChanged { .. }));
        let mut canvas =
            MeasureCanvas { record: RecordingCanvas::new(), dwrite: gfx.dwrite(), widths: &mut self.widths };
        let page = &mut self.page;
        self.session.paint(&mut canvas, &theme, self.scale, &input, &events, bounds, |ui| page.view(ui));
        let mut again = !events.is_empty();
        if keyboard && self.session.interaction.focus_visible() {
            let focus = self.session.interaction.focus();
            if let Some(hit) = self.session.frame().hits.iter().find(|h| Some(h.id) == focus) {
                again |= self.page.reveal(hit.rect);
            }
        }
        // A click changes state after its widget was drawn: draw once more without the events. The same
        // when the page turned out to need another size.
        for _ in 0..3 {
            let size = self.page.size();
            if !std::mem::take(&mut again) && size == (w, h) {
                break;
            }
            (w, h) = size;
            bounds = Rect::new(0.0, 0.0, w, h);
            let theme = self.page.theme();
            let mut calm = Input::default().with_pointer(self.pointer);
            calm.time_ms = input.time_ms;
            canvas.record = RecordingCanvas::new();
            let page = &mut self.page;
            self.session.paint(&mut canvas, &theme, self.scale, &calm, &[], bounds, |ui| page.view(ui));
        }
        self.animating =
            self.session.frame().motions.iter().any(|m| matches!(m.kind, echo_ui::MotionKind::Scroll { .. }));
        let theme = self.page.theme();
        if self.bordered {
            echo_ui::Canvas::stroke_rrect(&mut canvas, bounds, 0.0, 1.0, theme.line);
        }
        if let (true, Some((_, text)), Some(at)) = (self.frameless, self.session.tooltip.visible(), self.pointer) {
            paint_tooltip(&mut canvas, &theme, at, (w, h), text);
        }
        let ops = canvas.record.ops;
        if self.frameless {
            let zone = self.page.drag_zone();
            let hits = &self.session.frame().hits;
            let shown = hits.iter().map(|h| h.clip.map_or(h.rect, |c| c.intersect(&h.rect)));
            let holes = shown.filter(|r| r.y < zone.bottom()).map(|r| px_rect(r, self.scale)).collect();
            outline(self.hwnd, |o| (o.zone, o.holes) = (px_rect(zone, self.scale), holes));
        }
        self.title_bar(theme.kind != echo_ui::ThemeKind::Light);
        if self.size != (w, h) {
            self.resize(w, h);
        }
        crate::shell::uia::publish(self.hwnd, &self.session, self.scale, "Echo");
        let size = echo_gfx::metrics::surface_px(w, h, self.scale);
        let fresh = self.surface.as_ref().is_none_or(|s| s.size_px() != size || s.is_stale(gfx));
        if !fresh && ops == self.ops {
            return Ok(());
        }
        self.ops = ops.clone();
        if fresh {
            self.surface = Some(Surface::new(gfx, w, h, self.scale)?);
        }
        let Some(surface) = &mut self.surface else { return Ok(()) };
        let bg = theme.popup_solid;
        surface.paint(gfx, move |p| {
            p.clear();
            p.fill_rounded_rect(
                echo_gfx::Rect::new(0.0, 0.0, w, h),
                0.0,
                echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0),
            )?;
            let mut c = PainterCanvas::new(p);
            replay(&ops, &mut c);
            c.error.map_or(Ok(()), Err)
        })?;
        if fresh {
            let visual = gfx.compositor().CreateSpriteVisual()?;
            visual.SetBrush(&surface.brush(gfx)?)?;
            visual.SetSize(Vector2 { X: size.0 as f32, Y: size.1 as f32 })?;
            let children = self.target.root().Children()?;
            children.RemoveAll()?;
            children.InsertAtTop(&visual)?;
        }
        Ok(())
    }

    fn monitor(&self) -> Option<Monitor> {
        // SAFETY: plain query about our own window.
        let handle = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        echo_platform::monitors::enumerate().into_iter().find(|m| m.handle == handle.0 as isize)
    }

    /// Gives the window the size of its page. Its middle stays where it is, inside the work area.
    fn resize(&mut self, w: f32, h: f32) {
        // SAFETY: plain query about our own window.
        if self.frameless && unsafe { IsIconic(self.hwnd) }.as_bool() {
            // Its place on the screen is not known now; `Placed` comes when it is back.
            self.place = None;
            return;
        }
        self.size = (w, h);
        // The window moves under the pointer; its next message says where it is now.
        self.pointer = None;
        let mut old = RECT::default();
        let work = self.monitor().map(|m| m.work);
        // SAFETY: our own window and a valid out rectangle.
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd);
            let Ok((ow, oh)) = outer(w, h, self.scale, dpi, self.frameless) else { return };
            if GetWindowRect(self.hwnd, &mut old).is_err() {
                return;
            }
            let mut x = (old.left + old.right - ow) / 2;
            let mut y = (old.top + old.bottom - oh) / 2;
            if let Some(work) = work {
                x = x.min(work.right - ow).max(work.left);
                y = y.min(work.bottom - oh).max(work.top);
            }
            // Any other place could be on the old screen, and the scale would change back.
            if let Some(place) = self.place.take() {
                (x, y) = place;
            }
            outline(self.hwnd, |o| o.size = (ow, oh));
            let _ = SetWindowPos(self.hwnd, None, x, y, ow, oh, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn title_bar(&self, dark: bool) {
        let on = BOOL::from(dark);
        // SAFETY: the attribute takes a BOOL, passed by pointer with its size.
        let _ = unsafe {
            DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&on as *const BOOL).cast(),
                std::mem::size_of::<BOOL>() as u32,
            )
        };
    }
}

impl<P: Page> Drop for Host<P> {
    fn drop(&mut self) {
        self.page.close();
        let id = self.hwnd.0 as isize;
        EVENTS.with(|q| q.borrow_mut().retain(|(h, _)| *h != id));
        // SAFETY: owned window, original UI thread.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        OUTLINES.with_borrow_mut(|all| all.remove(&id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_empty_part_of_the_zone_drags() {
        let scale = 1.5;
        let zone = px_rect(Rect::new(0.0, 0.0, 100.0, 40.0), scale);
        let holes = [px_rect(Rect::new(70.0, 8.0, 20.0, 20.0), scale)];
        let at = |x: i32, y: i32| drags(POINT { x, y }, &zone, &holes);
        assert!(at(0, 0) && at(104, 12) && at(149, 59));
        assert!(!at(105, 12) && !at(134, 41), "a control");
        assert!(at(135, 12) && at(105, 42), "right next to it");
        assert!(!at(150, 0) && !at(0, 60) && !at(-1, 5), "outside");
        assert!(!drags(POINT { x: 0, y: 0 }, &RECT::default(), &[]), "no zone, no drag");
    }
}
