//! Non-pixel behaviour: caches stay bounded, icon-font fallback, measuring, image decode
//! (including the best ICO frame), memory does not grow over repeated paints.
use echo_gfx::{cache_sizes, icon_font, render_raster, Align, Color, Image, ImageCache, Rect, TextStyle, VAlign};

fn px_at(r: &echo_gfx::Raster, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * r.w + x) * 4) as usize;
    [r.pbgra[i], r.pbgra[i + 1], r.pbgra[i + 2], r.pbgra[i + 3]]
}

#[test]
fn layout_cache_is_bounded() {
    render_raster(100.0, 20.0, 1.0, None, |p| {
        for i in 0..1000 {
            p.draw_text(
                &format!("line {i}"),
                Rect::new(0.0, 0.0, 100.0, 20.0),
                &TextStyle::new(12.0),
                Color::hex(0xffffff, 1.0),
            )?;
        }
        let (formats, layouts) = cache_sizes();
        assert_eq!(formats, 1, "one style, one format");
        assert!(layouts <= echo_gfx::LAYOUT_CACHE_CAP, "layouts {layouts}");
        Ok(())
    })
    .expect("render");
}

#[test]
fn same_text_reuses_layout() {
    render_raster(100.0, 20.0, 1.0, None, |p| {
        let before = cache_sizes().1;
        for _ in 0..50 {
            p.draw_text("same", Rect::new(0.0, 0.0, 100.0, 20.0), &TextStyle::new(12.0), Color::hex(0xffffff, 1.0))?;
        }
        assert!(cache_sizes().1 <= before + 1);
        Ok(())
    })
    .expect("render");
}

#[test]
fn icon_font_resolves_to_an_installed_family() {
    render_raster(10.0, 10.0, 1.0, None, |p| {
        let f = icon_font(p.dwrite());
        assert!(f == "Segoe Fluent Icons" || f == "Segoe MDL2 Assets" || f == "Segoe UI", "{f}");
        Ok(())
    })
    .expect("render");
}

#[test]
fn measure_grows_with_text_and_wraps() {
    render_raster(10.0, 10.0, 1.0, None, |p| {
        let s = TextStyle::new(14.0).weight(400);
        let a = p.measure_text("Hello", &s, None)?;
        let b = p.measure_text("Hello, wider world", &s, None)?;
        assert!(b.width > a.width && a.lines == 1 && b.lines == 1);
        let multi = s.clone().lines(0);
        let w = p.measure_text("one two three four five six seven eight", &multi, Some(80.0))?;
        assert!(w.lines > 1 && w.width <= 80.5, "{w:?}");
        let capped = s.clone().lines(2);
        let c = p.measure_text("one two three four five six seven eight", &capped, Some(80.0))?;
        assert!(c.lines <= 2, "{c:?}");
        let cyr = p.measure_text("Привіт, світе", &s, None)?;
        assert!(cyr.width > 40.0);
        Ok(())
    })
    .expect("render");
}

#[test]
fn ellipsis_keeps_text_inside_the_box() {
    // White text on transparent: nothing may be drawn right of the box edge.
    let r = render_raster(120.0, 24.0, 1.0, None, |p| {
        let st = TextStyle::new(14.0).align(Align::Left).valign(VAlign::Middle);
        p.draw_text(
            "An extremely long text that cannot possibly fit",
            Rect::new(0.0, 0.0, 60.0, 24.0),
            &st,
            Color::hex(0xffffff, 1.0),
        )
    })
    .expect("render");
    let mut any = false;
    for y in 0..r.h {
        for x in 0..r.w {
            let a = px_at(&r, x, y)[3];
            if x >= 61 {
                assert_eq!(a, 0, "pixel leaked at {x},{y}");
            } else if a > 0 {
                any = true;
            }
        }
    }
    assert!(any);
}

fn png(w: u32) -> Vec<u8> {
    render_raster(w as f32, w as f32, 1.0, None, |p| {
        p.fill_rect(Rect::new(0.0, 0.0, w as f32, w as f32), Color::hex(0x336699, 1.0))
    })
    .and_then(|r| echo_gfx::encode_png(r.w, r.h, &r.pbgra))
    .expect("png")
}

/// ICO container with PNG-compressed frames.
fn ico(frames: &[Vec<u8>], sizes: &[u8]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0, frames.len() as u8, 0];
    let mut offset = 6 + 16 * frames.len();
    for (f, s) in frames.iter().zip(sizes) {
        out.extend_from_slice(&[*s, *s, 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&(f.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += f.len();
    }
    for f in frames {
        out.extend_from_slice(f);
    }
    out
}

#[test]
fn ico_picks_best_frame() {
    let bytes = ico(&[png(16), png(32), png(64)], &[16, 32, 64]);
    assert_eq!(Image::decode(&bytes, Some(30)).expect("30").size(), (32, 32));
    assert_eq!(Image::decode(&bytes, Some(16)).expect("16").size(), (16, 16));
    assert_eq!(Image::decode(&bytes, Some(200)).expect("200").size(), (64, 64));
    assert_eq!(Image::decode(&bytes, None).expect("none").size(), (64, 64));
}

#[test]
fn decode_png_is_premultiplied() {
    let half =
        render_raster(2.0, 2.0, 1.0, None, |p| p.fill_rect(Rect::new(0.0, 0.0, 2.0, 2.0), Color::hex(0xff0000, 0.5)))
            .and_then(|r| echo_gfx::encode_png(r.w, r.h, &r.pbgra))
            .expect("png");
    let img = Image::decode(&half, None).expect("decode");
    let r =
        render_raster(2.0, 2.0, 1.0, None, |p| p.draw_image(&img, Rect::new(0.0, 0.0, 2.0, 2.0), 1.0)).expect("draw");
    let px = px_at(&r, 0, 0);
    assert!((px[3] as i32 - 128).abs() <= 2, "{px:?}");
    assert!((px[2] as i32 - 128).abs() <= 3, "red premultiplied {px:?}");
}

#[test]
fn image_cache_respects_budget() {
    let one = png(16);
    let mut c = ImageCache::new(16 * 16 * 4 * 2); // room for two
    for i in 0..5 {
        c.get_or_decode(&format!("k{i}"), None, || Ok(one.clone())).expect("decode");
    }
    assert!(c.len() <= 2 && c.bytes() <= 16 * 16 * 4 * 2, "len {} bytes {}", c.len(), c.bytes());
    // Hit does not call the loader.
    c.get_or_decode("k4", None, || panic!("must be cached")).expect("hit");
}

#[test]
fn clip_and_layers_are_balanced_even_when_left_open() {
    render_raster(40.0, 40.0, 1.0, None, |p| {
        p.push_rounded_clip(Rect::new(0.0, 0.0, 20.0, 20.0), 6.0)?;
        p.push_opacity(Rect::new(0.0, 0.0, 20.0, 20.0), 0.5)?;
        p.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0));
        Ok(()) // Painter drops with three open pushes; EndDraw must still succeed.
    })
    .expect("EndDraw succeeds");
}

#[test]
fn surface_set_dpi_resizes_and_repaints_and_survives_trim() {
    use std::{cell::Cell, rc::Rc};
    let gfx = echo_gfx::Gfx::new().expect("gfx");
    let mut s = echo_gfx::Surface::new(&gfx, 100.0, 40.0, 1.0).expect("surface");
    let paints = Rc::new(Cell::new(0));
    let n = paints.clone();
    s.paint(&gfx, move |p| {
        n.set(n.get() + 1);
        p.draw_text("Ехо 👋", Rect::new(0.0, 0.0, 100.0, 40.0), &TextStyle::new(20.0), Color::hex(0xffffff, 1.0))
    })
    .expect("paint");
    s.set_dpi(&gfx, 100.0, 40.0, 144).expect("150 %");
    assert_eq!((s.size_px(), paints.get()), ((150, 60), 2));
    gfx.trim();
    s.repaint(&gfx).expect("repaint after trim");
    s.set_dpi(&gfx, 100.0, 40.0, 96).expect("100 %");
    assert_eq!((s.size_px(), paints.get()), ((100, 40), 4));
}

#[test]
fn blur_behind_softens_what_is_already_painted() {
    let white = Color::hex(0xffffff, 1.0);
    let r = render_raster(40.0, 20.0, 1.5, Some(Color::hex(0x000000, 1.0)), |p| {
        p.fill_rect(Rect::new(0.0, 0.0, 20.0, 20.0), white)?;
        p.blur_behind(Rect::new(0.0, 0.0, 40.0, 20.0), 4.0)
    })
    .expect("blur");
    let red = |x: u32| r.pbgra[((15 * r.w + x) * 4 + 2) as usize];
    // The edge at x = 30 px is spread out; far from it the colours stay.
    assert!((60..200).contains(&red(29)), "edge {}", red(29));
    assert!(red(2) > 240 && red(57) < 15, "{} {}", red(2), red(57));
}

#[test]
fn blur_behind_works_on_a_compositor_surface() {
    use std::{cell::Cell, rc::Rc};
    let gfx = echo_gfx::Gfx::new().expect("gfx");
    let mut s = echo_gfx::Surface::new(&gfx, 120.0, 80.0, 1.5).expect("surface");
    let ok = Rc::new(Cell::new(false));
    let seen = ok.clone();
    s.paint(&gfx, move |p| {
        p.fill_rect(Rect::new(0.0, 0.0, 60.0, 80.0), Color::hex(0xffffff, 1.0))?;
        p.blur_behind(Rect::new(0.0, 0.0, 120.0, 80.0), 4.0)?;
        seen.set(true);
        Ok(())
    })
    .expect("the surface can be read back");
    assert!(ok.get());
}
