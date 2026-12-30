//! Memory probe for the repaint / colour-emoji cost: paints a card surface N times without a
//! window and prints the private bytes. `membench [text] [repaints]`. Not part of the product.
//! `ECHO_PUMP=1` pumps messages between paints (without it the compositor never commits).
//! `ECHO_EXP`: 1 D2D ClearResources, 2 DXGI Trim, 4 D3D ClearState+Flush, 5 ClearState+Trim
//! (each inside the paint), 9 clear only (draws nothing).
use echo_gfx::windows::core::{Interface, Result};
use echo_gfx::windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use echo_gfx::windows::Win32::Graphics::Direct3D11::ID3D11Device;
use echo_gfx::windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIDevice3, IDXGISurface};
use echo_gfx::windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use echo_gfx::windows::Win32::System::Threading::GetCurrentProcess;
use echo_gfx::windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};
use echo_gfx::{Align, Color, Gfx, Painter, Rect, Surface, TextStyle};

fn private_mb() -> f64 {
    let cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let mut c = PROCESS_MEMORY_COUNTERS_EX { cb, ..Default::default() };
    // SAFETY: valid struct pointer with cb set.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX).cast(), c.cb).ok() };
    c.PrivateUsage as f64 / 1048576.0
}

/// Experiments run right after a paint, inside BeginDraw..EndDraw (the dc is valid).
fn apply(exp: u32, p: &Painter<'_>) -> Result<()> {
    // SAFETY: simple getters/calls on live objects.
    unsafe {
        let dev = p.dc().GetDevice()?;
        match exp {
            1 => dev.ClearResources(0),
            2 | 4 | 5 => {
                // Reach the D3D device through the context's target bitmap.
                let target = p.dc().GetTarget()?;
                let bmp: ID2D1Bitmap1 = target.cast()?;
                let surf: IDXGISurface = bmp.GetSurface()?;
                let dxgi: IDXGIDevice = surf.GetDevice()?;
                if exp == 2 {
                    dxgi.cast::<IDXGIDevice3>()?.Trim();
                } else if exp == 5 {
                    let d3d: ID3D11Device = dxgi.cast()?;
                    let ctx = d3d.GetImmediateContext()?;
                    ctx.ClearState();
                    ctx.Flush();
                    dxgi.cast::<IDXGIDevice3>()?.Trim();
                } else {
                    let d3d: ID3D11Device = dxgi.cast()?;
                    let ctx = d3d.GetImmediateContext()?;
                    ctx.ClearState();
                    ctx.Flush();
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let label = args.next().unwrap_or_else(|| "Ехо 👋".into());
    let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(50);
    let exp: u32 = std::env::var("ECHO_EXP").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let m0 = private_mb();
    let gfx = Gfx::new()?;
    let m1 = private_mb();
    let mut surface = Surface::new(&gfx, 240.0, 110.0, 1.5)?;
    surface.paint(&gfx, move |p| {
        p.clear();
        if exp == 9 {
            return Ok(());
        }
        let full = Rect::new(0.0, 0.0, 240.0, 110.0);
        p.fill_rounded_rect(full, 22.0, Color::hex(0x1e2230, 0.96))?;
        p.stroke_rounded_rect(full, 22.0, 1.0, Color::hex(0xffffff, 0.14))?;
        p.draw_text(&label, full, &TextStyle::new(40.0).align(Align::Center), Color::hex(0xf2f4f8, 1.0))?;
        apply(exp, p)
    })?;
    let m2 = private_mb();
    let pump = std::env::var_os("ECHO_PUMP").is_some();
    let mut marks = vec![];
    let t = std::time::Instant::now();
    for i in 0..n {
        surface.repaint(&gfx)?;
        if pump {
            pump_messages();
        }
        if i < 3 || (i + 1) % 10 == 0 {
            marks.push((i + 1, private_mb()));
        }
    }
    println!("exp {exp}: empty {m0:.1}  gfx {m1:.1}  first paint {m2:.1} (+{:.1})", m2 - m1);
    println!("  {:.2} ms per repaint", t.elapsed().as_secs_f64() * 1000.0 / n.max(1) as f64);
    for (i, m) in marks {
        println!("  repaint {i:>3}: {m:.1}");
    }
    Ok(())
}

/// The compositor commits from inside the message loop; without this nothing is ever sent.
fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: valid out pointer; only this thread's messages.
    unsafe {
        std::thread::sleep(std::time::Duration::from_millis(5));
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}
