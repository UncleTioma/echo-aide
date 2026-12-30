//! Golden snapshots of text, emoji, icons, rings, gradients and images, rendered offscreen
//! with WARP. `UPDATE_GOLDEN=1 cargo test -p echo-gfx --test golden` rewrites them.
use echo_gfx::golden::assert_golden;
use echo_gfx::{render_png, Align, Brush, Color, GradientStop, Image, Painter, Rect, Result, TextStyle, VAlign};

const BG: Color = Color::rgba(0.118, 0.133, 0.188, 1.0);
const INK: Color = Color::rgba(0.95, 0.96, 0.97, 1.0);

fn shot(name: &str, w: f32, h: f32, scale: f32, f: impl FnOnce(&Painter<'_>) -> Result<()>) {
    let png = render_png(w, h, scale, Some(BG), f).expect("render");
    assert_golden(name, &png);
}

fn text_scene(p: &Painter<'_>, uk: bool) -> Result<()> {
    let (title, long, para) = if uk {
        (
            "Ехо — голосовий помічник",
            "Дуже довгий рядок, який не вміщується в ширину і має обрізатися трикрапкою",
            "Щоденний помічник: нагадує про справи, шукає файли й відповідає українською без зайвих слів.",
        )
    } else {
        (
            "Echo — voice assistant",
            "A very long line that does not fit the width and must be trimmed with an ellipsis",
            "Your daily helper: reminds you of tasks, finds files and answers in plain words without fuss.",
        )
    };
    p.draw_text(title, Rect::new(12.0, 8.0, 300.0, 28.0), &TextStyle::new(20.0), INK)?;
    p.draw_text(long, Rect::new(12.0, 40.0, 280.0, 20.0), &TextStyle::new(13.0).weight(400), INK)?;
    let wrap = TextStyle::new(13.0).weight(400).lines(3).valign(VAlign::Top);
    p.draw_text(para, Rect::new(12.0, 66.0, 220.0, 58.0), &wrap, INK)?;
    for (i, a) in [Align::Left, Align::Center, Align::Right].into_iter().enumerate() {
        let r = Rect::new(12.0, 130.0 + i as f32 * 20.0, 280.0, 20.0);
        p.stroke_rounded_rect(r, 0.0, 1.0, Color::hex(0xffffff, 0.12))?;
        p.draw_text(if uk { "Вирівнювання" } else { "Alignment" }, r, &TextStyle::new(12.0).align(a), INK)?;
    }
    Ok(())
}

#[test]
fn text_en_and_uk_at_three_scales() {
    for (name, uk) in [("en", false), ("uk", true)] {
        for (pct, scale) in [(100, 1.0), (150, 1.5), (200, 2.0)] {
            shot(&format!("text_{name}_{pct}"), 304.0, 196.0, scale, |p| text_scene(p, uk));
        }
    }
}

#[test]
fn emoji_colour() {
    for (pct, scale) in [(100, 1.0), (200, 2.0)] {
        shot(&format!("emoji_{pct}"), 260.0, 96.0, scale, |p| {
            p.draw_text("Ехо 👋 🎙️ 🚀", Rect::new(8.0, 4.0, 244.0, 44.0), &TextStyle::new(28.0), INK)?;
            p.draw_text("😀 🌍 ❤️ 🇺🇦 тест", Rect::new(8.0, 50.0, 244.0, 40.0), &TextStyle::new(22.0).weight(400), INK)
        });
    }
}

#[test]
fn icon_glyphs() {
    shot("icons", 232.0, 84.0, 1.5, |p| {
        let glyphs = ['\u{E713}', '\u{E720}', '\u{E767}', '\u{E8BB}', '\u{E71E}', '\u{E80F}', '\u{E774}'];
        for (i, g) in glyphs.into_iter().enumerate() {
            p.draw_icon(g, Rect::new(8.0 + i as f32 * 32.0, 6.0, 32.0, 32.0), 20.0, INK)?;
            p.draw_icon(g, Rect::new(8.0 + i as f32 * 32.0, 44.0, 32.0, 32.0), 14.0, Color::hex(0x4cc2ff, 1.0))?;
        }
        Ok(())
    });
}

#[test]
fn progress_rings_and_arcs() {
    shot("rings", 280.0, 150.0, 2.0, |p| {
        let track = Color::hex(0xffffff, 0.12);
        for (i, v) in [0.0, 0.1, 0.25, 0.5, 0.75, 1.0].into_iter().enumerate() {
            let c = (28.0 + i as f32 * 44.0, 34.0);
            p.progress_ring(c, 16.0, 5.0, v, track, Color::hex(0x4cc2ff, 1.0))?;
        }
        // Negative sweep, > 180 deg, square caps, partial gradient stroke.
        p.stroke_arc((40.0, 104.0), 20.0, 0.0, -90.0, 6.0, Color::hex(0xf59e0b, 1.0), true)?;
        p.stroke_arc((100.0, 104.0), 20.0, 90.0, 270.0, 6.0, Color::hex(0x6ee7b7, 1.0), false)?;
        let g = Brush::linear(
            (140.0, 0.0),
            (220.0, 0.0),
            &[GradientStop::new(0.0, Color::hex(0xff5f6d, 1.0)), GradientStop::new(1.0, Color::hex(0x7c3aed, 1.0))],
        );
        p.stroke_arc((180.0, 104.0), 20.0, 200.0, 250.0, 6.0, g, true)?;
        p.stroke_circle((240.0, 104.0), 20.0, 2.0, INK)?;
        Ok(())
    });
}

#[test]
fn gradients_clip_and_opacity() {
    shot("shapes", 300.0, 170.0, 1.5, |p| {
        let lin = Brush::linear(
            (10.0, 0.0),
            (290.0, 0.0),
            &[
                GradientStop::new(0.0, Color::hex(0xff5f6d, 1.0)),
                GradientStop::new(0.5, Color::hex(0xffc371, 1.0)),
                GradientStop::new(1.0, Color::hex(0x4cc2ff, 1.0)),
            ],
        );
        p.fill_rounded_rect(Rect::new(10.0, 10.0, 280.0, 34.0), 17.0, lin)?;
        let rad = Brush::radial(
            (80.0, 90.0),
            (60.0, 30.0),
            &[GradientStop::new(0.0, Color::hex(0xffffff, 0.95)), GradientStop::new(1.0, Color::hex(0xffffff, 0.0))],
        );
        p.fill_rounded_rect(Rect::new(10.0, 56.0, 140.0, 70.0), 12.0, rad)?;
        p.draw_line((165.0, 130.0), (285.0, 60.0), 8.0, Color::hex(0x6ee7b7, 1.0), true)?;
        p.draw_line((165.0, 60.0), (205.0, 60.0), 2.0, INK, false)?;
        p.fill_circle((240.0, 100.0), 14.0, Color::hex(0xf59e0b, 1.0))?;
        p.with_clip(Rect::new(20.0, 134.0, 90.0, 28.0), 14.0, |p| {
            p.fill_rect(Rect::new(10.0, 120.0, 60.0, 60.0), Color::hex(0xa78bfa, 1.0))?;
            p.fill_rect(Rect::new(70.0, 120.0, 60.0, 60.0), Color::hex(0x34d399, 1.0))
        })?;
        p.with_opacity(Rect::new(130.0, 134.0, 90.0, 28.0), 0.35, |p| {
            p.fill_rounded_rect(Rect::new(130.0, 134.0, 90.0, 28.0), 8.0, Color::hex(0xffffff, 1.0))?;
            p.fill_circle((175.0, 148.0), 10.0, Color::hex(0xff5f6d, 1.0))
        })?;
        p.push_clip(Rect::new(235.0, 134.0, 40.0, 14.0));
        p.fill_rounded_rect(Rect::new(235.0, 134.0, 40.0, 28.0), 6.0, INK)?;
        p.pop_clip();
        Ok(())
    });
}

/// A tiny 8x8 checker image made at test time and put through PNG + WIC decode.
fn checker_png() -> Vec<u8> {
    render_png(8.0, 8.0, 1.0, None, |p| {
        p.fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), Color::hex(0xff5f6d, 1.0))?;
        p.fill_rect(Rect::new(0.0, 0.0, 4.0, 4.0), Color::hex(0x4cc2ff, 1.0))?;
        p.fill_rect(Rect::new(4.0, 4.0, 4.0, 4.0), Color::hex(0x4cc2ff, 1.0))?;
        p.fill_rect(Rect::new(2.0, 2.0, 4.0, 4.0), Color::hex(0xffffff, 0.5))
    })
    .expect("checker")
}

#[test]
fn images_scaled_with_opacity() {
    let img = Image::decode(&checker_png(), None).expect("decode");
    assert_eq!(img.size(), (8, 8));
    shot("images", 200.0, 80.0, 2.0, |p| {
        p.draw_image(&img, Rect::new(8.0, 8.0, 64.0, 64.0), 1.0)?;
        p.draw_image(&img, Rect::new(84.0, 8.0, 32.0, 32.0), 1.0)?;
        p.draw_image(&img, Rect::new(84.0, 44.0, 16.0, 16.0), 0.5)?;
        p.draw_image(&img, Rect::new(124.0, 8.0, 70.0, 30.0), 1.0)
    });
}
