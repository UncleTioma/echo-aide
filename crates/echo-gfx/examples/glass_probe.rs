//! Measures the compositor's spring `Period`: runs springs with known damping and Period,
//! watches the on-screen position of a sprite that follows the animated scalar (property
//! sets cannot be read back while animating) and fits omega*Period against echo-motion's
//! analytic curve. Prints a table; exits by itself.
#![windows_subsystem = "console"]

use std::time::{Duration, Instant};

use echo_gfx::windows::core::{w, Interface, Result, HSTRING};
use echo_gfx::windows::Foundation::{IReference, PropertyValue, TimeSpan};
use echo_gfx::windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use echo_gfx::windows::Win32::Graphics::Gdi::*;
use echo_gfx::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use echo_gfx::windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use echo_gfx::windows::Win32::UI::WindowsAndMessaging::*;
use echo_gfx::windows::UI::Color;
use echo_gfx::windows::UI::Composition::SpriteVisual;
use echo_gfx::{Gfx, WindowTarget};
use echo_motion::Spring;
use windows_numerics::Vector2;

const STRIP_W: i32 = 1100;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: default handling.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn boxed(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}

fn pump() {
    let mut msg = MSG::default();
    // SAFETY: standard non-blocking message pump on this thread.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Finds the x offset of the first pure red pixel on screen row `y`.
fn red_x(screen: HDC, mem: HDC, bmp: HBITMAP, x0: i32, y: i32, buf: &mut [u8]) -> Option<i32> {
    // SAFETY: GDI calls on handles made by the caller; buf holds STRIP_W BGRA pixels.
    unsafe {
        let old = SelectObject(mem, bmp.into());
        let _ = BitBlt(mem, 0, 0, STRIP_W, 1, Some(screen), x0, y, SRCCOPY);
        SelectObject(mem, old);
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = STRIP_W;
        bi.bmiHeader.biHeight = -1;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        GetDIBits(mem, bmp, 0, 1, Some(buf.as_mut_ptr().cast()), &mut bi, DIB_RGB_COLORS);
    }
    buf.as_chunks::<4>().0.iter().position(|p| p[2] >= 250 && p[1] <= 8 && p[0] <= 8).map(|i| i as i32)
}

/// Runs one spring 0 -> 1000 with compositor `(zeta, period)`; returns (ms, x) samples.
fn run(gfx: &Gfx, sprite: &SpriteVisual, zeta: f32, period_s: f32, at: (i32, i32)) -> Result<Vec<(f64, f64)>> {
    let c = gfx.compositor();
    let set = c.CreatePropertySet()?;
    set.InsertScalar(&HSTRING::from("v"), 0.0)?;
    let expr = c.CreateExpressionAnimationWithExpression(&HSTRING::from("Vector3(props.v, 0, 0)"))?;
    expr.SetReferenceParameter(&HSTRING::from("props"), &set)?;
    sprite.StartAnimation(&HSTRING::from("Offset"), &expr)?;
    // Let the reset to 0 reach the screen.
    let rest = Instant::now();
    while rest.elapsed() < Duration::from_millis(400) {
        pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    let a = c.CreateSpringScalarAnimation()?;
    a.SetInitialValue(&boxed(0.0)?)?;
    a.SetFinalValue(&boxed(1000.0)?)?;
    a.SetDampingRatio(zeta)?;
    a.SetPeriod(TimeSpan { Duration: (period_s as f64 * 1e7) as i64 })?;
    // SAFETY: screen DC and a compatible bitmap, released below.
    let (screen, mem, bmp) = unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, STRIP_W, 1);
        (screen, mem, bmp)
    };
    let mut buf = vec![0u8; STRIP_W as usize * 4];
    let t0 = Instant::now();
    set.StartAnimation(&HSTRING::from("v"), &a)?;
    let mut out = Vec::new();
    while t0.elapsed() < Duration::from_millis(2500) {
        pump();
        let t = t0.elapsed().as_secs_f64() * 1000.0;
        if let Some(x) = red_x(screen, mem, bmp, at.0, at.1, &mut buf) {
            out.push((t, x as f64));
        }
    }
    // SAFETY: releasing what was created above.
    unsafe {
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
    sprite.StopAnimation(&HSTRING::from("Offset"))?;
    Ok(out)
}

/// Best (omega, delay_ms, sse) for the samples with a fixed zeta: grid search on squared error.
fn fit(samples: &[(f64, f64)], zeta: f64) -> (f64, f64, f64) {
    let mut best = (0.0, 0.0, f64::MAX);
    let mut w = 2.0;
    while w < 400.0 {
        let mut d = 0.0;
        while d < 200.0 {
            let s = Spring::new(w, zeta);
            let mut sse = 0.0;
            for (t, v) in samples {
                let m = s.position(0.0, 1000.0, 0.0, ((t - d) / 1000.0).max(0.0));
                sse += (m - v) * (m - v);
            }
            if sse < best.2 {
                best = (w, d, sse);
            }
            d += 2.0;
        }
        w *= 1.01;
    }
    best
}

fn main() -> Result<()> {
    // SAFETY: first Win32 calls of the process on this thread.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hinst = GetModuleHandleW(None)?;
        let class = w!("EchoGlassProbe");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class,
            w!("probe"),
            WS_POPUP,
            100,
            100,
            STRIP_W,
            40,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        let gfx = Gfx::new()?;
        let target = WindowTarget::new(&gfx, hwnd, true)?;
        let sprite = gfx.compositor().CreateSpriteVisual()?;
        sprite.SetSize(Vector2 { X: 10.0, Y: 30.0 })?;
        sprite.SetBrush(&gfx.compositor().CreateColorBrushWithColor(Color { A: 255, R: 255, G: 0, B: 0 })?)?;
        target.root().Children()?.InsertAtTop(&sprite)?;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        pump();

        let dump = std::env::var("PROBE_DUMP").is_ok();
        println!("zeta  period_ms  samples  fitted_omega  omega*period  delay_ms  rms_px");
        for (zeta, period_ms) in [(0.3f32, 40.0f32), (0.3, 80.0), (0.6, 60.0), (0.9, 50.0)] {
            let samples = run(&gfx, &sprite, zeta, period_ms / 1000.0, (100, 115))?;
            if dump {
                for (t, v) in samples.iter().step_by(6) {
                    println!("  {t:.0} {v:.1}");
                }
            }
            let (w, d, sse) = fit(&samples, zeta as f64);
            let rms = (sse / samples.len().max(1) as f64).sqrt();
            println!(
                "{zeta:.2}  {period_ms:7.1}  {:7}  {w:12.2}  {:12.3}  {d:8.1}  {rms:.1}",
                samples.len(),
                w * period_ms as f64 / 1000.0
            );
        }
        drop(target);
        let _ = DestroyWindow(hwnd);
    }
    Ok(())
}
