//! Face of the speed test widget, and its offline pictures: `--render bar-speedtest` (every state
//! on flat and upright bars), `bar-speedtest-menu`, `-menu-running` and `bar-speedtest-popup`.

use std::path::Path;

use echo_core::{
    bar_faces::age_text,
    bar_menu::MenuOf,
    i18n::{tr, tr_in},
    speedtest::{
        face::{phase_word, short_speed, Face, Last, Running},
        ms_text, Phase,
    },
};
use echo_ui::{Color, Input, Point, Rect, Role, Session, Spec, TextAlign, TextOpts, TextStyle, Theme, Ui};

use super::canvas::PainterCanvas;
use super::lucide::{self, Icon};
use super::view::{self, BarData, Msg, PanelKind};

/// Between an arrow and its number.
const ARROW: f32 = 11.0;
const SMALL: f32 = 11.0;
const LARGE: f32 = 12.5;

fn put(ui: &mut Ui<Msg>, text: &str, x: f32, y: f32, h: f32, style: TextStyle, color: Color) -> f32 {
    let w = ui.measure(text, &style).x;
    ui.draw_text(
        text,
        Rect::new(x, y, w + 1.0, h),
        &style,
        color,
        TextOpts { align: TextAlign::Start, ellipsis: false },
    );
    x + w
}

/// An arrow and a number, both at fixed places; returns where the number ends.
fn speed(ui: &mut Ui<Msg>, (arrow, value): (&str, &str), x: f32, y: f32, h: f32, size: f32, ink: Color) -> f32 {
    let dim = ui.theme().text_dim;
    put(ui, arrow, x, y, h, TextStyle::new(size, 400), dim);
    put(ui, value, x + ARROW, y, h, TextStyle::new(size, 600), ink)
}

fn progress(ui: &mut Ui<Msg>, x: f32, y: f32, w: f32, part: f32) {
    let t = ui.theme();
    ui.fill(Rect::new(x, y, w, 3.0), 1.5, t.track);
    if part > 0.0 {
        ui.fill(Rect::new(x, y, (w * part).max(3.0), 3.0), 1.5, t.accent);
    }
}

/// The gauge, with a quiet dot after a test that broke.
fn icon(ui: &mut Ui<Msg>, center: Point, size: f32, face: &Face, ink: Color) {
    let t = ui.theme();
    let r = Rect::new(center.x - size / 2.0, center.y - size / 2.0, size, size);
    lucide::draw(ui, Icon::Gauge, r, size, if face.running.is_some() { t.accent } else { ink });
    if face.failed {
        ui.fill(Rect::new(r.right() - 3.5, r.y - 2.5, 5.0, 5.0), 2.5, t.warn);
    }
}

fn arrow(phase: Phase) -> &'static str {
    match phase {
        Phase::Download => "↓",
        Phase::Upload => "↑",
        Phase::Connecting | Phase::Ping => "",
    }
}

/// The number of the moment where the result stands otherwise.
fn live(ui: &mut Ui<Msg>, run: &Running, x: f32, y: f32, h: f32, size: f32) {
    let t = ui.theme();
    if arrow(run.phase).is_empty() {
        let unit = if run.phase == Phase::Ping && run.value != "…" { tr("ms") } else { "" };
        let end = put(ui, &run.value, x, y, h, TextStyle::new(size, 600), t.text);
        put(ui, unit, end + 3.0, y, h, TextStyle::new(size, 400), t.text_dim);
    } else {
        speed(ui, (arrow(run.phase), &run.value), x, y, h, size, t.text);
    }
}

fn result(ui: &Ui<Msg>, last: &Last) -> (Color, String, String) {
    let t = ui.theme();
    (if last.is_old() { t.text_dim } else { t.text }, short_speed(last.down), short_speed(last.up))
}

/// An upright or a short bar: the numbers under a small icon.
fn compact(ui: &mut Ui<Msg>, face: &Face, r: Rect, ink: Color) {
    let mid = r.center();
    if face.running.is_none() && face.last.is_none() {
        return icon(ui, mid, 20.0, face, ink);
    }
    let x = mid.x - 18.0;
    let top = mid.y - 20.0;
    icon(ui, Point::new(mid.x, top + 7.0), 13.0, face, ink);
    if let Some(run) = &face.running {
        live(ui, run, x, top + 15.0, 14.0, SMALL);
        progress(ui, x, top + 34.0, 36.0, run.part);
    } else if let Some(last) = &face.last {
        let (color, down, up) = result(ui, last);
        speed(ui, ("↓", &down), x, top + 14.0, 13.0, SMALL, color);
        speed(ui, ("↑", &up), x, top + 27.0, 13.0, SMALL, color);
    }
}

fn chip(ui: &mut Ui<Msg>, face: &Face, r: Rect, ink: Color) {
    let t = ui.theme();
    let mid = r.center().y;
    let x = r.x + 30.0;
    icon(ui, Point::new(r.x + 16.0, mid), 18.0, face, ink);
    if let Some(run) = &face.running {
        live(ui, run, x, mid - 14.0, 17.0, LARGE);
        progress(ui, x, mid + 8.0, r.right() - 8.0 - x, run.part);
    } else if let Some(last) = &face.last {
        let (color, down, up) = result(ui, last);
        speed(ui, ("↓", &down), x, mid - 15.0, 15.0, 12.0, color);
        speed(ui, ("↑", &up), x, mid, 15.0, 12.0, color);
    } else {
        put(ui, tr_in("widget", "Speed test"), r.x + 29.0, r.y, r.h, TextStyle::new(SMALL, 400), t.text);
    }
}

fn details(ui: &mut Ui<Msg>, face: &Face, r: Rect, ink: Color) {
    /// Where the unit stands while the number before it changes.
    const UNIT: f32 = 46.0;
    let t = ui.theme();
    let mid = r.center().y;
    let x = r.x + 36.0;
    let (top, low) = (mid - 17.0, mid + 1.0);
    icon(ui, Point::new(r.x + 18.0, mid), 20.0, face, ink);
    if let Some(run) = &face.running {
        live(ui, run, x, top, 17.0, LARGE);
        if !arrow(run.phase).is_empty() {
            put(ui, tr("Mbit/s"), x + UNIT, top, 17.0, TextStyle::new(SMALL, 400), t.text_dim);
        }
        put(ui, phase_word(run.phase), x, low - 2.0, 14.0, TextStyle::new(SMALL, 400), t.text_dim);
        progress(ui, x, mid + 15.0, r.right() - 10.0 - x, run.part);
    } else if let Some(last) = &face.last {
        let (color, down, up) = result(ui, last);
        let end = speed(ui, ("↓", &down), x, top, 17.0, LARGE, color);
        let end = speed(ui, ("↑", &up), end + 7.0, top, 17.0, LARGE, color);
        put(ui, tr("Mbit/s"), end + 5.0, top, 17.0, TextStyle::new(SMALL, 400), t.text_dim);
        let age = age_text(last.age);
        let line = last.ping.map_or_else(|| age.clone(), |ms| format!("{} · {age}", ms_text(Some(ms.round()))));
        put(ui, &line, x, low, 15.0, TextStyle::new(SMALL, 400), t.text_dim);
    } else {
        put(ui, tr_in("widget", "Speed test"), x, r.y, r.h, TextStyle::new(LARGE, 400), t.text);
    }
}

pub fn draw(ui: &mut Ui<Msg>, data: &BarData, variant: &str, r: Rect, is_compact: bool) {
    let t = ui.theme();
    let face = data.speed.face();
    let id = ui.make_id("speedtest");
    // Only opens the popup: a test costs traffic, so it needs a second, clear yes.
    let spec = Spec::clickable(Role::Button, face.text(), Msg::Open(PanelKind::Network));
    let state = ui.widget(id, r, spec);
    if state.hovered || state.pressed {
        ui.fill(r, t.radius_md, if state.pressed { t.surface_pressed } else { t.hover });
    }
    let ink = data.actions.ink(PanelKind::Network, t);
    match variant {
        _ if is_compact => compact(ui, &face, r, ink),
        "details" => details(ui, &face, r, ink),
        _ => chip(ui, &face, r, ink),
    }
}

const LAYOUT: &str = r#"{"bar_layout":{"version":5,"main_screen":0,"entries":[
{"id":"speedtest","type":"widget","variant":"VARIANT","at":0},
{"id":"network","type":"widget","variant":"percent"},{"id":"hardware","type":"widget","variant":"rings"},
{"id":"clock","type":"widget","variant":"digital"}]}}"#;

fn fill(data: &mut BarData, state: &str, variant: &str) {
    data.layout = echo_core::settings::import::parse(&LAYOUT.replace("VARIANT", variant)).settings.bar_layout;
    // The importer always adds the pill; here it would only take room.
    data.layout.entries.retain(|e| e.id != "echo");
    data.speed = super::popups::speed_sample(state);
}

/// The popup and menu pictures; `None` for other views.
pub fn panel(view: &str, data: &mut BarData) -> Option<PanelKind> {
    let state = match view {
        "bar-speedtest-menu" => "face",
        "bar-speedtest-menu-running" => "running",
        _ => return None,
    };
    data.speed = super::popups::speed_sample(state);
    Some(PanelKind::BarMenu(MenuOf::SpeedTest, false))
}

/// Pictures of whole bars; `None` for other views.
pub fn render(view: &str, path: &Path, theme: &Theme, scale: f32, data: BarData) -> Option<Result<(), String>> {
    match view {
        "bar-speedtest" => Some(bars(path, theme, scale, data)),
        "bar-speedtest-popup" => Some(with_popup(path, theme, scale, data)),
        _ => None,
    }
}

/// Paints one bar into `strip`.
fn bar(canvas: &mut PainterCanvas, theme: &Theme, scale: f32, data: &BarData, strip: Rect) {
    use echo_ui::Canvas;
    canvas.fill_rrect(strip, 12.0, theme.bar_bg);
    Session::<Msg>::new().paint(canvas, theme, scale, &Input::default(), &[], strip, |ui| {
        view::bar(ui, data, strip.h > strip.w, 0.0, 0.0);
    });
}

const DESK: echo_gfx::Color = echo_gfx::Color { r: 0.1, g: 0.1, b: 0.11, a: 1.0 };
const STATES: [&str; 9] = ["idle", "face", "fast", "old", "connecting", "ping", "download", "running", "error"];

fn bars(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    const STEP: f32 = 70.0;
    const FLAT: f32 = 712.0;
    const SHORT: f32 = 400.0;
    data.clock = "21:14".into();
    data.readings.down = Some(3.4 * 1024.0 * 1024.0);
    data.readings.up = Some(120.0 * 1024.0);
    (data.readings.cpu, data.readings.ram) = (Some(37.0), Some(68.0));
    let n = STATES.len() as f32;
    let (w, h) = (16.0 + 2.0 * (FLAT + 8.0) + SHORT, 16.0 + n * STEP + 270.0);
    let bytes = echo_gfx::render_png(w, h, scale, Some(DESK), |p| {
        let mut canvas = PainterCanvas::new(p);
        for (i, state) in STATES.into_iter().enumerate() {
            let y = 8.0 + i as f32 * STEP;
            for (x, len, variant) in
                [(8.0, FLAT, "details"), (16.0 + FLAT, FLAT, "chip"), (24.0 + 2.0 * FLAT, SHORT - 16.0, "chip")]
            {
                fill(&mut data, state, variant);
                bar(&mut canvas, theme, scale, &data, Rect::new(x, y, len, 64.0));
            }
            bar(&mut canvas, theme, scale, &data, Rect::new(8.0 + i as f32 * STEP, 8.0 + n * STEP, 64.0, 262.0));
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

/// The popup over the widget it was opened from: with the last results and during a test.
fn with_popup(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    const GAP: f32 = 8.0;
    let (w, h) = (1080.0, 560.0);
    let bytes = echo_gfx::render_png(w, h, scale, Some(DESK), |p| {
        let mut canvas = PainterCanvas::new(p);
        for (i, (state, variant)) in
            [("face", "details"), ("running", "details"), ("error", "chip")].into_iter().enumerate()
        {
            fill(&mut data, state, variant);
            data.actions.open = Some(PanelKind::Network);
            let strip = Rect::new(8.0 + i as f32 * 358.0, h - 72.0, 348.0, 64.0);
            // Long enough for the wide face, cut to its column.
            let long = Rect::new(strip.x, strip.y, 712.0, strip.h);
            bar(&mut canvas, theme, scale, &data, long);
            use echo_ui::Canvas;
            canvas.fill_rrect(
                Rect::new(strip.right(), strip.y, 800.0, 72.0),
                0.0,
                Color { r: DESK.r, g: DESK.g, b: DESK.b, a: 1.0 },
            );
            let Some((pw, ph)) = super::popups::size(PanelKind::Network, &data) else { continue };
            let at = Rect::new(strip.x, strip.y - GAP - ph as f32, pw as f32, ph as f32);
            Session::<Msg>::new().paint(&mut canvas, theme, scale, &Input::default(), &[], at, |ui| {
                view::panel(ui, &data, PanelKind::Network);
            });
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_core::bar_menu::BarMenuAction;
    use echo_ui::{Frame, RecordingCanvas};

    const FLAT: Rect = Rect { x: 0.0, y: 0.0, w: 900.0, h: 64.0 };
    const SHORT: Rect = Rect { x: 0.0, y: 0.0, w: 500.0, h: 64.0 };
    const UPRIGHT: Rect = Rect { x: 0.0, y: 0.0, w: 64.0, h: 900.0 };

    fn frame(bounds: Rect, draw: impl FnMut(&mut Ui<Msg>)) -> Frame<Msg> {
        let mut session = Session::new();
        session.paint(&mut RecordingCanvas::new(), &Theme::dark(), 1.0, &Input::default(), &[], bounds, draw);
        session.frame().clone()
    }

    fn widget(data: &BarData, bounds: Rect) -> echo_ui::Hit<Msg> {
        let f = frame(bounds, |ui| {
            view::bar(ui, data, bounds.h > bounds.w, 0.0, 0.0);
        });
        let mut found = f.hits.iter().filter(|h| h.action == Some(Msg::Open(PanelKind::Network)));
        let hit = found.next().expect("the widget").clone();
        assert!(found.next().is_none(), "one button");
        hit
    }

    /// In every state and on every bar: one named button of a constant size that only opens the
    /// popup, with the same text as its tooltip.
    #[test]
    fn a_click_only_opens_the_popup_and_the_size_never_changes() {
        let mut data = BarData::default();
        for (bounds, variant, along) in
            [(FLAT, "chip", 84.0), (FLAT, "details", 168.0), (SHORT, "details", 48.0), (UPRIGHT, "chip", 48.0)]
        {
            for state in STATES {
                fill(&mut data, state, variant);
                let hit = widget(&data, bounds);
                assert_eq!(if bounds.h > bounds.w { hit.rect.h } else { hit.rect.w }, along, "{state}");
                assert!(hit.focusable && hit.name.starts_with("Speed test"), "{state}: {}", hit.name);
                assert_eq!(hit.tooltip.as_ref(), Some(&hit.name));
                let ago = ["face", "fast", "old", "error"].contains(&state);
                assert_eq!(hit.name.contains(" ago"), ago, "{state}: {}", hit.name);
            }
        }
    }

    /// The slots are fixed numbers, so the real font has to fit them in both languages.
    #[test]
    fn the_longest_texts_fit_their_slots() {
        let details = 168.0 - 36.0 - 6.0;
        echo_gfx::render_png(8.0, 8.0, 1.0, None, |p| {
            let width = |text: &str, size, weight| {
                let style = super::super::canvas::text_style(&TextStyle::new(size, weight), TextAlign::Start);
                p.measure_text(text, &style, None).map(|m| m.width)
            };
            let number = width("8888", LARGE, 600)?;
            let small = width("8888", SMALL, 600)?;
            assert!(ARROW + small <= 36.0, "compact {small}");
            assert!(30.0 + ARROW + number <= 84.0 - 6.0, "chip {number}");
            assert!(ARROW + number <= 46.0, "before the unit {number}");
            for (name, unit, line, phase) in [
                ("Speed test", "Mbit/s", "888 ms · 59 min ago", "Connecting…"),
                ("Спідтест", "Мбіт/с", "888 мс · 59 хв тому", "Вивантаження"),
            ] {
                assert!(29.0 + width(name, SMALL, 400)? <= 84.0 - 2.0, "{name}");
                assert!(2.0 * (ARROW + number) + 12.0 + width(unit, SMALL, 400)? <= details, "{unit}");
                assert!(width(line, SMALL, 400)? <= details && width(phase, SMALL, 400)? <= details, "{line}");
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn its_menu_starts_a_test_or_stops_the_one_under_way() {
        let mut data = BarData::default();
        for (view, name, action) in [
            ("bar-speedtest-menu", "Start test", BarMenuAction::StartSpeedTest),
            ("bar-speedtest-menu-running", "Stop test", BarMenuAction::StopSpeedTest),
        ] {
            let kind = panel(view, &mut data).unwrap();
            let (w, h) = view::bar_menu_size(MenuOf::SpeedTest, false);
            let f = frame(Rect::new(0.0, 0.0, w as f32, h as f32), |ui| view::panel(ui, &data, kind));
            let rows: Vec<_> = f.a11y_nodes.iter().filter(|n| n.role == Role::MenuItem).collect();
            assert_eq!((rows.len(), rows[0].name.as_str()), (5, name));
            assert!(f.hits.iter().any(|h| h.action == Some(Msg::BarMenu(action))));
            assert!(rows.iter().all(|r| r.rect.bottom() <= h as f32));
        }
    }

    /// A number that changes repaints its own place, not the bar.
    #[test]
    fn progress_repaints_only_the_widget() {
        use crate::shell::damage::{damage, Damage};
        let mut data = BarData::default();
        fill(&mut data, "download", "details");
        let at = widget(&data, FLAT).rect;
        let mut ops = |now: f64| {
            if let echo_core::speedtest::Stage::Running(live) = &mut data.speed.stage {
                live.now = now;
            }
            let mut canvas = RecordingCanvas::new();
            Session::<Msg>::new().paint(&mut canvas, &Theme::dark(), 1.0, &Input::default(), &[], FLAT, |ui| {
                view::bar(ui, &data, false, 0.0, 0.0);
            });
            canvas.ops
        };
        let Damage::Area(a) = damage(&ops(312.0), &ops(498.0)) else { panic!("one area") };
        assert!(a.x >= at.x - 1.0 && a.right() <= at.right() + 1.0 && a.w < 60.0, "{a:?} {at:?}");
    }
}
