//! Dark rounded card with "Ехо 👋" in a transparent topmost window.
//! Click: the card springs to the other side. Esc: close. R: force a device rebuild.
//! `ECHO_GFX_HW=1` uses the hardware D3D11 driver instead of WARP.
#![windows_subsystem = "windows"]

use std::cell::RefCell;

use echo_gfx::metrics::{dips_to_px, dpi_scale};
use echo_gfx::windows::core::Interface;
use echo_gfx::windows::core::{w, Result, HSTRING};
use echo_gfx::windows::Foundation::{IReference, PropertyValue, TimeSpan};
use echo_gfx::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use echo_gfx::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use echo_gfx::windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use echo_gfx::windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_R};
use echo_gfx::windows::Win32::UI::WindowsAndMessaging::*;
use echo_gfx::windows::UI::Composition::SpringScalarNaturalMotionAnimation;
use echo_gfx::windows::UI::Composition::SpriteVisual;
use echo_gfx::{Align, Color, Gfx, Rect, Surface, TextStyle, WindowTarget};
use windows_numerics::{Vector2, Vector3};

fn boxed(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}

fn spring(
    c: &echo_gfx::windows::UI::Composition::Compositor,
    from: Option<f32>,
    to: f32,
    zeta: f32,
    period_ms: i64,
) -> Result<SpringScalarNaturalMotionAnimation> {
    let a = c.CreateSpringScalarAnimation()?;
    if let Some(f) = from {
        a.SetInitialValue(&boxed(f)?)?;
    }
    a.SetFinalValue(&boxed(to)?)?;
    a.SetDampingRatio(zeta)?;
    a.SetPeriod(TimeSpan { Duration: period_ms * 10_000 })?;
    Ok(a)
}

const WIN_W: f32 = 560.0;
const WIN_H: f32 = 220.0;
const CARD_W: f32 = 240.0;
const CARD_H: f32 = 110.0;
const MARGIN: f32 = 20.0;

/// One-shot timer: trim the devices once painting has settled.
const TRIM_TIMER: usize = 1;
/// Repaints the card on every tick while `ECHO_CARD_REPAINTS` lasts (memory measurement).
const REPAINT_TIMER: usize = 2;

fn arm_trim(hwnd: HWND) {
    // ECHO_CARD_NOTRIM=1 keeps the caches, to compare.
    if std::env::var_os("ECHO_CARD_NOTRIM").is_none() {
        // SAFETY: our own window.
        unsafe { SetTimer(Some(hwnd), TRIM_TIMER, 500, None) };
    }
}

struct App {
    gfx: Gfx,
    _target: WindowTarget,
    card: SpriteVisual,
    surface: Surface,
    scale: f32,
    right: bool,
    repaints_left: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn paint_card(surface: &mut Surface, gfx: &Gfx) -> Result<()> {
    // ECHO_CARD_TEXT overrides the label (used to measure memory without the emoji).
    let label = std::env::var("ECHO_CARD_TEXT").unwrap_or_else(|_| "Ехо 👋".into());
    surface.paint(gfx, move |p| {
        p.clear();
        let full = Rect::new(0.0, 0.0, CARD_W, CARD_H);
        p.fill_rounded_rect(full, 22.0, Color::hex(0x1e2230, 0.96))?;
        p.stroke_rounded_rect(full, 22.0, 1.0, Color::hex(0xffffff, 0.14))?;
        let style = TextStyle::new(40.0).align(Align::Center);
        p.draw_text(&label, full, &style, Color::hex(0xf2f4f8, 1.0))
    })
}

fn card_x(scale: f32, right: bool) -> f32 {
    let x = if right { WIN_W - CARD_W - MARGIN } else { MARGIN };
    x * scale
}

fn spring_to(app: &App) -> Result<()> {
    let c = app.gfx.compositor();
    let slide = spring(c, None, card_x(app.scale, app.right), 0.55, 45)?;
    app.card.StartAnimation(&HSTRING::from("Offset.X"), &slide)?;
    // "Width" pop: horizontal scale springs from 1.18 back to 1 around the centre.
    let pop = spring(c, Some(1.18), 1.0, 0.4, 50)?;
    app.card.StartAnimation(&HSTRING::from("Scale.X"), &pop)?;
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.right = !app.right;
                    let _ = spring_to(app);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wp.0 == VK_ESCAPE.0 as usize {
                // SAFETY: our own window.
                let _ = unsafe { DestroyWindow(hwnd) };
            } else if wp.0 == VK_R.0 as usize {
                APP.with(|a| {
                    if let Some(app) = a.borrow_mut().as_mut() {
                        let _ = app.gfx.rebuild_devices();
                        let _ = app.on_devices_changed();
                    }
                });
            }
            LRESULT(0)
        }
        WM_TIMER => {
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    if wp.0 == REPAINT_TIMER && app.repaints_left > 0 {
                        app.repaints_left -= 1;
                        let _ = app.surface.repaint(&app.gfx);
                        arm_trim(hwnd);
                        return;
                    }
                    // SAFETY: our own window and timer.
                    let _ = unsafe { KillTimer(Some(hwnd), wp.0) };
                    if wp.0 == TRIM_TIMER {
                        app.gfx.trim();
                    }
                }
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            // SAFETY: for WM_DPICHANGED `lp` points to the suggested window rectangle.
            unsafe {
                let r = *(lp.0 as *const RECT);
                let flags = SWP_NOACTIVATE | SWP_NOZORDER;
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, flags);
            }
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    let _ = app.on_dpi_changed((wp.0 & 0xffff) as u32);
                    arm_trim(hwnd);
                }
            });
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

impl App {
    fn on_dpi_changed(&mut self, dpi: u32) -> Result<()> {
        self.scale = dpi_scale(dpi);
        self.surface.set_dpi(&self.gfx, CARD_W, CARD_H, dpi)?;
        let (cw, ch) = self.surface.size_px();
        self.card.SetSize(Vector2 { X: cw as f32, Y: ch as f32 })?;
        self.card.SetCenterPoint(Vector3 { X: cw as f32 / 2.0, Y: ch as f32 / 2.0, Z: 0.0 })?;
        self.card.StopAnimation(&HSTRING::from("Offset.X"))?;
        let y = (WIN_H - CARD_H) / 2.0 * self.scale;
        self.card.SetOffset(Vector3 { X: card_x(self.scale, self.right), Y: y, Z: 0.0 })
    }

    fn on_devices_changed(&mut self) -> Result<()> {
        if self.surface.is_stale(&self.gfx) {
            self.surface.repaint(&self.gfx)?;
        }
        Ok(())
    }
}

fn run() -> Result<()> {
    // SAFETY: first Win32 UI calls of the process, all on this thread.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None)?;
        let class = w!("EchoGfxCard");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        });
        let dpi0 = 96;
        let (w0, h0) = (dips_to_px(WIN_W, dpi_scale(dpi0)) as i32, dips_to_px(WIN_H, dpi_scale(dpi0)) as i32);
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class,
            w!("Echo gfx card"),
            WS_POPUP,
            200,
            200,
            w0,
            h0,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd);
        let scale = dpi_scale(dpi);
        let (w, h) = (dips_to_px(WIN_W, scale) as i32, dips_to_px(WIN_H, scale) as i32);
        SetWindowPos(hwnd, Some(HWND_TOPMOST), 200, 200, w, h, SWP_NOACTIVATE)?;

        let gfx = Gfx::new()?;
        let target = WindowTarget::new(&gfx, hwnd, true)?;
        let mut surface = Surface::new(&gfx, CARD_W, CARD_H, scale)?;
        paint_card(&mut surface, &gfx)?;
        let brush = surface.brush(&gfx)?;
        let card = gfx.compositor().CreateSpriteVisual()?;
        let (cw, ch) = surface.size_px();
        card.SetSize(Vector2 { X: cw as f32, Y: ch as f32 })?;
        card.SetCenterPoint(Vector3 { X: cw as f32 / 2.0, Y: ch as f32 / 2.0, Z: 0.0 })?;
        card.SetOffset(Vector3 { X: card_x(scale, false), Y: (WIN_H - CARD_H) / 2.0 * scale, Z: 0.0 })?;
        card.SetBrush(&brush)?;
        target.root().Children()?.InsertAtTop(&card)?;

        eprintln!("device: {:?}, dpi {dpi}", gfx.kind());
        let repaints_left = std::env::var("ECHO_CARD_REPAINTS").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        APP.with(|a| {
            *a.borrow_mut() = Some(App { gfx, _target: target, card, surface, scale, right: false, repaints_left })
        });
        if repaints_left > 0 {
            SetTimer(Some(hwnd), REPAINT_TIMER, 30, None);
        }
        arm_trim(hwnd);

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        // The compositor delivers its work from inside GetMessageW; no busy loop.
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Drop compositor objects before the thread ends.
        APP.with(|a| a.borrow_mut().take());
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("card failed: {e}");
        std::process::exit(1);
    }
}
