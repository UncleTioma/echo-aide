//! Static, layered landscapes and object silhouettes for the home hub.
use super::*;
use echo_core::hub::{Daylight, Scene, Season, SkyWeather};
use echo_ui::Color;

pub(super) fn record_rect(card: Rect) -> Rect {
    Rect::new(card.x + 40.0, card.center().y - 57.0, 114.0, 114.0)
}

pub(super) fn circle(ui: &mut Ui<'_, Msg>, x: f32, y: f32, radius: f32, color: Color) {
    ui.fill(Rect::new(x - radius, y - radius, radius * 2.0, radius * 2.0), radius, color);
}
pub(super) fn sky(ui: &mut Ui<'_, Msg>, r: Rect, scene: Scene) {
    let night = matches!(scene.light, Daylight::Night | Daylight::Evening);
    let top = hex(match scene.light {
        Daylight::Night => 0x11182f,
        Daylight::Evening => 0x171d3a,
        Daylight::Dawn => 0x655b80,
        Daylight::Day => 0x3d4a78,
    });
    let bottom = hex(match scene.light {
        Daylight::Night => 0x343e6a,
        Daylight::Evening => 0x3c4878,
        Daylight::Dawn => 0xc19a9d,
        Daylight::Day => 0x8b81a4,
    });
    ui.clip(r, 20.0, |ui| {
        for i in 0..40 {
            ui.fill(
                Rect::new(r.x, r.y + r.h * i as f32 / 40.0, r.w, r.h / 40.0 + 1.0),
                0.0,
                style::mix(top, bottom, i as f32 / 39.0),
            );
        }
        let sx = r.x + r.w * 0.77;
        let sy = r.y
            + if night {
                80.0
            } else if scene.light == Daylight::Dawn {
                100.0
            } else {
                44.0
            };
        circle(ui, sx, sy, 58.0, hex(0xffe2b0).with_alpha(0.15));
        circle(ui, sx, sy, 30.0, hex(if night { 0xededff } else { 0xffe2b0 }));
        if night {
            circle(ui, sx + 12.0, sy - 8.0, 27.0, top);
        }
        {
            for i in 0..19 {
                let x = r.x + r.w * (0.4 + ((i * 37) % 59) as f32 / 100.0);
                let y = r.y + 12.0 + ((i * 29) % 125) as f32;
                if (x - sx).hypot(y - sy) > 62.0 {
                    circle(ui, x, y, 1.3, hex(0xffffff).with_alpha(0.65));
                }
            }
        }
        if scene.weather != SkyWeather::Clear {
            for (x, y) in [(0.64, 22.0), (0.91, 62.0)] {
                let cx = r.x + r.w * x;
                let cy = r.y + y;
                ui.path(
                    "M0 18 C0 12 3 10 6 12 C6 4 13 2 16 7 C22 2 26 13 24 18 Z",
                    Rect::new(cx - 54.0, cy - 20.0, 114.0, 48.0),
                    hex(0xbac0df).with_alpha(if night { 0.16 } else { 0.26 }),
                );
            }
        }
        let ground = match scene.season {
            Season::Winter => {
                if night {
                    0x9199be
                } else {
                    0xdfe3f3
                }
            }
            Season::Spring => 0x8eaaa0,
            Season::Summer => 0x829786,
            Season::Autumn => 0xbba08e,
        };
        ui.path(
            "M0 16.08 C3.04 11.04 5.82 12.48 8.86 15.36 C12.66 18.96 15.44 9.12 19.24 12.24 C21.52 14.16 22.78 11.28 24 10.32 V24 H0 Z",
            r,
            hex(0x8088b4),
        );
        ui.path(
            "M0 19.68 C3.80 15.84 7.59 20.64 11.90 18.24 C15.44 16.32 18.23 14.88 21.01 17.04 C22.53 18.24 23.54 16.80 24 16.08 V24 H0 Z",
            r,
            hex(ground),
        );
        for (x, y, size) in [(0.66, 0.48, 48.0), (0.695, 0.61, 28.0), (0.93, 0.44, 54.0), (0.964, 0.62, 26.0)] {
            let tx = r.x + r.w * x;
            let ty = r.y + r.h * y;
            if scene.season == Season::Winter {
                ui.path("M12 0 L18 10 H16 L22 24 H2 L8 10 H6 Z", Rect::new(tx - 15.0, ty, 30.0, size), hex(0x3b4268));
            } else {
                ui.fill(Rect::new(tx - 2.0, ty + size * 0.4, 4.0, size * 0.6), 0.0, hex(0x57505e));
                let foliage = hex(if night {
                    0x36435b
                } else {
                    match scene.season {
                        Season::Spring => 0x90ad9c,
                        Season::Summer => 0x54796b,
                        Season::Autumn => 0xb08c74,
                        Season::Winter => 0x3b4268,
                    }
                });
                circle(ui, tx, ty + size * 0.3, size * 0.36, foliage);
                if scene.season == Season::Spring {
                    for dx in [-7.0, 6.0] {
                        circle(ui, tx + dx, ty + size * 0.25, 3.0, hex(0xd6b5c5));
                    }
                }
            }
        }
        let hx = r.x + r.w * 0.80;
        let hy = r.bottom() - 87.0;
        ui.path("M0 12 L12 0 L24 12 V24 H0 Z", Rect::new(hx, hy - 12.0, 54.0, 47.0), hex(0x4a466b));
        ui.line(Point::new(hx - 5.0, hy + 13.0), Point::new(hx + 27.0, hy - 12.0), 5.0, hex(0xf4f5fb));
        ui.line(Point::new(hx + 27.0, hy - 12.0), Point::new(hx + 59.0, hy + 13.0), 5.0, hex(0xf4f5fb));
        ui.fill(Rect::new(hx + 18.0, hy + 15.0, 13.0, 12.0), 2.0, hex(0xffd982));
        match scene.weather {
            SkyWeather::Rain | SkyWeather::Storm | SkyWeather::Snow => {
                for i in 0..35 {
                    let x = r.x + r.w * (0.45 + ((i * 17) % 55) as f32 / 100.0);
                    let y = r.y + 45.0 + ((i * 31) % 130) as f32;
                    if scene.weather == SkyWeather::Snow {
                        circle(ui, x, y, 2.0, hex(0xf1f2ff).with_alpha(0.7));
                    } else {
                        ui.line(Point::new(x, y), Point::new(x - 3.0, y + 10.0), 1.2, hex(0xbac5e8).with_alpha(0.5));
                    }
                }
                if scene.weather == SkyWeather::Storm {
                    ui.path(
                        "M14 0 L5 14 H12 L9 24 L21 9 H14 Z",
                        Rect::new(r.x + r.w * 0.92, r.y + 32.0, 20.0, 40.0),
                        hex(0xffdf9d),
                    );
                }
            }
            SkyWeather::Fog => {
                for i in 0..4 {
                    ui.fill(
                        Rect::new(r.x, r.y + 80.0 + i as f32 * 27.0, r.w, 16.0),
                        8.0,
                        hex(0xd4d8e6).with_alpha(0.16),
                    );
                }
            }
            _ => {}
        }
    });
}

/// An object reserves its left half; its values and empty-state action remain on the right.
pub(super) fn object(
    ui: &mut Ui<'_, Msg>,
    id: &str,
    r: Rect,
    p: Palette,
    date: echo_core::ics::Date,
    value: &Content,
) -> f32 {
    let cx = r.x + 77.0;
    let cy = r.y + 76.0;
    let muted = p.tint(0.09);
    let accent = hex(0x9facc8);
    match id {
        "today" => {
            ui.fill(Rect::new(r.x, r.y, 92.0, 31.0), 0.0, hex(0x7d5868));
            style::centered(
                ui,
                &tr(echo_core::calendar::month_name(date.month)).to_uppercase(),
                Rect::new(r.x + 3.0, r.y + 3.0, 86.0, 25.0),
                text(10.0, 700),
                hex(0xffffff),
            );
            style::centered(
                ui,
                &date.day.to_string(),
                Rect::new(r.x + 4.0, r.y + 43.0, 84.0, 66.0),
                text(52.0, 700),
                p.ink1,
            );
            let weekday = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
                [echo_core::calendar::weekday_monday_first(date.year, date.month, date.day)];
            style::centered(ui, tr(weekday), Rect::new(r.x + 4.0, r.y + 110.0, 84.0, 20.0), text(10.0, 600), p.ink3);
            for y in (34..148).step_by(8) {
                ui.line(
                    Point::new(r.x + 93.0, r.y + y as f32),
                    Point::new(r.x + 93.0, r.y + y as f32 + 4.0),
                    1.0,
                    p.tint(0.2),
                );
            }
            return 108.0;
        }
        "projects" => {
            let light = ui.theme().kind == echo_ui::ThemeKind::Light;
            let tab = hex(if light { 0xd7d9e8 } else { 0x3b3b57 });
            let body = hex(if light { 0xe8e9f1 } else { 0x303043 });
            ui.fill(r, 0.0, p.surface0);
            ui.fill(Rect::new(r.x, r.y, 120.0, 45.0), 13.0, tab);
            ui.fill(Rect::new(r.x, r.y + 22.0, r.w, r.h - 22.0), 16.0, body);
            ui.fill(Rect::new(r.x, r.y + 22.0, 120.0, 20.0), 0.0, body);
        }
        "news" => {
            for y in [27.0, 30.0] {
                ui.line(Point::new(r.x + 13.0, r.y + y), Point::new(r.right() - 13.0, r.y + y), 1.0, p.tint(0.17));
            }
        }
        "rates" => {
            for y in (12..148).step_by(10) {
                ui.line(
                    Point::new(r.x + r.w * 0.56, r.y + y as f32),
                    Point::new(r.x + r.w * 0.56, r.y + y as f32 + 5.0),
                    1.0,
                    hex(0xb7a385).with_alpha(0.5),
                );
            }
        }
        "timer" => {
            circle(ui, cx, cy, 60.0, muted);
            for n in 0..12 {
                let a = n as f32 * std::f32::consts::TAU / 12.0;
                ui.line(
                    Point::new(cx + a.sin() * 46.0, cy - a.cos() * 46.0),
                    Point::new(cx + a.sin() * 52.0, cy - a.cos() * 52.0),
                    2.0,
                    accent,
                );
            }
            if let Some(seconds) = value.big.split(':').try_fold(0_u32, |time, part| {
                part.parse::<u32>().ok().map(|part| time.saturating_mul(60).saturating_add(part))
            }) {
                let a = (seconds as f32 / 3600.0).min(1.0) * std::f32::consts::TAU;
                ui.canvas().arc(Point::new(cx, cy), 36.0, -90.0, a.to_degrees(), 18.0, hex(0xba909f).with_alpha(0.65));
                ui.line(Point::new(cx, cy), Point::new(cx + a.sin() * 40.0, cy - a.cos() * 40.0), 4.0, accent);
            }
            circle(ui, cx, cy, 13.0, p.ink2);
            return 154.0;
        }
        "music" => {
            ui.clip(record_rect(r), 0.0, |ui| {
                circle(ui, cx + 20.0, cy, 57.0, p.surface0);
                for rad in [33.0, 41.0, 49.0, 55.0] {
                    ui.canvas().arc(Point::new(cx + 20.0, cy), rad, 0.0, 360.0, 1.0, p.tint(0.13));
                }
                ui.canvas().arc(Point::new(cx + 20.0, cy), 45.0, -55.0, 35.0, 2.0, p.tint(0.45));
                circle(ui, cx + 20.0, cy, 18.0, hex(0xad9386));
                circle(ui, cx + 28.0, cy - 8.0, 3.0, hex(0xeee0c3));
            });
            ui.fill(Rect::new(r.x + 14.0, r.y + 20.0, 88.0, 112.0), 7.0, hex(0x414968));
            circle(ui, r.x + 72.0, r.y + 53.0, 15.0, hex(0xb8a88b));
            ui.path(
                "M0 24 V15 L8 5 L15 15 L20 10 L24 16 V24 Z",
                Rect::new(r.x + 14.0, r.y + 70.0, 88.0, 62.0),
                hex(0x303650),
            );
            return 172.0;
        }
        "recorder" => {
            ui.fill(Rect::new(r.x + 14.0, r.y + 20.0, 140.0, 112.0), 12.0, hex(0x202c32));
            ui.fill(Rect::new(r.x + 24.0, r.y + 30.0, 120.0, 18.0), 3.0, hex(0xac9e7d));
            for x in [r.x + 52.0, r.x + 115.0] {
                circle(ui, x, cy, 18.0, accent);
                circle(ui, x, cy, 7.0, hex(0x303648));
                ui.line(Point::new(x - 14.0, cy), Point::new(x + 14.0, cy), 2.0, hex(0x303648));
            }
            return 172.0;
        }
        "clipboard" => {
            ui.fill(Rect::new(r.x + 12.0, r.y + 16.0, r.w - 24.0, r.h - 32.0), 9.0, p.surface0);
            ui.fill(Rect::new(cx - 20.0, r.y + 7.0, 70.0, 14.0), 4.0, accent);
        }
        "sudoku" => {
            let size = 120.0;
            let x = r.x + 14.0;
            let y = r.center().y - size / 2.0;
            for i in 0..=9 {
                let off = i as f32 * size / 9.0;
                let width = if i % 3 == 0 { 1.7 } else { 0.6 };
                ui.line(Point::new(x + off, y), Point::new(x + off, y + size), width, p.tint(0.35));
                ui.line(Point::new(x, y + off), Point::new(x + size, y + off), width, p.tint(0.35));
            }
            return 154.0;
        }
        "map" => {
            for i in 0..4 {
                ui.line(
                    Point::new(r.x + i as f32 * 85.0, r.y),
                    Point::new(r.x + 48.0 + i as f32 * 85.0, r.bottom()),
                    6.0,
                    muted,
                );
            }
            ui.line(Point::new(r.x, r.y + 100.0), Point::new(r.right(), r.y + 67.0), 12.0, hex(0x426071));
            style::glyph(ui, MAP_PIN, Point::new(r.right() - 65.0, r.y + 52.0), 27.0, hex(0xb8889a));
        }
        "speedtest" => {
            ui.canvas().arc(Point::new(cx, r.y + 105.5), 59.0, 180.0, 180.0, 13.0, muted);
            if let Ok(speed) = value.big.parse::<f64>() {
                let share = echo_core::speedtest::gauge_share(speed);
                let a = std::f32::consts::PI * (1.0 - share);
                ui.canvas().arc(Point::new(cx, r.y + 105.5), 59.0, 180.0, 180.0 * share, 13.0, hex(0x80c7ba));
                ui.line(
                    Point::new(cx, r.y + 105.5),
                    Point::new(cx + a.cos() * 48.0, r.y + 105.5 - a.sin() * 48.0),
                    4.0,
                    accent,
                );
            }
            return 172.0;
        }
        _ => {}
    }
    14.0
}

pub(super) fn weather_icon(ui: &mut Ui<'_, Msg>, code: i32, day: bool, r: Rect) {
    let gold = hex(0xffd589);
    let ink = hex(0xdde1f2);
    let clear = code == 0;
    if clear || code < 3 {
        if day {
            circle(ui, r.x + 10.0, r.y + 9.0, 4.0, gold);
            for n in 0..8 {
                let a = n as f32 * std::f32::consts::TAU / 8.0;
                ui.line(
                    Point::new(r.x + 10.0 + a.sin() * 6.0, r.y + 9.0 + a.cos() * 6.0),
                    Point::new(r.x + 10.0 + a.sin() * 8.0, r.y + 9.0 + a.cos() * 8.0),
                    1.2,
                    gold,
                );
            }
        } else {
            ui.canvas().arc(Point::new(r.x + 12.0, r.y + 10.0), 7.0, 35.0, 270.0, 1.5, ink);
            ui.canvas().arc(Point::new(r.x + 16.0, r.y + 6.0), 7.0, 65.0, 150.0, 1.5, ink);
        }
    }
    if !clear {
        ui.path(
            "M4 21 C0 21 0 14 5 14 C4 8 12 6 15 11 C21 8 26 17 21 21 Z",
            Rect::new(r.x, r.y + 4.0, r.w, r.h - 4.0),
            ink,
        );
        ui.path(
            "M4 21 C0 21 0 14 5 14 C4 8 12 6 15 11 C21 8 26 17 21 21 Z",
            Rect::new(r.x + 1.5, r.y + 6.0, r.w - 3.0, r.h - 7.0),
            hex(0x40475e),
        );
    }
    if code >= 51 {
        for n in 0..3 {
            let x = r.x + 5.0 + n as f32 * 5.0;
            if matches!(code, 71..=77 | 85 | 86) {
                circle(ui, x, r.bottom() + 2.0, 1.3, ink);
            } else {
                ui.line(Point::new(x, r.bottom()), Point::new(x - 1.5, r.bottom() + 3.0), 1.0, ink);
            }
        }
    }
}
