//! Writes a sample sheet PNG without any window: `render [out.png] [scale] [uk]`.
//! Seed of the future `EchoAide --render <view> out.png [light] [uk] [scale=1.5]`.
use echo_gfx::{render_png, Align, Brush, Color, GradientStop, Painter, Rect, Result, TextStyle, VAlign};

fn sheet(p: &Painter<'_>, uk: bool) -> Result<()> {
    let ink = Color::hex(0xf2f4f8, 1.0);
    let dim = Color::hex(0xf2f4f8, 0.6);
    p.fill_rounded_rect(Rect::new(0.0, 0.0, 520.0, 360.0), 20.0, Color::hex(0x1e2230, 1.0))?;
    p.stroke_rounded_rect(Rect::new(0.0, 0.0, 520.0, 360.0), 20.0, 1.0, Color::hex(0xffffff, 0.14))?;

    let title = if uk { "Ехо — голосовий помічник" } else { "Echo — voice assistant" };
    p.draw_text(title, Rect::new(20.0, 14.0, 480.0, 30.0), &TextStyle::new(20.0), ink)?;
    let long = if uk {
        "Дуже довгий рядок, який не вміщується в ширину і має обрізатися трикрапкою"
    } else {
        "A very long line that does not fit the width and must be trimmed with an ellipsis"
    };
    p.draw_text(long, Rect::new(20.0, 48.0, 300.0, 22.0), &TextStyle::new(13.0).weight(400), dim)?;
    p.draw_text(
        long,
        Rect::new(20.0, 74.0, 200.0, 54.0),
        &TextStyle::new(13.0).weight(400).lines(2).valign(VAlign::Top),
        dim,
    )?;
    p.draw_text("Ехо 👋 🎙️ 🚀", Rect::new(240.0, 74.0, 260.0, 40.0), &TextStyle::new(26.0), ink)?;
    for (i, a) in [Align::Left, Align::Center, Align::Right].into_iter().enumerate() {
        let r = Rect::new(240.0, 120.0 + i as f32 * 18.0, 260.0, 18.0);
        p.stroke_rounded_rect(r, 0.0, 1.0, Color::hex(0xffffff, 0.1))?;
        p.draw_text("align", r, &TextStyle::new(12.0).align(a), ink)?;
    }

    // Icons (Segoe Fluent Icons / MDL2).
    for (i, g) in ['\u{E713}', '\u{E720}', '\u{E767}', '\u{E8BB}', '\u{E71E}'].into_iter().enumerate() {
        p.draw_icon(g, Rect::new(20.0 + i as f32 * 36.0, 150.0, 32.0, 32.0), 20.0, ink)?;
    }
    // Rings.
    for (i, v) in [0.0, 0.25, 0.6, 1.0].into_iter().enumerate() {
        let c = (44.0 + i as f32 * 60.0, 232.0);
        p.progress_ring(c, 22.0, 6.0, v, Color::hex(0xffffff, 0.12), Color::hex(0x4cc2ff, 1.0))?;
        p.draw_text(
            &format!("{}", (v * 100.0) as u32),
            Rect::new(c.0 - 20.0, c.1 - 10.0, 40.0, 20.0),
            &TextStyle::new(12.0).align(Align::Center),
            ink,
        )?;
    }
    // Gradients, lines, circles, clip, opacity.
    let lin = Brush::linear(
        (20.0, 0.0),
        (260.0, 0.0),
        &[GradientStop::new(0.0, Color::hex(0xff5f6d, 1.0)), GradientStop::new(1.0, Color::hex(0xffc371, 1.0))],
    );
    p.fill_rounded_rect(Rect::new(20.0, 280.0, 240.0, 28.0), 14.0, lin)?;
    let rad = Brush::radial(
        (90.0, 334.0),
        (60.0, 20.0),
        &[GradientStop::new(0.0, Color::hex(0xffffff, 0.9)), GradientStop::new(1.0, Color::hex(0xffffff, 0.0))],
    );
    p.fill_rounded_rect(Rect::new(20.0, 316.0, 240.0, 36.0), 10.0, rad)?;
    p.draw_line((280.0, 290.0), (500.0, 320.0), 6.0, Color::hex(0x6ee7b7, 1.0), true)?;
    p.fill_circle((300.0, 340.0), 10.0, Color::hex(0xf59e0b, 1.0))?;
    p.with_clip(Rect::new(330.0, 320.0, 60.0, 30.0), 12.0, |p| {
        p.fill_rect(Rect::new(320.0, 310.0, 100.0, 50.0), Color::hex(0xa78bfa, 1.0))
    })?;
    p.with_opacity(Rect::new(410.0, 320.0, 90.0, 30.0), 0.4, |p| {
        p.fill_rounded_rect(Rect::new(410.0, 320.0, 90.0, 30.0), 8.0, Color::hex(0xffffff, 1.0))
    })?;
    Ok(())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "sheet.png".into());
    let scale: f32 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let uk = args.next().is_some_and(|s| s == "uk");
    match render_png(520.0, 360.0, scale, None, |p| sheet(p, uk)) {
        Ok(png) => {
            std::fs::write(&out, png).expect("write png");
            println!("wrote {out}");
        }
        Err(e) => {
            eprintln!("render failed: {e}");
            std::process::exit(1);
        }
    }
}
