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
    let mut top = hex(match scene.light {
        Daylight::Night => 0x11182f,
        Daylight::Evening => 0x171d3a,
        Daylight::Dawn => 0x655b80,
        Daylight::Day => 0x3d4a78,
    });
    let mut bottom = hex(match scene.light {
        Daylight::Night => 0x343e6a,
        Daylight::Evening => 0x3c4878,
        Daylight::Dawn => 0xc19a9d,
        Daylight::Day => 0x8b81a4,
    });
    match ui.theme().kind {
        echo_ui::ThemeKind::Midnight => {
            top = style::mix(top, hex(0x142c50), 0.35);
            bottom = style::mix(bottom, hex(0x28476c), 0.45);
        }
        echo_ui::ThemeKind::Light => {
            top = style::mix(top, hex(0x63769e), 0.20);
            bottom = style::mix(bottom, hex(0xb59eac), 0.20);
        }
        _ => {}
    }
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
        let midnight = ui.theme().kind == echo_ui::ThemeKind::Midnight;
        let landscape = |rgb| if midnight {
            style::mix(hex(rgb), hex(0x314e78), 0.42)
        } else { hex(rgb) };
        ui.path(
            "M0 16.08 C3.04 11.04 5.82 12.48 8.86 15.36 C12.66 18.96 15.44 9.12 19.24 12.24 C21.52 14.16 22.78 11.28 24 10.32 V24 H0 Z",
            r,
            landscape(0x8088b4),
        );
        ui.path(
            "M0 19.68 C3.80 15.84 7.59 20.64 11.90 18.24 C15.44 16.32 18.23 14.88 21.01 17.04 C22.53 18.24 23.54 16.80 24 16.08 V24 H0 Z",
            r,
            landscape(ground),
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
    let accent = p.ink3;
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
            ui.fill(Rect::new(r.x + 14.0, r.y + 20.0, 88.0, 112.0), 7.0, p.over(0x747fa6, 0.5));
            circle(ui, r.x + 72.0, r.y + 53.0, 15.0, hex(0xb8a88b));
            ui.path(
                "M0 24 V15 L8 5 L15 15 L20 10 L24 16 V24 Z",
                Rect::new(r.x + 14.0, r.y + 70.0, 88.0, 62.0),
                p.over(0x566793, 0.4),
            );
            return 166.0;
        }
        "recorder" => {
            ui.fill(Rect::new(r.x + 14.0, r.y + 20.0, 140.0, 112.0), 12.0, p.over(0x387b77, 0.18));
            ui.fill(Rect::new(r.x + 24.0, r.y + 30.0, 120.0, 18.0), 3.0, hex(0xac9e7d));
            for x in [r.x + 52.0, r.x + 115.0] {
                circle(ui, x, cy, 18.0, accent);
                circle(ui, x, cy, 7.0, hex(0x303648));
                ui.line(Point::new(x - 14.0, cy), Point::new(x + 14.0, cy), 2.0, hex(0x303648));
            }
            return 166.0;
        }
        "clipboard" => {
            ui.fill(Rect::new(r.x + 12.0, r.y + 16.0, r.w - 24.0, r.h - 32.0), 9.0, p.surface0);
            ui.fill(Rect::new(cx - 20.0, r.y + 7.0, 70.0, 14.0), 4.0, accent);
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
            return 166.0;
        }
        "downloads" => {
            ui.fill(Rect::new(r.x + 25.0, r.y + 22.0, 56.0, 58.0), 5.0, p.over(0x7d96bd, 0.24));
            ui.fill(Rect::new(r.x + 19.0, r.y + 30.0, 58.0, 62.0), 5.0, p.over(0x9fb4d4, 0.34));
            let ax = r.x + 48.0;
            ui.line(Point::new(ax, r.y + 40.0), Point::new(ax, r.y + 55.0), 2.0, accent);
            ui.line(Point::new(ax - 5.5, r.y + 50.0), Point::new(ax, r.y + 55.5), 2.0, accent);
            ui.line(Point::new(ax + 5.5, r.y + 50.0), Point::new(ax, r.y + 55.5), 2.0, accent);
            let tray = Rect::new(r.x + 14.0, r.y + 68.0, 68.0, 42.0);
            ui.fill(tray, 8.0, p.over(0x4b6387, 0.45));
            ui.fill(Rect::new(r.x + 35.0, r.y + 68.0, 26.0, 8.0), 4.0, p.over(0x9fb4d4, 0.34));
            ui.stroke(tray, 8.0, 1.0, p.tint(0.14));
            return 102.0;
        }
        _ => {}
    }
    14.0
}

pub(in crate::shell::chat) fn weather_icon(ui: &mut Ui<'_, Msg>, code: i32, day: bool, light_bg: bool, r: Rect) {
    let (gold, ink, cloud) = if light_bg {
        (hex(0xb45309), hex(0x40475e), hex(0xdde1f2))
    } else {
        (hex(0xffd589), hex(0xdde1f2), hex(0x40475e))
    };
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
            cloud,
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

/// The 8a card colours, with pale and navy counterparts rather than a shared grey wash.
pub(super) fn card_background(ui: &mut Ui<'_, Msg>, id: &str, r: Rect) {
    let (dark, light, midnight) = match id {
        "today" => ((0x3b3540, 0x302c36), (0xf2e4df, 0xeee7ed), (0x303047, 0x22283e)),
        "projects" => ((0x3a3a55, 0x282a39), (0xe4dff3, 0xeeebf7), (0x303456, 0x1e2943)),
        "rates" => ((0x35312f, 0x292a34), (0xf5e6cd, 0xf1ebdf), (0x363342, 0x222b41)),
        "forecast" | "weather" => ((0x2d3249, 0x35384f), (0xe1e9fa, 0xdce4f5), (0x202f50, 0x2b3d60)),
        "timer" => ((0x3a2d3a, 0x2b2934), (0xf6e2e9, 0xf0e5ee), (0x342d4a, 0x232a43)),
        "recorder" => ((0x2b3b40, 0x272e35), (0xdcefe9, 0xe5eeef), (0x203b47, 0x1b2c40)),
        "sudoku" => ((0x3b2e43, 0x2c2935), (0xefdeee, 0xeee4f2), (0x34304e, 0x252a45)),
        "news" => ((0x303a3c, 0x292e36), (0xe4eee9, 0xedf1ef), (0x233744, 0x1b2b40)),
        "system" => ((0x2e3941, 0x282d38), (0xe0edf3, 0xe9eef6), (0x23394f, 0x1b2b43)),
        "limits" => ((0x3b303c, 0x2e2b38), (0xf3e1e9, 0xeee6f1), (0x352e4b, 0x242b45)),
        "music" => ((0x34394b, 0x2c2e3d), (0xe5e5f2, 0xedeaf4), (0x293856, 0x202c46)),
        "clipboard" => ((0x373039, 0x2d2b31), (0xf0e6e2, 0xf2edef), (0x303148, 0x212a40)),
        "downloads" => ((0x2b3544, 0x252a36), (0xdfe9f5, 0xe9eef6), (0x1f324d, 0x1b2840)),
        "map" => ((0x2e393b, 0x2a2f33), (0xe1ede5, 0xe9eeed), (0x203947, 0x1b2c3e)),
        _ => ((0x2d3244, 0x272a37), (0xe0e9f3, 0xe9edf5), (0x243652, 0x1c2941)),
    };
    let (a, b) = match ui.theme().kind {
        echo_ui::ThemeKind::Dark => dark,
        echo_ui::ThemeKind::Light => light,
        echo_ui::ThemeKind::Midnight => midnight,
        echo_ui::ThemeKind::HighContrast => {
            ui.fill(r, 16.0, ui.theme().card);
            return;
        }
    };
    ui.clip(r, 16.0, |ui| {
        for i in 0..48 {
            ui.fill(
                Rect::new(r.x, r.y + r.h * i as f32 / 48.0, r.w, r.h / 48.0 + 1.0),
                0.0,
                style::mix(hex(a), hex(b), i as f32 / 47.0),
            );
        }
    });
}

pub(super) fn sudoku(ui: &mut Ui<'_, Msg>, r: Rect, p: Palette, game: &echo_core::widgets::sudoku::SudokuState) {
    let size = (r.h - 24.0).min(128.0);
    let x = r.x + 14.0;
    let y = r.center().y - size / 2.0;
    let cell = size / 9.0;
    for (i, c) in game.grid.iter().enumerate().take(81) {
        if c.value != 0 {
            style::centered(
                ui,
                &c.value.to_string(),
                Rect::new(x + (i % 9) as f32 * cell, y + (i / 9) as f32 * cell, cell, cell),
                text((cell * 0.76).min(11.0), if c.fixed { 700 } else { 500 }),
                if c.fixed { p.ink2 } else { p.ink3 },
            );
        }
    }
    for i in 0..=9 {
        let off = i as f32 * cell;
        let thick = i % 3 == 0;
        let color = if thick { p.ink3 } else { p.tint(0.25) };
        let width = if thick { 2.0 } else { 0.6 };
        ui.line(Point::new(x + off, y), Point::new(x + off, y + size), width, color);
        ui.line(Point::new(x, y + off), Point::new(x + size, y + off), width, color);
    }
    let tx = x + size + 14.0;
    let tw = (r.right() - tx - 14.0).max(0.0);
    let top = r.center().y - 50.0;
    style::label(ui, tr("DAILY SUDOKU"), Rect::new(tx, top, tw, 18.0), text(11.0, 700), p.ink3);
    style::label(ui, tr(game.difficulty.label()), Rect::new(tx, top + 21.0, tw, 34.0), text(26.0, 700), p.ink1);
    let filled = game.grid.iter().filter(|c| c.value != 0).count().to_string();
    let status = if game.has_progress() || game.resumed || game.won {
        echo_core::i18n::tr_args("{n}/81 filled", &[("n", &filled)])
    } else {
        tr("Puzzle of the day").into()
    };
    style::label(ui, &status, Rect::new(tx, top + 58.0, tw, 18.0), text(11.0, 400), p.ink3);
    style::label(ui, tr("Play →"), Rect::new(tx, top + 81.0, tw, 19.0), text(13.0, 700), p.ink1);
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};

    #[test]
    fn sudoku_has_real_digits_balanced_insets_and_readable_labels_in_every_size_and_theme() {
        let mut game = echo_core::widgets::sudoku::SudokuState::daily(echo_core::ics::Date::new(2026, 12, 31));
        game.seconds = 120;
        let cell = game.grid.iter().position(|c| !c.fixed).unwrap();
        game.grid[cell].value = game.solution[cell];
        let filled = game.grid.iter().filter(|c| c.value != 0).count();
        for theme in [Theme::dark(), Theme::light(), Theme::midnight()] {
            for width in [309.0, 628.0, 947.0] {
                for editing in [false, true] {
                    let r = Rect::new(0.0, 0.0, width, if editing { 116.0 } else { 152.0 });
                    let mut canvas = RecordingCanvas::new();
                    Session::new().run(&mut canvas, &theme, 1.0, &Input::default(), r, |ui| {
                        sudoku(ui, r, palette(ui), &game);
                    });
                    let digits = canvas.ops.iter().filter(|op| matches!(op, DrawOp::Text { text, .. } if text.len() == 1 && text.as_bytes()[0].is_ascii_digit())).count();
                    assert_eq!(digits, filled);
                    let mut top = f32::MAX;
                    let mut bottom = f32::MIN;
                    for op in &canvas.ops {
                        if let DrawOp::Line { a, b, .. } = op {
                            top = top.min(a.y.min(b.y));
                            bottom = bottom.max(a.y.max(b.y));
                        }
                    }
                    assert!(((top - r.y) - (r.bottom() - bottom)).abs() < 0.01);
                    assert!(canvas
                        .ops
                        .iter()
                        .any(|op| matches!(op, DrawOp::Text { text, .. } if text == tr("Play →"))));
                    assert!(canvas
                        .ops
                        .iter()
                        .any(|op| matches!(op, DrawOp::Text { text, .. } if text.contains("/81"))));
                    assert!(
                        canvas
                            .ops
                            .iter()
                            .filter(|op| matches!(op, DrawOp::Line { width, .. } if *width == 2.0))
                            .count()
                            == 8
                    );
                }
            }
        }
    }

    #[test]
    fn weather_icon_adapts_to_light_background_and_keeps_dark_palette() {
        let r = Rect::new(0.0, 0.0, 22.0, 22.0);
        let bounds = Rect::new(0.0, 0.0, 40.0, 40.0);
        let draw = |code, day, light_bg| {
            let mut canvas = RecordingCanvas::new();
            Session::<Msg>::new().run(&mut canvas, &Theme::light(), 1.0, &Input::default(), bounds, |ui| {
                weather_icon(ui, code, day, light_bg, r);
            });
            canvas.ops
        };
        let dark_sun = draw(0, true, false);
        assert!(dark_sun.iter().any(|op| matches!(op, DrawOp::FillRRect { color, .. } if *color == hex(0xffd589))));
        let dark_rain = draw(61, true, false);
        assert!(dark_rain.iter().any(|op| matches!(op, DrawOp::Line { color, .. } if *color == hex(0xdde1f2))));
        let dark_snow = draw(71, true, false);
        assert!(dark_snow.iter().any(|op| matches!(op, DrawOp::FillRRect { color, .. } if *color == hex(0xdde1f2))));

        let light_card = hex(0xe1e9fa);
        for (code, day) in [(0, true), (61, true), (71, true)] {
            let ops = draw(code, day, true);
            assert!(ops.iter().all(|op| match op {
                DrawOp::FillRRect { color, .. } | DrawOp::Line { color, .. } => {
                    echo_ui::contrast(*color, light_card) >= 3.0
                }
                _ => true,
            }));
        }
    }
}
