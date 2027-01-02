//! `--render bar-bench <out> scale=1.5`: cost of the bar's screen slide, measured offscreen.
//! No window: surfaces and visuals are made on a compositor that shows nothing.

use std::time::{Duration, Instant};

use echo_gfx::windows::core::Result;
use echo_gfx::{Gfx, Surface};
use echo_motion::bar::BarMotionPrefs;
use echo_ui::{Input, RecordingCanvas, Rect, Session, Theme};

use super::bar_slide;
use super::canvas::{replay, PainterCanvas};
use super::motion_layers::{self, BarLayers};
use super::view::{self, AppButton, BarData, Msg};

const FRAMES: u32 = 60;
const WIDTH_PX: f32 = 2560.0;
const HEIGHT: f32 = 64.0;

/// Twenty more programs with icons and a second screen.
fn busy(mut data: BarData) -> BarData {
    for i in 0..20u32 {
        let id = echo_ui::ImageId(100 + i);
        let pixels = [40 + (i * 9) as u8, 120, 200 - (i * 7) as u8, 255].repeat(48 * 48);
        data.images.insert(id, echo_gfx::Image::from_pbgra(48, 48, pixels));
        data.apps.push(AppButton {
            key: format!("app{i}"),
            name: format!("Program {i}"),
            icon: Some(id),
            pinned: false,
            active: false,
            running: true,
            attention: false,
            windows: vec![(100 + u64::from(i), "Window".into())],
        });
    }
    // The second screen holds only the last widgets, so the programs stay on the first.
    let at = data.layout.entries.len() - 3;
    let page = echo_core::settings::BarEntry { r#type: "spacer".into(), page: true, ..Default::default() };
    data.layout.entries.insert(at, page);
    data
}

fn paint_surface(gfx: &Gfx, surface: &mut Surface, data: &BarData, ops: Vec<echo_ui::DrawOp>) -> Result<()> {
    let images = data.images.clone();
    surface.paint(gfx, move |p| {
        p.clear();
        let mut canvas = PainterCanvas::new(p).with_images(&images);
        replay(&ops, &mut canvas);
        canvas.error.map_or(Ok(()), Err)
    })
}

pub fn run(theme: &Theme, scale: f32, data: BarData) -> std::result::Result<(), String> {
    measure(theme, scale, &busy(data)).map_err(|e| e.to_string())
}

fn measure(theme: &Theme, scale: f32, data: &BarData) -> Result<()> {
    let gfx = Gfx::new()?;
    let w = WIDTH_PX / scale;
    let bounds = Rect::new(0.0, 0.0, w, HEIGHT);
    let host = gfx.compositor().CreateSpriteVisual()?;
    let mut surface = Surface::new(&gfx, w, HEIGHT, scale)?;
    let mut layers = BarLayers::new(&gfx)?;
    let mut session = Session::<Msg>::new();
    let motion = BarMotionPrefs::default().resolve(false);
    let ms = |d: Duration, n: u32| d.as_secs_f64() * 1000.0 / f64::from(n);

    // A slide drawn by the app: every frame records, paints and rebuilds the layers.
    let mut sum = [Duration::ZERO; 3];
    let mut icon_count = 0;
    for i in 0..=FRAMES {
        let pos = 0.3 + 0.4 * i as f32 / FRAMES as f32;
        let start = Instant::now();
        let mut list = RecordingCanvas::new();
        session.paint(&mut list, theme, scale, &Input::default(), &[], bounds, |ui| {
            view::bar(ui, data, false, 0.0, pos);
        });
        let (ops, icons) = motion_layers::split_icons(&list.ops, |id| data.apps.iter().any(|a| a.icon == Some(id)));
        let islands = motion_layers::islands(&ops, (w, HEIGHT), false);
        let recorded = start.elapsed();
        paint_surface(&gfx, &mut surface, data, ops)?;
        let painted = start.elapsed();
        layers.sync(&gfx, &host, &surface, &islands, &icons, None, &data.images, (motion, scale, false))?;
        let synced = start.elapsed();
        icon_count = icons.len();
        if i > 0 {
            sum[0] += recorded;
            sum[1] += painted - recorded;
            sum[2] += synced - painted;
        }
    }
    println!(
        "per frame drawn by the app (pos 0.3..0.7, {icon_count} icon layers): record {:.2} ms, paint {:.2} ms, \
         layers {:.2} ms, total {:.2} ms",
        ms(sum[0], FRAMES),
        ms(sum[1], FRAMES),
        ms(sum[2], FRAMES),
        ms(sum[0] + sum[1] + sum[2], FRAMES)
    );

    // The compositor slide: one start, nothing per frame, one rebuild when it ends.
    let mut start_cost = Duration::ZERO;
    for i in 0..=FRAMES / 4 {
        let start = Instant::now();
        let pages = bar_slide::passed(0.0, 1)
            .into_iter()
            .map(|p| {
                let mut list = RecordingCanvas::new();
                session.paint(&mut list, theme, scale, &Input::default(), &[], bounds, |ui| {
                    view::bar(ui, data, false, 0.0, p as f32);
                });
                (p, list.ops)
            })
            .collect();
        let size = (w, HEIGHT);
        let layout = bar_slide::Layout { size, scale, vertical: false, insets: super::bar_layout_view::insets(false) };
        bar_slide::start(&gfx, &host, &layout, pages, &data.images, (0.0, 1))?;
        if i > 0 {
            start_cost += start.elapsed();
        }
    }
    println!("compositor slide: {:.2} ms once at the start, 0 ms per frame", ms(start_cost, FRAMES / 4));

    for page in [0.0, 1.0] {
        let mut list = RecordingCanvas::new();
        session.paint(&mut list, theme, scale, &Input::default(), &[], bounds, |ui| {
            view::bar(ui, data, false, 0.0, page);
        });
        let (ops, icons) = motion_layers::split_icons(&list.ops, |id| data.apps.iter().any(|a| a.icon == Some(id)));
        let islands = motion_layers::islands(&ops, (w, HEIGHT), false);
        paint_surface(&gfx, &mut surface, data, ops)?;
        let start = Instant::now();
        // A first build, then one as after a slide or a scroll: icons already painted.
        let mut fresh = BarLayers::new(&gfx)?;
        fresh.sync(&gfx, &host, &surface, &islands, &icons, None, &data.images, (motion, scale, false))?;
        let first = start.elapsed();
        let start = Instant::now();
        fresh.sync(&gfx, &host, &surface, &islands[1..], &icons, None, &data.images, (motion, scale, false))?;
        println!(
            "screen {page}: {} icon layers, first build {:.2} ms, rebuild {:.2} ms",
            icons.len(),
            ms(first, 1),
            ms(start.elapsed(), 1)
        );
    }
    Ok(())
}
