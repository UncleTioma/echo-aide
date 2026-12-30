//! Glass demo: a pill at the bottom centre that grows into a panel.
//! Click: grow / shrink. 1 / 2 / 3: live, wallpaper, solid backdrop. M: menu over the
//! panel. Esc: quit. `ECHO_GLASS_SLOW=1` slows the springs down (for screenshots).
#![windows_subsystem = "windows"]

use std::cell::RefCell;

use echo_gfx::metrics::{dips_to_px, dpi_scale};
use echo_gfx::windows::core::{w, Result, HSTRING};
use echo_gfx::windows::Foundation::TimeSpan;
use echo_gfx::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use echo_gfx::windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use echo_gfx::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use echo_gfx::windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use echo_gfx::windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use echo_gfx::windows::Win32::UI::WindowsAndMessaging::*;
use echo_gfx::windows::UI::Composition::{ContainerVisual, SpriteVisual};
use echo_gfx::{
    enable_host_backdrop, Appearance, Backdrop, Color, Gfx, Glass, GlassStyle, Rect, Surface, TextStyle, Wallpaper,
    WindowTarget,
};
use echo_motion::Spring;
use windows_numerics::Vector2;

// Sizes in DIPs.
const WIN: (f32, f32) = (520.0, 420.0);
const BOTTOM: f32 = 40.0;
const PILL: (f32, f32) = (180.0, 44.0);
const PANEL: (f32, f32) = (420.0, 300.0);
const MENU: (f32, f32) = (200.0, 150.0);
const PILL_R: f32 = 22.0;
const PANEL_R: f32 = 24.0;
const WM_APPEARANCE: u32 = WM_APP + 1;

/// A painted label shown inside a glass.
struct Label {
    visual: SpriteVisual,
    surface: Surface,
}

struct App {
    gfx: Gfx,
    target: WindowTarget,
    scale: f32,
    screen_origin: (f32, f32),
    monitor_px: (u32, u32),
    appearance: Appearance,
    wallpaper: Option<Wallpaper>,
    backdrop: Backdrop,
    panel: Glass,
    menu: Option<(Glass, Label)>,
    menu_open: bool,
    pill_label: Label,
    panel_label: Label,
    open: bool,
    spring: Spring,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn rect_px(size: (f32, f32), scale: f32) -> Rect {
    let x = (WIN.0 - size.0) / 2.0;
    let y = WIN.1 - BOTTOM - size.1;
    Rect::new((x * scale).round(), (y * scale).round(), (size.0 * scale).round(), (size.1 * scale).round())
}

fn menu_rect(scale: f32) -> Rect {
    // Overlaps the panel's upper right part.
    let x = (WIN.0 + PANEL.0) / 2.0 - MENU.0 - 16.0;
    let y = WIN.1 - BOTTOM - PANEL.1 + 56.0;
    Rect::new((x * scale).round(), (y * scale).round(), (MENU.0 * scale).round(), (MENU.1 * scale).round())
}

fn label(
    gfx: &Gfx,
    into: &ContainerVisual,
    size: (f32, f32),
    scale: f32,
    lines: &'static [&'static str],
) -> Result<Label> {
    let mut surface = Surface::new(gfx, size.0, size.1, scale)?;
    surface.paint(gfx, move |p| {
        p.clear();
        let white = Color::hex(0xf2f4f8, 1.0);
        if lines.len() == 1 {
            let style = TextStyle {
                size: 16.0,
                align: echo_gfx::Align::Center,
                valign: echo_gfx::VAlign::Middle,
                ..TextStyle::default()
            };
            return p.draw_text(lines[0], Rect::new(0.0, 0.0, size.0, size.1), &style, white);
        }
        for (i, line) in lines.iter().enumerate() {
            let style = TextStyle { size: if i == 0 { 18.0 } else { 14.0 }, ..TextStyle::default() };
            let y = 14.0 + i as f32 * 30.0;
            p.draw_text(line, Rect::new(20.0, y, size.0 - 40.0, 26.0), &style, white)?;
        }
        Ok(())
    })?;
    let visual = gfx.compositor().CreateSpriteVisual()?;
    let (w, h) = surface.size_px();
    visual.SetSize(Vector2 { X: w as f32, Y: h as f32 })?;
    visual.SetBrush(&surface.brush(gfx)?)?;
    into.Children()?.InsertAtTop(&visual)?;
    Ok(Label { visual, surface })
}

fn fade(gfx: &Gfx, v: &SpriteVisual, to: f32, ms: i64) -> Result<()> {
    let a = gfx.compositor().CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(1.0, to)?;
    a.SetDuration(TimeSpan { Duration: ms * 10_000 })?;
    v.StartAnimation(&HSTRING::from("Opacity"), &a)
}

impl App {
    fn toggle(&mut self) -> Result<()> {
        self.open = !self.open;
        let (size, r) = if self.open { (PANEL, PANEL_R) } else { (PILL, PILL_R) };
        self.panel.animate_to(rect_px(size, self.scale), r * self.scale, self.spring)?;
        let (pill, panel) = if self.open { (0.0, 1.0) } else { (1.0, 0.0) };
        fade(&self.gfx, &self.pill_label.visual, pill, 120)?;
        fade(&self.gfx, &self.panel_label.visual, panel, if self.open { 240 } else { 80 })?;
        if !self.open && self.menu_open {
            self.toggle_menu()?;
        }
        Ok(())
    }

    fn toggle_menu(&mut self) -> Result<()> {
        if self.menu.is_none() {
            let mut g = Glass::over(
                &self.gfx,
                self.target.root(),
                GlassStyle { tint: Color::hex(0x2a3050, 0.45), ..GlassStyle::default() },
                menu_rect(self.scale),
                14.0 * self.scale,
                self.scale,
            )?;
            g.set_transparency(self.appearance.transparency_enabled())?;
            let l = label(&self.gfx, g.content(), MENU, self.scale, &["Menu", "New chat", "Timer", "Settings"])?;
            g.set_visible(false, true, self.spring)?;
            self.menu = Some((g, l));
        }
        self.menu_open = !self.menu_open;
        if let Some((g, _)) = self.menu.as_mut() {
            g.set_visible(self.menu_open, false, self.spring)?;
        }
        Ok(())
    }

    fn set_backdrop(&mut self, b: Backdrop) -> Result<()> {
        if b == Backdrop::Wallpaper && self.wallpaper.is_none() {
            let blur = 40.0 * self.scale;
            // `ECHO_GLASS_WALLPAPER=<file>` shows a test picture to check the screen alignment.
            self.wallpaper = Some(match std::env::var("ECHO_GLASS_WALLPAPER") {
                Ok(file) => Wallpaper::from_file(&self.gfx, &file, self.monitor_px, blur)?,
                Err(_) => Wallpaper::load(&self.gfx, self.monitor_px, blur)?,
            });
            self.panel.set_screen_origin(self.screen_origin)?;
        }
        self.backdrop = b;
        self.panel.set_backdrop(b, self.wallpaper.as_ref(), &self.gfx)?;
        eprintln!("backdrop asked {:?}, shown {:?}", b, self.panel.shown_backdrop());
        Ok(())
    }

    fn on_appearance(&mut self) -> Result<()> {
        let on = self.appearance.transparency_enabled();
        self.panel.set_transparency(on)?;
        if let Some((g, _)) = self.menu.as_mut() {
            g.set_transparency(on)?;
        }
        Ok(())
    }

    fn check_devices(&mut self) -> Result<()> {
        if !self.gfx.handle_device_loss()? {
            return Ok(());
        }
        self.panel.on_devices_changed(&self.gfx)?;
        if let Some(w) = self.wallpaper.as_mut() {
            w.repaint(&self.gfx)?;
        }
        self.pill_label.surface.repaint(&self.gfx)?;
        self.panel_label.surface.repaint(&self.gfx)?;
        if let Some((g, l)) = self.menu.as_mut() {
            g.on_devices_changed(&self.gfx)?;
            l.surface.repaint(&self.gfx)?;
        }
        Ok(())
    }

    fn click(&mut self, x: f32, y: f32) -> Result<()> {
        let (r, _) = self.panel.target_rect();
        if x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h {
            self.toggle()?;
        }
        Ok(())
    }

    fn key(&mut self, vk: u16) -> Result<()> {
        match vk as u8 {
            b'1' => self.set_backdrop(Backdrop::Live),
            b'2' => self.set_backdrop(Backdrop::Wallpaper),
            b'3' => self.set_backdrop(Backdrop::Solid),
            b'M' if self.open => self.toggle_menu(),
            _ => Ok(()),
        }
    }
}

fn with_app(f: impl FnOnce(&mut App) -> Result<()>) {
    APP.with(|a| {
        // A nested message must not re-enter the app.
        if let Ok(mut a) = a.try_borrow_mut() {
            if let Some(app) = a.as_mut() {
                if let Err(e) = app.check_devices().and_then(|()| f(app)) {
                    eprintln!("glass: {e}");
                }
            }
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xffff) as i16 as f32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as f32;
            with_app(|a| a.click(x, y));
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
            // SAFETY: our own window.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_KEYDOWN => {
            with_app(|a| a.key(wp.0 as u16));
            LRESULT(0)
        }
        WM_APPEARANCE | WM_SETTINGCHANGE => {
            with_app(App::on_appearance);
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: plain call.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Primary monitor: full rectangle and work area.
fn primary_monitor() -> (RECT, RECT) {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: valid out structure with its size set.
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(m, &mut mi);
    }
    (mi.rcMonitor, mi.rcWork)
}

fn run() -> Result<()> {
    // SAFETY: first Win32 UI calls of the process, all on this thread.
    let (hwnd, scale, monitor, x, y) = unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None)?;
        let class = w!("EchoGlassDemo");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let (monitor, work) = primary_monitor();
        // Created on the primary monitor first, so its DPI is the right one.
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class,
            w!("Echo glass demo"),
            WS_POPUP,
            work.left,
            work.top,
            16,
            16,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let scale = dpi_scale(GetDpiForWindow(hwnd));
        let (w, h) = (dips_to_px(WIN.0, scale) as i32, dips_to_px(WIN.1, scale) as i32);
        let x = work.left + (work.right - work.left - w) / 2;
        let y = work.bottom - h;
        SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE)?;
        (hwnd, scale, monitor, x, y)
    };

    enable_host_backdrop(hwnd)?;
    let gfx = Gfx::new()?;
    let target = WindowTarget::new(&gfx, hwnd, true)?;
    let slow = std::env::var("ECHO_GLASS_SLOW").is_ok_and(|v| v == "1");
    let spring = if slow { Spring::new(3.0, 0.82) } else { Spring::SNAPPY };
    let raw = hwnd.0 as isize;
    let appearance = Appearance::new(move || {
        // SAFETY: posting to a window handle is safe from any thread.
        let _ = unsafe { PostMessageW(Some(HWND(raw as *mut _)), WM_APPEARANCE, WPARAM(0), LPARAM(0)) };
    })?;
    let mut panel =
        Glass::new(&gfx, target.root(), GlassStyle::default(), rect_px(PILL, scale), PILL_R * scale, scale)?;
    panel.set_transparency(appearance.transparency_enabled())?;
    let pill_label = label(&gfx, panel.content(), PILL, scale, &["Ехо"])?;
    let panel_label = label(
        &gfx,
        panel.content(),
        PANEL,
        scale,
        &["Ехо", "Good evening. How can I help?", "Click to shrink · M opens a menu", "1 live · 2 wallpaper · 3 solid"],
    )?;
    panel_label.visual.SetOpacity(0.0)?;

    eprintln!("device {:?}, scale {scale}, transparency {}", gfx.kind(), appearance.transparency_enabled());
    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            gfx,
            target,
            scale,
            screen_origin: ((x - monitor.left) as f32, (y - monitor.top) as f32),
            monitor_px: ((monitor.right - monitor.left) as u32, (monitor.bottom - monitor.top) as u32),
            appearance,
            wallpaper: None,
            backdrop: Backdrop::Live,
            panel,
            menu: None,
            menu_open: false,
            pill_label,
            panel_label,
            open: false,
            spring,
        })
    });

    // SAFETY: our own window and a standard message loop.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let mut msg = MSG::default();
        // The compositor delivers its work from inside GetMessageW; no busy loop.
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    APP.with(|a| a.borrow_mut().take());
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("glass failed: {e}");
        std::process::exit(1);
    }
}
