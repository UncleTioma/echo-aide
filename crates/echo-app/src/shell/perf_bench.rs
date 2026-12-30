//! Release bench of the settings window and the widget gallery, headless: real surfaces on a
//! compositor that shows nothing.
//! `cargo test --release -p echo-app perf_bench -- --ignored --nocapture`

use std::collections::HashMap;
use std::time::Instant;

use echo_core::settings_form::Section;
use echo_gfx::{Gfx, Surface};
use echo_ui::{DrawOp, ImageId, Input, Point, Rect, Session, Theme};

use super::canvas::{replay, MeasuredCanvas, PainterCanvas};
use super::chat::measure::{visible_ops, MeasureCanvas, Widths};
use super::chat::view::{ChatData, ChatView, Msg as ChatMsg, HEIGHT, WIDTH};
use super::damage::{damage, within, Damage, Drawn, Repaint};
use super::scroll_layer::{self, ScrollLayer, ScrollSpec};
use super::view::{self, BarData, Msg, PanelKind};

const SCALE: f32 = 1.5;

#[derive(Default)]
struct Stat {
    record: Vec<f64>,
    paint: Vec<f64>,
    painted: usize,
}

impl Stat {
    fn line(&self, name: &str) {
        let sum = |v: &[f64]| v.iter().sum::<f64>();
        let n = self.record.len().max(1) as f64;
        let mut total: Vec<f64> = self.record.iter().zip(&self.paint).map(|(a, b)| a + b).collect();
        total.sort_by(f64::total_cmp);
        let max = total.last().copied().unwrap_or(0.0);
        println!(
            "{name:<28} frames {:>3}  painted {:>3}  record {:6.2} ms  paint {:6.2} ms  worst {max:6.2} ms  sum {:7.1} ms",
            self.record.len(),
            self.painted,
            sum(&self.record) / n,
            sum(&self.paint) / n,
            sum(&total),
        );
    }
}

/// Lets the compositor commit, as the app's message loop would between frames.
fn pump() {
    use echo_gfx::windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, MSG, PM_REMOVE};
    let mut msg = MSG::default();
    // SAFETY: a valid out buffer; only this thread's queue is read.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

struct Chat<'g> {
    gfx: &'g Gfx,
    view: ChatView,
    session: Session<ChatMsg>,
    surface: Surface,
    drawn: Drawn,
    /// Every picture, for the pixel comparison.
    seen: Option<Vec<Vec<DrawOp>>>,
    widths: Widths,
    theme: Theme,
    pointer: Option<Point>,
}

impl Chat<'_> {
    fn frame(&mut self, input: Input, stat: &mut Stat) {
        let t = Instant::now();
        let mut input = input;
        if input.pointer.is_none() {
            input.pointer = self.pointer;
        }
        self.pointer = input.pointer;
        let live = HashMap::new();
        let headers = super::chat::view::sample::headers();
        let data = ChatData {
            messages: Vec::new(),
            headers: &headers,
            current: "s0",
            revision: 1,
            streaming: false,
            can_continue: false,
            provider: "gemini",
            model: "gemini".into(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &live,
        };
        let events = self.session.step(&input);
        let mut canvas = MeasureCanvas {
            record: echo_ui::RecordingCanvas::new(),
            dwrite: self.gfx.dwrite(),
            widths: &mut self.widths,
        };
        self.view.prepare(&data, (WIDTH, HEIGHT), &self.theme, &mut canvas);
        let bounds = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
        let view = &mut self.view;
        self.session.paint(&mut canvas, &self.theme, SCALE, &input, &events, bounds, |ui| {
            view.view(ui, &data);
        });
        let ops = visible_ops(canvas.record.ops);
        stat.record.push(ms(t));
        if let Some(seen) = &mut self.seen {
            seen.push(ops.clone());
        }
        let t = Instant::now();
        let none = HashMap::new();
        let painted =
            self.drawn.paint(self.gfx, &mut self.surface, (WIDTH, HEIGHT), ops, &none, self.drawn.ops.is_empty());
        stat.painted += usize::from(painted.unwrap() != Repaint::Skipped);
        stat.paint.push(ms(t));
        pump();
    }
}

fn hover_path(area: Rect, n: usize) -> impl Iterator<Item = Point> {
    (0..n).map(move |i| {
        let k = i as f32 / n as f32;
        Point::new(area.x + area.w * ((k * 5.0).fract()), area.y + area.h * k)
    })
}

fn settings_chat(gfx: &Gfx, section: Section) -> Chat<'_> {
    let mut page = super::dialogs::sample_settings_page();
    page.section = section;
    page.set_advanced(true);
    let theme = super::chat::chat_theme(&Theme::dark());
    let mut view = ChatView::default();
    view.settings = Some(Box::new(page));
    Chat {
        gfx,
        view,
        session: Session::new(),
        surface: Surface::new(gfx, WIDTH, HEIGHT, SCALE).unwrap(),
        drawn: Drawn::default(),
        seen: None,
        widths: Widths::new(),
        theme,
        pointer: None,
    }
}

fn wheel_and_hover(chat: &mut Chat<'_>, hovers: usize, wheel: &mut Stat, hover: &mut Stat) {
    let middle = Point::new(WIDTH * 0.6, HEIGHT * 0.6);
    for i in 0..24 {
        let dy = if i < 12 { 1.0 } else { -1.0 };
        chat.frame(Input::at(middle).with_wheel(0.0, dy), wheel);
    }
    for p in hover_path(Rect::new(20.0, 90.0, WIDTH - 40.0, HEIGHT - 110.0), hovers) {
        chat.frame(Input::at(p), hover);
    }
}

fn settings_bench(gfx: &Gfx) {
    for section in Section::ALL {
        let mut chat = settings_chat(gfx, section);
        let name = section.id();
        let mut open = Stat::default();
        chat.frame(Input::default(), &mut open);
        open.line(&format!("{name}: first frame"));
        println!("{name}: {} ops", chat.drawn.ops.len());
        let (mut wheel, mut hover) = (Stat::default(), Stat::default());
        wheel_and_hover(&mut chat, 120, &mut wheel, &mut hover);
        wheel.line(&format!("{name}: wheel"));
        hover.line(&format!("{name}: hover"));
    }
}

const GALLERY: (f32, f32) = (1120.0, 860.0);

/// The pictures of the widgets page: open, a hover sweep, a wheel run down and up.
/// `each` gets (the run, the recorded picture, the scroll position, record time).
fn gallery_run(gfx: &Gfx, data: &BarData, mut each: impl FnMut(usize, Vec<DrawOp>, ScrollSpec, f64)) {
    let bounds = Rect::new(0.0, 0.0, GALLERY.0, GALLERY.1);
    let theme = Theme::dark();
    let mut session = Session::<Msg>::new();
    let mut pointer = None;
    let mut frame = |run: usize, input: Input| {
        let t = Instant::now();
        let mut input = input;
        if input.pointer.is_none() {
            input.pointer = pointer;
        }
        pointer = input.pointer;
        let events = session.step(&input);
        let mut canvas = MeasuredCanvas::new(gfx);
        session.paint(&mut canvas, &theme, SCALE, &input, &events, bounds, |ui| {
            view::panel(ui, data, PanelKind::Gallery);
        });
        let spec = super::gallery_view::scroll_spec(data, bounds, &theme).unwrap();
        let taken = ms(t);
        each(run, canvas.rec.ops, spec, taken);
    };
    frame(0, Input::default());
    for p in hover_path(Rect::new(240.0, 130.0, 860.0, 620.0), 120) {
        frame(1, Input::at(p));
    }
    for i in 0..20 {
        // The app applies the wheel to the edit state; the view reads it from there.
        let e = data.edit.as_ref().unwrap();
        let step = if i < 10 { 96.0 } else { -96.0 };
        e.scroll.set((e.scroll.get() + step).clamp(0.0, e.scroll_max.get()));
        frame(2, Input::at(Point::new(600.0, 400.0)));
    }
}

fn gallery_data() -> BarData {
    BarData { edit: Some(Default::default()), ..super::render::sample_data() }
}

fn gallery_bench(gfx: &Gfx) {
    let data = gallery_data();
    let host = gfx.compositor().CreateSpriteVisual().unwrap();
    let mut layer = ScrollLayer::new(gfx, &host).unwrap();
    let mut surface = Surface::new(gfx, GALLERY.0, GALLERY.1, SCALE).unwrap();
    let mut base = Drawn::default();
    let mut stats = [Stat::default(), Stat::default(), Stat::default()];
    gallery_run(gfx, &data, |run, ops, spec, record| {
        let stat = &mut stats[run];
        stat.record.push(record);
        let t = Instant::now();
        let split = scroll_layer::split(&ops, &spec).unwrap();
        let fresh = base.ops.is_empty();
        let painted = base.paint(gfx, &mut surface, GALLERY, split.base, &data.images, fresh).unwrap();
        stat.painted += usize::from(painted != Repaint::Skipped);
        layer.sync(gfx, spec, (split.content, split.over), GALLERY, SCALE, &data.images).unwrap();
        stat.paint.push(ms(t));
        pump();
    });
    for (stat, name) in stats.iter().zip(["gallery: open", "gallery: hover", "gallery: wheel"]) {
        stat.line(name);
    }
}

/// What a settings change used to cost the UI thread, on a made-up data folder.
fn context_bench() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.work/perf-data");
    let _ = std::fs::remove_dir_all(&dir);
    for folder in ["voice/models", "bin/llama", "chats", "recordings", "models"] {
        let at = dir.join(folder);
        std::fs::create_dir_all(&at).unwrap();
        for i in 0..600 {
            std::fs::write(at.join(format!("f{i}")), b"x").unwrap();
        }
    }
    let settings = echo_core::settings::Settings::default();
    for (name, full) in [("folder walk (worker now)", true), ("what the UI thread does", false)] {
        let t = Instant::now();
        for _ in 0..5 {
            if full {
                super::settings_ui::machine_context(&dir, &settings, Vec::new());
            } else {
                super::settings_ui::light_context(&dir, &settings, Vec::new());
            }
        }
        println!("{name:<28} {:6.2} ms (3000 files)", ms(t) / 5.0);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each picture drawn over the one before it, inside the damaged area only, must be the
/// picture drawn from nothing.
fn same_pixels(name: &str, size: (f32, f32), images: &HashMap<ImageId, echo_gfx::Image>, frames: &[Vec<DrawOp>]) {
    let paint = |p: &echo_gfx::Painter<'_>, ops: &[DrawOp]| {
        let mut canvas = PainterCanvas::new(p).with_images(images);
        replay(ops, &mut canvas);
        canvas.error.map_or(Ok(()), Err)
    };
    let raster = |draw: &dyn Fn(&echo_gfx::Painter<'_>) -> echo_gfx::windows::core::Result<()>| {
        echo_gfx::render_raster(size.0, size.1, SCALE, None, |p| draw(p)).unwrap().pbgra
    };
    let (mut parts, mut whole) = (0, 0);
    for (i, pair) in frames.windows(2).enumerate() {
        let (old, new) = (&pair[0], &pair[1]);
        let area = match damage(old, new) {
            Damage::Area(area) => area.intersect(&Rect::new(0.0, 0.0, size.0, size.1)),
            Damage::All => {
                whole += 1;
                continue;
            }
            Damage::None => continue,
        };
        parts += 1;
        // Out to whole pixels, as `Surface::paint_area` does.
        let (x0, y0) = ((area.x * SCALE).floor() / SCALE, (area.y * SCALE).floor() / SCALE);
        let (x1, y1) = ((area.right() * SCALE).ceil() / SCALE, (area.bottom() * SCALE).ceil() / SCALE);
        let kept = within(new, area);
        let partial = raster(&|p| {
            paint(p, old)?;
            p.push_clip(echo_gfx::Rect::new(x0, y0, x1 - x0, y1 - y0));
            p.clear();
            let drawn = paint(p, &kept);
            p.pop_clip();
            drawn
        });
        let full = raster(&|p| paint(p, new));
        let wrong = partial.iter().zip(&full).filter(|(a, b)| a != b).count();
        assert_eq!(wrong, 0, "{name}: frame {i}, area {area:?}");
    }
    println!("{name}: {parts} partial repaints equal to full ones, {whole} full");
    assert!(parts > 0, "{name}");
}

#[test]
fn partial_repaint_matches_full() {
    let gfx = Gfx::new().unwrap();
    for section in Section::ALL {
        let mut chat = settings_chat(&gfx, section);
        chat.seen = Some(Vec::new());
        chat.frame(Input::default(), &mut Stat::default());
        wheel_and_hover(&mut chat, 30, &mut Stat::default(), &mut Stat::default());
        let mut frames = chat.seen.take().unwrap();
        frames.dedup();
        same_pixels(section.id(), (WIDTH, HEIGHT), &HashMap::new(), &frames);
    }
    let data = gallery_data();
    let (mut base, mut list, mut over) = (Vec::new(), Vec::new(), Vec::new());
    let mut content = (0.0, 0.0);
    gallery_run(&gfx, &data, |_, ops, spec, _| {
        let split = scroll_layer::split(&ops, &spec).unwrap();
        content = (spec.viewport.w, spec.content_h);
        base.push(split.base);
        list.push(split.content);
        over.push(split.over);
    });
    for frames in [&mut base, &mut list, &mut over] {
        frames.dedup();
    }
    same_pixels("gallery overlay", GALLERY, &data.images, &over);
    same_pixels("gallery list", content, &data.images, &list);
}

#[test]
#[ignore = "timing bench; run in release"]
fn perf_bench() {
    context_bench();
    let gfx = Gfx::new().unwrap();
    settings_bench(&gfx);
    gallery_bench(&gfx);
}
