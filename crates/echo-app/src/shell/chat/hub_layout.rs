//! The scrolling hub viewport and pinned tools. Data stays in the parent module.
use super::*;
use crate::shell::feature_marks as marks;

pub(in crate::shell::chat) fn palette(ui: &Ui<'_, Msg>) -> Palette {
    let mut p = Palette::of(ui.theme());
    let (base, field, muted) = match ui.theme().kind {
        echo_ui::ThemeKind::Light => (0xf2f3f7, 0xe7eaf2, 0x51546b),
        echo_ui::ThemeKind::Midnight => (0x101a2e, 0x19273f, 0xb1c2df),
        echo_ui::ThemeKind::Dark => (0x1b1d25, 0x242733, 0xb4b9cb),
        echo_ui::ThemeKind::HighContrast => return p,
    };
    p.surface0 = hex(base);
    p.surface1 = hex(field);
    p.ink3 = hex(muted);
    p
}
impl ChatView {
    pub(in crate::shell::chat) fn paint_home(&mut self, ui: &mut Ui<'_, Msg>, data: &ChatData<'_>, rect: Rect) {
        let p = palette(ui);
        let w = (rect.w - 32.0).max(1.0);
        let columns = if w >= 840.0 {
            3
        } else if w >= 550.0 {
            2
        } else {
            1
        };
        let cw = (w - 10.0 * (columns - 1) as f32) / columns as f32;
        let base_sky_h: f32 = if rect.h < 360.0 {
            144.0
        } else if columns == 1 {
            184.0
        } else {
            200.0
        };
        let preview = self.hub.preview();
        let rows = hub::place(&preview, columns).iter().map(|p| p.row + 1).max().unwrap_or(0);
        let spare_count =
            hub::CATALOGUE.into_iter().filter(|id| *id != "weather" && !preview.iter().any(|c| c.id == *id)).count();
        let add_cols = (w / 170.0).floor().max(1.0) as usize;
        let add_h = if self.hub.editing { 32.0 + spare_count.div_ceil(add_cols) as f32 * 40.0 } else { 0.0 };
        let viewport = Rect::new(rect.x, rect.y, rect.w, (rect.h - 52.0).max(0.0));
        // Spare height belongs to the landscape; the tools keep the window's bottom margin.
        let sky_h = base_sky_h.max(viewport.h - rows as f32 * 162.0 - add_h);
        self.hub.viewport = viewport;
        self.hub.drag_input(ui, columns, cw, Point::new(rect.x + 16.0, rect.y + sky_h + 10.0));
        self.hub.hits.clear();
        self.hub.layers.clear();
        // The weather is part of the sky now; keep its saved entry for compatibility.
        let cards: Vec<_> = self
            .hub
            .preview()
            .into_iter()
            .enumerate()
            .map(|(i, mut c)| {
                if c.id == "weather" {
                    c.id = "forecast".into();
                }
                (i, c)
            })
            .collect();
        let visible_cards: Vec<_> = cards.iter().map(|(_, c)| c.clone()).collect();
        let placements = hub::place(&visible_cards, columns);
        let rows = placements.iter().map(|p| p.row + 1).max().unwrap_or(0);
        let spare: Vec<_> = hub::CATALOGUE
            .into_iter()
            .filter(|id| *id != "weather" && !cards.iter().any(|(_, c)| c.id == *id))
            .collect();
        let tools: Vec<_> = std::iter::once("timer")
            .chain(self.hub.tools.iter().copied())
            .map(|id| {
                let title = match id {
                    "filesearch" => "File search",
                    "calculator" => "Calculator",
                    "ipcalc" => "IP calc",
                    "password" => "Passwords",
                    "sudoku" => "Sudoku",
                    "map" => "Map",
                    _ => "Timer 5 min",
                };
                let width = ui.canvas().measure_text(tr(title), &text(11.0, 500)).x + 36.0;
                (id, title, width)
            })
            .collect();
        let compact_tools = tools.iter().map(|(_, _, width)| width + 6.0).sum::<f32>() > w - 106.0;
        let tool_width = ((w - 106.0) / tools.len().max(1) as f32).max(24.0);
        let sky_h = base_sky_h.max(viewport.h - rows as f32 * 162.0 - add_h);
        let total = sky_h + rows as f32 * 162.0 + add_h;
        self.hub.max_scroll = (total - viewport.h).max(0.0);
        self.hub.offset = self.hub.offset.clamp(0.0, self.hub.max_scroll);
        let x = rect.x + 16.0;
        let top = rect.y - self.hub.offset;
        let (date, hour, minute) = hub::local_date((data.now / 1_000_000_000) as i64 + data.zone_secs);
        self.sudoku.prepare_daily(date);
        let weekday = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
            [echo_core::calendar::weekday_monday_first(date.year, date.month, date.day)];
        let weather = data.widgets.get("hub:weather").and_then(|w| {
            if let Widget::Weather { state: Load::Ready(w), .. } = w {
                Some(w)
            } else {
                None
            }
        });
        let solar =
            weather.and_then(|w| Some((hub::clock_minutes(&w.sky.sunrise)?, hub::clock_minutes(&w.sky.sunset)?)));
        let (city_date, city_hour, city_minute) = weather
            .and_then(|w| w.sky.utc_offset_seconds)
            .map(|offset| hub::local_date((data.now / 1_000_000_000) as i64 + i64::from(offset)))
            .unwrap_or((date, hour, minute));
        let scene = hub::scene(
            city_date.month,
            weather.and_then(|w| w.sky.latitude),
            city_hour * 60 + city_minute,
            solar,
            weather.and_then(|w| w.sky.code),
        );
        let name = hub::display_name(&self.hub.name, &self.hub.account);
        let greeting = format!("{}{}{}", tr(hub::greeting(hour)), if name.is_empty() { "" } else { ", " }, name);
        let timer = self.hub.external.get("timer").is_some_and(|c| !c.big.is_empty());
        ui.fill(rect, 0.0, p.surface0);
        ui.clip(viewport, 0.0, |ui| {
            let sky = Rect::new(x, top, w, sky_h);
            art::sky(ui, sky, scene);
            let weather_hit =
                style::hit(ui, "sky-weather", sky, tr("Open weather forecast"), Msg::OpenWidget("weather"));
            let white = hex(0xffffff);
            let text_w = if columns == 1 { w - 40.0 } else { w - 190.0 };
            style::label(
                ui,
                &format!(
                    "{}, {} {} · {hour:02}:{minute:02}",
                    tr(weekday),
                    tr(echo_core::calendar::month_name(date.month)),
                    date.day
                ),
                Rect::new(x + 22.0, top + 15.0, if columns == 1 { text_w - 110.0 } else { text_w }, 19.0),
                text(11.0, 700),
                white,
            );
            style::label(
                ui,
                &greeting,
                Rect::new(x + 22.0, top + 34.0, text_w, 44.0),
                text(if columns == 1 { 25.0 } else { 34.0 }, 700),
                white,
            );
            if sky_h >= 164.0 {
                let line = self
                    .hub
                    .external
                    .get("today")
                    .and_then(|c| c.rows.first())
                    .map(|(name, at)| format!("{at} · {name}"))
                    .or_else(|| {
                        timer.then(|| {
                            let time = &self.hub.external["timer"].big;
                            echo_core::i18n::tr_args("Timer: {time} remaining", &[("time", time)])
                        })
                    });
                if let Some(line) = line {
                    style::label(ui, &line, Rect::new(x + 22.0, top + 78.0, text_w, 22.0), text(13.0, 400), white);
                }
            }
            if columns == 1 {
                let label =
                    weather.map_or_else(|| tr("Pick a city").to_owned(), |w| format!("{:.0}° · {}", w.temp, w.city));
                right(ui, &label, Rect::new(sky.right() - 128.0, top + 15.0, 108.0, 19.0), text(11.0, 500), white);
            }
            if columns > 1 {
                if let Some(weather) = weather {
                    right(
                        ui,
                        &format!("{:.0}°", weather.temp),
                        Rect::new(sky.right() - 160.0, top + 12.0, 140.0, 58.0),
                        text(44.0, 300),
                        white,
                    );
                    right(
                        ui,
                        &format!("{} · {}", weather.condition, weather.city),
                        Rect::new(sky.right() - 240.0, top + 66.0, 220.0, 20.0),
                        text(11.0, 400),
                        white,
                    );
                } else {
                    right(
                        ui,
                        tr("Pick a city"),
                        Rect::new(sky.right() - 160.0, top + 32.0, 140.0, 28.0),
                        text(12.0, 600),
                        white,
                    );
                }
            }
            if let Some(weather) = weather {
                let city_date_string = format!("{:04}-{:02}-{:02}", city_date.year, city_date.month, city_date.day);
                let hours = hub::upcoming_hours(&weather.hourly, &city_date_string, city_hour);
                let count = hours.len().min(if columns == 1 { 5 } else { 8 });
                if count > 0 {
                    let strip = Rect::new(
                        x + 14.0,
                        sky.bottom() - if sky_h < 200.0 { 74.0 } else { 94.0 },
                        (w - 28.0).min(540.0),
                        if sky_h < 200.0 { 66.0 } else { 82.0 },
                    );
                    ui.fill(strip, 14.0, hex(0x212438).with_alpha(0.78));
                    let gap = if sky_h < 200.0 { 0.0 } else { 7.0 };
                    let content_h = 15.0 + gap + 26.0 + gap + 18.0;
                    let content_y = strip.center().y - content_h / 2.0;
                    for (j, h) in hours.iter().take(count).enumerate() {
                        let col = strip.w / count as f32;
                        let hx = strip.x + j as f32 * col;
                        let time = h.time.get(11..16).unwrap_or("");
                        style::centered(ui, time, Rect::new(hx, content_y, col, 15.0), text(10.0, 400), white);
                        art::weather_icon(
                            ui,
                            h.code,
                            h.is_day,
                            false,
                            Rect::new(hx + col / 2.0 - 11.0, content_y + 15.0 + gap, 22.0, 22.0),
                        );
                        {
                            style::centered(
                                ui,
                                &format!("{:.0}°", h.temp),
                                Rect::new(hx, content_y + content_h - 18.0, col, 18.0),
                                text(if sky_h < 200.0 { 11.0 } else { 14.0 }, 700),
                                white,
                            );
                        }
                        let id = ui.make_id(&format!("hour-{j}"));
                        ui.a11y_text(
                            id,
                            echo_ui::Role::Text,
                            &format!(
                                "{time}: {} {:.0}°",
                                echo_brain::feeds::weather::condition(
                                    h.code,
                                    if echo_core::i18n::language() == echo_core::i18n::Language::Uk {
                                        "uk"
                                    } else {
                                        "en"
                                    }
                                ),
                                h.temp
                            ),
                            Rect::new(hx, strip.y, col, strip.h),
                        );
                    }
                }
            }
            style::focus_ring(ui, &weather_hit, 20.0);
            let grid_y = sky.bottom() + 10.0;
            let mut draw_order: Vec<_> = cards.iter().zip(&placements).collect();
            draw_order.sort_by_key(|((_, card), _)| self.hub.drag.as_ref().is_some_and(|d| d.id == card.id));
            for ((i, card), place) in draw_order {
                let r = Rect::new(
                    x + place.column as f32 * (cw + 10.0),
                    grid_y + place.row as f32 * 162.0,
                    place.width as f32 * (cw + 10.0) - 10.0,
                    152.0,
                );
                let held = self.hub.drag.as_ref().is_some_and(|d| d.id == card.id);
                if held {
                    ui.stroke(r.deflate(echo_ui::Insets::all(3.0)), 14.0, 1.0, ui.theme().accent.with_alpha(0.5));
                }
                let r = self.hub.floating(&card.id, r);
                let record = (card.id == "music" && r.w >= 270.0).then(|| art::record_rect(r));
                let layer = Layer {
                    id: card.id.clone(),
                    rect: r.inflate(6.0),
                    held,
                    record,
                    spinning: hub::record_spins(
                        self.hub.music.as_ref().is_some_and(|m| m.playing),
                        true,
                        record.is_some_and(|d| d.intersect(&viewport).w > 0.0 && d.intersect(&viewport).h > 0.0),
                        self.hub.spring.is_none(),
                    ),
                };
                ui.canvas().push_clip(layer.rect, 0.0);
                self.hub.layers.push(layer);
                ui.with_id(&card.id, |ui| {
                    let (title, _, _, _, empty) = appearance(&card.id);
                    let id = ui.make_id("open");
                    let accessible = if card.id == "music" {
                        if self.hub.music.is_some() {
                            echo_core::music_player::playing_name(&self.hub.player, false)
                        } else {
                            hub::player_label(&self.hub.player)
                        }
                    } else {
                        tr(title).into()
                    };
                    let mut spec =
                        echo_ui::Spec::clickable(echo_ui::Role::Button, accessible.clone(), action(&card.id));
                    if card.id == "music" {
                        spec.tooltip = if self.hub.music.is_some() {
                            Some(accessible)
                        } else {
                            match &self.hub.player {
                                hub::PlayerChoice::Unset => Some(tr("Choose a music player").into()),
                                hub::PlayerChoice::Nothing => None,
                                hub::PlayerChoice::App(_) => Some(accessible),
                            }
                        };
                    }
                    spec.draggable = true;
                    if held {
                        spec.cursor = echo_ui::Cursor::Move;
                    }
                    let hit = ui.widget(id, r, spec);
                    self.hub.hits.insert(id, (card.id.clone(), r));
                    if held {
                        ui.canvas().shadow(
                            r,
                            16.0,
                            &echo_ui::Shadow { dy: 2.0, blur: 10.0, color: hex(0x000000).with_alpha(0.4) },
                        );
                    }
                    art::card_background(ui, &card.id, r);
                    ui.stroke(r, 16.0, 1.0, p.tint(if hit.hovered { 0.3 } else { 0.14 }));
                    ui.clip(r, 16.0, |ui| {
                        if card.id == "sudoku" {
                            let area = Rect::new(r.x, r.y, r.w, r.h - if self.hub.editing { 36.0 } else { 0.0 });
                            art::sudoku(ui, area, p, &self.sudoku);
                            return;
                        }
                        let key = format!("hub:{}", card.id);
                        let value = self
                            .hub
                            .external
                            .get(card.id.as_str())
                            .cloned()
                            .unwrap_or_else(|| content(data.widgets.get(&key), (data.now / 1_000_000) as i64));
                        let left = if r.w < 270.0 {
                            14.0
                        } else {
                            art::object(ui, &card.id, r, p, date, &value).min(r.w * 0.56)
                        };
                        let title_x = if card.id == "clipboard" {
                            r.x + left + 8.0
                        } else if left > 20.0 && card.id != "today" {
                            r.x + left
                        } else {
                            r.x + 14.0
                        };
                        if card.id == "news" {
                            ui.canvas().serif_text(
                                tr("The Daily Echo"),
                                Rect::new(title_x, r.y + 6.0, r.w - 28.0, 20.0),
                                13.0,
                                700,
                                p.ink1,
                            );
                        } else if card.id == "music" {
                            let title_text = tr(title).to_uppercase();
                            let change_w =
                                (ui.canvas().measure_text(tr("Change"), &text(10.5, 600)).x.ceil() + 14.0).max(46.0);
                            let title_w = ui.canvas().measure_text(&title_text, &text(11.0, 700)).x;
                            let avail = r.right() - title_x - 10.0;
                            let btn_w = if avail >= title_w + change_w + 6.0 { change_w } else { 22.0 };
                            style::label(
                                ui,
                                &title_text,
                                Rect::new(title_x, r.y + 8.0, (avail - btn_w - 6.0).max(20.0), 20.0),
                                text(11.0, 700),
                                p.ink3,
                            );
                        } else if card.id != "map" && (card.id != "today" || r.w < 270.0) {
                            style::label(
                                ui,
                                &if card.id == "rates" && !value.note.is_empty() {
                                    value.note.split('·').next().unwrap_or("").trim().to_uppercase()
                                } else {
                                    tr(title).to_uppercase()
                                },
                                Rect::new(
                                    title_x,
                                    r.y + if card.id == "clipboard" { 26.0 } else { 8.0 },
                                    r.right() - title_x - 12.0,
                                    20.0,
                                ),
                                text(11.0, 700),
                                p.ink3,
                            );
                            if card.id == "downloads" && !self.hub.editing {
                                if let Some(tone) = marks::tone("hub:downloads") {
                                    marks::dot(ui, r.right() - 12.0, r.y + 18.0, tone);
                                }
                            }
                        }
                        let body_top = if card.id == "today" && r.w >= 270.0 {
                            8.0
                        } else if card.id == "news" {
                            30.5
                        } else if card.id == "clipboard" {
                            48.0
                        } else if card.id == "map" {
                            14.0
                        } else {
                            34.0
                        };
                        let body_bottom = if self.hub.editing { 46.0 } else { 14.0 };
                        let body = Rect::new(
                            r.x + left,
                            r.y + body_top,
                            r.w - left - 14.0,
                            (r.h - body_top - body_bottom).max(0.0),
                        );
                        let row_limit = if self.hub.editing {
                            if card.id == "news" {
                                1
                            } else {
                                2
                            }
                        } else {
                            3
                        };
                        let mut count = value.rows.len().min(row_limit);
                        let headline_h = if card.id == "news" && count > 0 {
                            ui.canvas().measure_serif(&value.rows[0].0, body.w, 17.0, 700).y
                        } else {
                            0.0
                        };
                        // Keep the same rhythm when fewer stories are available; centre the shorter group.
                        let mut news_gap = 0.0;
                        if card.id == "news" && count > 0 {
                            let line_h = ui.canvas().measure_serif("M", body.w, 17.0, 700).y;
                            let further = if headline_h > line_h * 1.5 { 2 } else { 3 };
                            count = value.rows.len().min(if self.hub.editing { 1 } else { further + 1 });
                            news_gap =
                                ((body.h - headline_h - further as f32 * 19.0 - 1.0) / (further + 3) as f32).max(0.0);
                        }
                        let dl_limit = if self.hub.editing { 2 } else { echo_core::downloads::HUB_ROWS };
                        let dl_count = self.hub.downloads.files.len().min(dl_limit);
                        let height = match card.id.as_str() {
                            "downloads" => {
                                if dl_count > 0 {
                                    dl_count as f32 * 24.0 - 2.0
                                } else {
                                    24.0
                                }
                            }
                            "rates" if !value.big.is_empty() => {
                                if self.hub.editing {
                                    55.0
                                } else {
                                    81.0
                                }
                            }
                            "clipboard" if count > 0 => count as f32 * 29.0 - 4.0,
                            "map" => 27.0,
                            "system" => {
                                if matches!(data.widgets.get(&key), Some(Widget::Hardware { state: Load::Ready(_) })) {
                                    92.0
                                } else {
                                    24.0
                                }
                            }
                            "forecast" => {
                                if weather.is_some_and(|w| w.sky.daily.len() > 1) {
                                    if body.h >= 85.0 {
                                        85.0
                                    } else {
                                        54.0
                                    }
                                } else {
                                    24.0
                                }
                            }
                            "limits" if count > 0 => count as f32 * 32.0 - 4.0,
                            "music" if count > 0 => {
                                if self.hub.music.is_some() {
                                    88.0
                                } else {
                                    54.0
                                }
                            }
                            "news" if count > 0 => {
                                headline_h
                                    + if count > 1 {
                                        1.0 + (count - 1) as f32 * 19.0 + count as f32 * news_gap
                                    } else {
                                        0.0
                                    }
                            }
                            _ if count > 0 => count as f32 * 32.0 - 4.0,
                            _ if !value.big.is_empty() => {
                                if self.hub.editing || value.note.is_empty() {
                                    48.0
                                } else {
                                    81.0
                                }
                            }
                            _ => 24.0,
                        };
                        let inner = centered_body(body, height);
                        ui.clip(inner, 0.0, |ui| {
                            if card.id == "downloads" {
                                paint_downloads(ui, &self.hub.downloads, dl_count, inner, p);
                            } else if card.id == "rates" && !value.big.is_empty() {
                                let perf_x = r.x + r.w * 0.56;
                                let left_w = (perf_x - 10.0 - inner.x).max(40.0);
                                let main = Rect::new(inner.x, inner.y, left_w, 55.0);
                                let size = fit_size(ui.canvas(), 38.0, 12.0, main.w, |c, s| {
                                    c.measure_text(&value.big, &text(s, 700)).x
                                });
                                style::label(ui, &value.big, main, text(size, 700), p.ink1);
                                if !self.hub.editing {
                                    let source = value.note.split_once('·').map_or("", |(_, source)| source.trim());
                                    let note_rect = Rect::new(inner.x, inner.bottom() - 20.0, left_w, 20.0);
                                    let note_size = if source.is_empty() {
                                        10.0
                                    } else {
                                        fit_size(ui.canvas(), 10.0, 7.0, note_rect.w, |c, s| {
                                            c.measure_text(source, &text(s, 400)).x
                                        })
                                    };
                                    style::label(ui, source, note_rect, text(note_size, 400), p.ink3);
                                }
                                let stub_x = perf_x + 10.0;
                                let stub_w = (inner.right() - stub_x).max(20.0);
                                let stub_h = value.rows.len().min(2) as f32 * 30.0 - 10.0;
                                let stub_center = r.y + (r.h - if self.hub.editing { 39.0 } else { 0.0 }) / 2.0;
                                for (j, (code, rate)) in value.rows.iter().take(2).enumerate() {
                                    let y = (stub_center - stub_h / 2.0).max(inner.y) + j as f32 * 30.0;
                                    let row_size = fit_size(ui.canvas(), 10.0, 5.0, stub_w, |c, s| {
                                        c.measure_text(code, &text(s, 600)).x
                                            + 6.0
                                            + c.measure_text(rate, &text(s, 400)).x
                                    });
                                    let code_w = ui.canvas().measure_text(code, &text(row_size, 600)).x;
                                    let rate_w = ui.canvas().measure_text(rate, &text(row_size, 400)).x;
                                    let code_box_w =
                                        (code_w + 2.0).min((stub_w - rate_w - 4.0).max(stub_w * 0.35)).max(1.0);
                                    let rate_x = stub_x + code_box_w + 2.0;
                                    let rate_box_w = (inner.right() - rate_x).max(1.0);
                                    style::label(
                                        ui,
                                        code,
                                        Rect::new(stub_x, y, code_box_w, 20.0),
                                        text(row_size, 600),
                                        p.ink1,
                                    );
                                    right(
                                        ui,
                                        rate,
                                        Rect::new(rate_x, y, rate_box_w, 20.0),
                                        text(row_size, 400),
                                        p.ink3,
                                    );
                                }
                            } else if card.id == "clipboard" && !value.rows.is_empty() {
                                for (j, (line, _)) in
                                    value.rows.iter().take(if self.hub.editing { 2 } else { 3 }).enumerate()
                                {
                                    let strip =
                                        Rect::new(inner.x + 8.0, inner.y + j as f32 * 29.0, inner.w - 16.0, 25.0);
                                    ui.fill(strip, 5.0, p.tint(0.10));
                                    style::label(
                                        ui,
                                        line,
                                        Rect::new(strip.x + 9.0, strip.y, strip.w - 18.0, strip.h),
                                        text(11.0, 400),
                                        p.ink1,
                                    );
                                }
                            } else if card.id == "map" {
                                let map_label = if value.note.is_empty() { tr("Open map") } else { &value.note };
                                let chip_w =
                                    (ui.canvas().measure_text(map_label, &text(12.0, 600)).x + 20.0).min(inner.w);
                                let chip = Rect::new(inner.x, inner.y, chip_w, 27.0);
                                ui.fill(chip, 6.0, p.surface1);
                                style::label(
                                    ui,
                                    map_label,
                                    Rect::new(chip.x + 10.0, chip.y, chip.w - 20.0, chip.h),
                                    text(12.0, 600),
                                    p.ink1,
                                );
                            } else if card.id == "system" {
                                paint_system(ui, data.widgets.get(&key), inner, p);
                            } else if card.id == "forecast" {
                                paint_forecast(ui, weather, inner, p);
                            } else if card.id == "limits" && !value.rows.is_empty() {
                                paint_limits(ui, &value, inner, p);
                            } else if card.id == "music" && !value.rows.is_empty() {
                                let (title, artist) = &value.rows[0];
                                style::label(
                                    ui,
                                    title,
                                    Rect::new(inner.x, inner.y, inner.w, 30.0),
                                    text(14.0, 700),
                                    p.ink1,
                                );
                                style::label(
                                    ui,
                                    artist,
                                    Rect::new(inner.x, inner.y + 30.0, inner.w, 24.0),
                                    text(11.0, 400),
                                    p.ink3,
                                );
                                if let Some(music) = &self.hub.music {
                                    music_controls(ui, music, Rect::new(inner.x, inner.y + 56.0, inner.w, 32.0));
                                }
                            } else if !value.rows.is_empty() {
                                for (j, (label, note)) in value.rows.iter().take(count).enumerate() {
                                    let y = inner.y
                                        + if card.id == "news" && j > 0 {
                                            headline_h + 2.0 * news_gap + 1.0 + (j - 1) as f32 * (19.0 + news_gap)
                                        } else {
                                            j as f32 * 32.0
                                        };
                                    if card.id == "news" {
                                        if j == 1 {
                                            ui.line(
                                                Point::new(inner.x, inner.y + headline_h + news_gap + 0.5),
                                                Point::new(inner.right(), inner.y + headline_h + news_gap + 0.5),
                                                1.0,
                                                p.tint(0.17),
                                            );
                                        }
                                        ui.canvas().serif_text(
                                            label,
                                            Rect::new(inner.x, y, inner.w, if j == 0 { headline_h } else { 19.0 }),
                                            if j == 0 { 17.0 } else { 12.0 },
                                            if j == 0 { 700 } else { 400 },
                                            p.ink1,
                                        );
                                    } else {
                                        style::label(
                                            ui,
                                            label,
                                            Rect::new(inner.x, y, inner.w * 0.66, 28.0),
                                            text(12.0, 600),
                                            p.ink1,
                                        );
                                        right(
                                            ui,
                                            note,
                                            Rect::new(inner.x + inner.w * 0.66, y, inner.w * 0.34, 28.0),
                                            text(11.0, 400),
                                            p.ink3,
                                        );
                                    }
                                }
                            } else if !value.big.is_empty() {
                                style::label(
                                    ui,
                                    &value.big,
                                    Rect::new(inner.x, inner.y, inner.w, 48.0),
                                    text(36.0, 700),
                                    p.ink1,
                                );
                                if !self.hub.editing && !value.note.is_empty() {
                                    style::label(
                                        ui,
                                        &value.note,
                                        Rect::new(inner.x, inner.y + 54.0, inner.w, 27.0),
                                        text(11.0, 400),
                                        p.ink3,
                                    );
                                }
                            } else if card.id == "music" {
                                let label = hub::player_label(&self.hub.player);
                                match &self.hub.player {
                                    hub::PlayerChoice::Unset => {
                                        style::label(
                                            ui,
                                            &label,
                                            Rect::new(inner.x, inner.y, inner.w, 24.0),
                                            text(11.0, 400),
                                            p.ink3,
                                        );
                                    }
                                    choice => {
                                        let icon = Rect::new(inner.x, inner.y + 2.0, 20.0, 20.0);
                                        match (choice, self.hub.player_icon) {
                                            (hub::PlayerChoice::App(_), Some(id)) => ui.image(id, icon),
                                            (hub::PlayerChoice::Nothing, _) => {
                                                crate::shell::lucide::draw(
                                                    ui,
                                                    crate::shell::lucide::Icon::Ban,
                                                    icon,
                                                    15.0,
                                                    p.ink3,
                                                );
                                            }
                                            _ => {
                                                crate::shell::lucide::draw(
                                                    ui,
                                                    crate::shell::lucide::Icon::Music,
                                                    icon,
                                                    15.0,
                                                    p.ink3,
                                                );
                                            }
                                        }
                                        let ink =
                                            if matches!(choice, hub::PlayerChoice::Nothing) { p.ink3 } else { p.ink1 };
                                        style::label(
                                            ui,
                                            &label,
                                            Rect::new(icon.right() + 6.0, inner.y, (inner.w - 26.0).max(1.0), 24.0),
                                            text(11.5, 500),
                                            ink,
                                        );
                                    }
                                }
                            } else {
                                style::label(
                                    ui,
                                    if value.note.is_empty() { tr(empty) } else { &value.note },
                                    Rect::new(inner.x, inner.y, inner.w, 24.0),
                                    text(11.0, 400),
                                    p.ink3,
                                );
                            }
                        });
                    });
                    if card.id == "music" {
                        let left_edge = if r.w < 270.0 { r.x + 14.0 } else { r.x + 166.0 };
                        let title_text = tr(title).to_uppercase();
                        let change_w =
                            (ui.canvas().measure_text(tr("Change"), &text(10.5, 600)).x.ceil() + 14.0).max(46.0);
                        let title_w = ui.canvas().measure_text(&title_text, &text(11.0, 700)).x;
                        let avail = r.right() - left_edge - 10.0;
                        let show_text = avail >= title_w + change_w + 6.0;
                        let btn_w = if show_text { change_w } else { 22.0 };
                        let change_rect = Rect::new(r.right() - btn_w - 8.0, r.y + 6.0, btn_w, 22.0);
                        let mut spec =
                            echo_ui::Spec::clickable(echo_ui::Role::Button, tr("Change player"), Msg::HubChoosePlayer);
                        spec.tooltip = Some(tr("Change player").into());
                        let change_id = ui.make_id("hub-music-change");
                        let change_hit = ui.widget(change_id, change_rect, spec);
                        ui.fill(
                            change_rect,
                            7.0,
                            if self.hub.player_picker.open {
                                ui.theme().accent.with_alpha(0.25)
                            } else {
                                p.tint(if change_hit.hovered { 0.16 } else { 0.08 })
                            },
                        );
                        if show_text {
                            style::centered(ui, tr("Change"), change_rect, text(10.5, 600), p.ink1);
                        } else {
                            crate::shell::lucide::draw(
                                ui,
                                crate::shell::lucide::Icon::Sliders,
                                change_rect,
                                12.0,
                                p.ink1,
                            );
                        }
                        style::focus_ring(ui, &change_hit, 7.0);
                    }
                    if card.id == "rates" {
                        for y in [r.y, r.bottom()] {
                            art::circle(ui, r.x + r.w * 0.56, y, 9.0, p.surface0);
                        }
                    }
                    style::focus_ring(ui, &hit, 16.0);
                    if self.hub.editing {
                        if card.id == "rates" {
                            let choose_r = Rect::new(r.right() - 86.0, r.y + 5.0, 78.0, 24.0);
                            control(
                                ui,
                                "hub-rates-choose",
                                tr("Choose"),
                                tr("Choose currencies"),
                                choose_r,
                                Msg::HubChooseRates,
                                self.hub.rates_choosing,
                            );
                            if ui.input().pointer.is_some_and(|p| choose_r.contains(p)) || self.hub.rates_choosing {
                                marks::mark(&["hub:rates"]);
                            } else if let Some(tone) = marks::tone("hub:rates") {
                                marks::dot(ui, choose_r.right() - 6.0, choose_r.y + 6.0, tone);
                            }
                        }
                        dashed(ui, r, p);
                        let bar = Rect::new(r.x + 7.0, r.bottom() - 39.0, r.w - 14.0, 32.0);
                        ui.fill(bar, 8.0, p.surface0);
                        let bw = (bar.w - 7.0) / 6.0;
                        for j in 0..6 {
                            let (label, name, msg, selected) = match j {
                                0 => ("‹", tr("Move earlier"), Msg::HubEdit(Edit::Move(*i, false)), false),
                                1 => ("›", tr("Move later"), Msg::HubEdit(Edit::Move(*i, true)), false),
                                5 => ("×", tr("Remove card"), Msg::HubEdit(Edit::Remove(*i)), false),
                                _ => {
                                    let size = Size::ALL[j - 2];
                                    (
                                        size.label(),
                                        tr(size.label()),
                                        Msg::HubEdit(Edit::Resize(*i, size)),
                                        card.size.spans() == size.spans(),
                                    )
                                }
                            };
                            control(
                                ui,
                                &format!("edit-{j}"),
                                label,
                                &format!("{}: {name}", tr(title)),
                                Rect::new(bar.x + 3.0 + j as f32 * (bw + 1.0), bar.y + 2.0, bw, 28.0),
                                msg,
                                selected,
                            );
                        }
                    }
                });
                ui.canvas().pop_clip();
            }
            if self.hub.editing {
                let y = grid_y + rows as f32 * 162.0;
                style::label(ui, tr("Add a card"), Rect::new(x, y, w, 24.0), text(12.0, 700), p.ink3);
                for (i, id) in spare.iter().enumerate() {
                    let btn_r = Rect::new(
                        x + (i % add_cols) as f32 * (w / add_cols as f32),
                        y + 30.0 + (i / add_cols) as f32 * 40.0,
                        w / add_cols as f32 - 8.0,
                        32.0,
                    );
                    control(
                        ui,
                        &format!("add-{id}"),
                        &format!("+ {}", tr(appearance(id).0)),
                        tr(appearance(id).0),
                        btn_r,
                        Msg::HubEdit(Edit::Add((*id).into())),
                        false,
                    );
                    if *id == "downloads" {
                        if ui.input().pointer.is_some_and(|p| btn_r.contains(p)) {
                            marks::mark(&["hub:downloads"]);
                        } else if let Some(tone) = marks::tone("hub:downloads") {
                            marks::dot(ui, btn_r.right() - 8.0, btn_r.y + 8.0, tone);
                        }
                    }
                }
            }
        });
        let footer_y = viewport.bottom() + 10.0;
        ui.fill(Rect::new(rect.x, footer_y - 10.0, rect.w, rect.bottom() - footer_y + 10.0), 0.0, p.surface0);
        let mut tool_x = x;
        for (id, title, width) in &tools {
            let width = if compact_tools { tool_width - 6.0 } else { *width };
            let r = Rect::new(tool_x, footer_y, width, 38.0);
            tool_x += width + 6.0;
            let c = HOME.iter().find(|c| c.0 == *id).unwrap_or(&HOME[0]);
            let hit = style::hit(ui, &format!("tool-{id}"), r, tr(c.1), Msg::OpenWidget(c.0));
            ui.fill(r, 10.0, p.surface1);
            ui.stroke(r, 10.0, 1.0, p.tint(0.13));
            style::glyph(ui, c.3, Point::new(r.x + 14.0, r.center().y), 11.0, p.ink3);
            if !compact_tools {
                style::label(ui, tr(title), Rect::new(r.x + 27.0, r.y, r.w - 30.0, r.h), text(11.0, 500), p.ink1);
            }
            style::focus_ring(ui, &hit, 10.0);
        }
        let cust_r = Rect::new(x + w - 96.0, footer_y, 96.0, 38.0);
        control(
            ui,
            "customize",
            tr(if self.hub.editing { "Done" } else { "Customize" }),
            tr("Customize"),
            cust_r,
            Msg::HubCustomize,
            self.hub.editing,
        );
        if !self.hub.editing {
            if let Some(tone) = marks::tone("hub:customize") {
                marks::dot(ui, cust_r.right() - 7.0, cust_r.y + 7.0, tone);
            }
        }
        if self.hub.editing && self.hub.rates_choosing {
            self.paint_rates_choice(ui, rect);
        }
        if self.hub.player_picker.open {
            self.paint_player_choice(ui, rect);
        }
    }
}
fn music_controls(ui: &mut Ui<'_, Msg>, music: &crate::shell::actions_view::MusicView, r: Rect) {
    use crate::shell::lucide::{self, Icon};
    use echo_core::bar_actions::MediaCommand;
    for (i, (key, icon, name, command, enabled)) in [
        ("previous", Icon::SkipBack, "Previous track", MediaCommand::Previous, music.can_prev),
        (
            "play-pause",
            if music.playing { Icon::Pause } else { Icon::Play },
            if music.playing { "Pause" } else { "Play" },
            MediaCommand::PlayPause,
            music.can_play_pause,
        ),
        ("next", Icon::SkipForward, "Next track", MediaCommand::Next, music.can_next),
    ]
    .into_iter()
    .enumerate()
    {
        let step = (r.w / 3.0).min(34.0);
        let at = Rect::new(r.x + i as f32 * step, r.y, (step - 4.0).max(1.0), 32.0);
        ui.fill(at, 6.0, ui.theme().text.with_alpha(0.06));
        if enabled {
            let hit = style::hit(ui, key, at, tr(name), Msg::HubMedia(command));
            style::focus_ring(ui, &hit, 6.0);
        } else {
            let id = ui.make_id(key);
            ui.disabled(true, |ui| {
                ui.widget(id, at, echo_ui::Spec::clickable(echo_ui::Role::Button, tr(name), Msg::HubMedia(command)));
            });
        }
        lucide::draw(ui, icon, at, 16.0, if enabled { ui.theme().text } else { ui.theme().text_faint });
    }
}

fn dashed(ui: &mut Ui<'_, Msg>, r: Rect, p: Palette) {
    for x in (10..r.w as usize - 10).step_by(12) {
        for y in [r.y + 1.0, r.bottom() - 1.0] {
            ui.line(Point::new(r.x + x as f32, y), Point::new(r.x + x as f32 + 6.0, y), 1.0, p.ink3);
        }
    }
    for y in (10..r.h as usize - 10).step_by(12) {
        for x in [r.x + 1.0, r.right() - 1.0] {
            ui.line(Point::new(x, r.y + y as f32), Point::new(x, r.y + y as f32 + 6.0), 1.0, p.ink3);
        }
    }
}
fn paint_system(ui: &mut Ui<'_, Msg>, widget: Option<&Widget>, r: Rect, p: Palette) {
    let Some(Widget::Hardware { state: Load::Ready(hw) }) = widget else {
        style::label(ui, tr("Open system monitor"), r, text(12.0, 500), p.ink3);
        return;
    };
    let memory = (hw.ram_total_gb > 0.0).then_some(hw.ram_used_gb / hw.ram_total_gb * 100.0);
    let disk = hw.disks.first().and_then(|(_, used, total)| (*total > 0.0).then(|| used / total * 100.0));
    for (i, (label, value, color)) in
        [(tr("Processor"), Some(hw.cpu), 0x94b8a9), (tr("Memory"), memory, 0x8aafbf), (tr("Disk"), disk, 0xb2a3ca)]
            .into_iter()
            .enumerate()
    {
        let w = r.w / 3.0;
        let c = Point::new(r.x + w * (i as f32 + 0.5), r.y + 29.5);
        ui.canvas().arc(c, 26.0, -90.0, 360.0, 7.0, p.tint(0.1));
        if let Some(value) = value {
            ui.canvas().arc(c, 26.0, -90.0, (value.clamp(0.0, 100.0) * 3.6) as f32, 7.0, hex(color));
        }
        style::centered(
            ui,
            &value.map_or_else(|| "—".into(), |v| format!("{v:.0}%")),
            Rect::new(c.x - w / 2.0, c.y - 14.0, w, 28.0),
            text(13.0, 700),
            p.ink1,
        );
        style::centered(ui, label, Rect::new(c.x - w / 2.0, r.y + 70.0, w, 22.0), text(10.0, 400), p.ink3);
    }
}
fn paint_forecast(ui: &mut Ui<'_, Msg>, weather: Option<&echo_core::widgets::Weather>, r: Rect, p: Palette) {
    let days = weather.map(|w| w.sky.daily.as_slice()).unwrap_or_default();
    if days.len() <= 1 {
        style::label(ui, tr("Open weather forecast"), r, text(12.0, 500), p.ink3);
        return;
    }
    let light_bg = ui.theme().kind == echo_ui::ThemeKind::Light;
    for (i, d) in days.iter().skip(1).take(5).enumerate() {
        let w = r.w / 5.0;
        let x = r.x + i as f32 * w;
        let label = echo_core::weather::weekday(&d.date).unwrap_or("");
        style::centered(ui, label, Rect::new(x, r.y, w, 20.0), text(10.0, 600), p.ink3);
        art::weather_icon(ui, d.code, true, light_bg, Rect::new(x + w / 2.0 - 11.0, r.y + 32.0, 22.0, 22.0));
        if r.h >= 85.0 {
            style::centered(ui, &format!("{:.0}°", d.max), Rect::new(x, r.y + 65.0, w, 20.0), text(13.0, 700), p.ink1);
        }
    }
}
fn paint_limits(ui: &mut Ui<'_, Msg>, value: &Content, r: Rect, p: Palette) {
    for (i, (name, note)) in value.rows.iter().take(if r.h < 90.0 { 2 } else { 3 }).enumerate() {
        let y = r.y + i as f32 * 32.0;
        style::label(ui, name, Rect::new(r.x, y, r.w * 0.68, 14.0), text(10.0, 600), p.ink1);
        right(ui, note, Rect::new(r.x + r.w * 0.68, y, r.w * 0.32, 14.0), text(9.0, 400), p.ink3);
        let percent = note.split_whitespace().find_map(|s| s.strip_suffix('%').and_then(|s| s.parse::<f32>().ok()));
        for j in 0..12 {
            let cell = Rect::new(r.x + j as f32 * (r.w.min(200.0) / 12.0), y + 18.0, r.w.min(200.0) / 12.0 - 3.0, 10.0);
            ui.fill(
                cell,
                2.0,
                if percent.is_some_and(|v| j as f32 / 12.0 < v / 100.0) {
                    hex(if i == 2 { 0xb88999 } else { 0xb39b80 })
                } else {
                    p.tint(0.13)
                },
            );
        }
    }
}

fn fit_size(
    canvas: &mut dyn echo_ui::Canvas,
    max_size: f32,
    min_size: f32,
    avail_w: f32,
    mut measure: impl FnMut(&mut dyn echo_ui::Canvas, f32) -> f32,
) -> f32 {
    if avail_w <= 0.0 {
        return max_size;
    }
    let target = (avail_w - 2.0).max(1.0);
    let mut size = max_size;
    let mut w = measure(canvas, size);
    if w <= target {
        return size;
    }
    size = (size * target / w).clamp(min_size, max_size);
    for _ in 0..24 {
        w = measure(canvas, size);
        if w <= target || size <= min_size {
            break;
        }
        let step = (size * 0.04).max(0.25);
        size = (size * target / w).min(size - step).max(min_size);
    }
    size
}

fn right(ui: &mut Ui<'_, Msg>, s: &str, r: Rect, style: echo_ui::TextStyle, color: echo_ui::Color) {
    ui.draw_text(s, r, &style, color, echo_ui::TextOpts { align: echo_ui::TextAlign::End, ellipsis: true });
}

// A block occupies its natural height; spare space belongs equally to both edges.
fn centered_body(body: Rect, height: f32) -> Rect {
    Rect::new(body.x, body.center().y - height / 2.0, body.w, height)
}

fn paint_downloads(
    ui: &mut Ui<'_, Msg>,
    downloads: &echo_core::downloads::DownloadsData,
    count: usize,
    inner: Rect,
    p: Palette,
) {
    use echo_core::downloads::{fit_filename, format_size, DownloadsStatus};
    if count == 0 {
        let msg = match downloads.status {
            DownloadsStatus::Loading => tr("Loading…"),
            DownloadsStatus::Unavailable => tr("Downloads folder unavailable"),
            DownloadsStatus::Ready => tr("No files in Downloads"),
        };
        style::label(ui, msg, Rect::new(inner.x, inner.y, inner.w, 24.0), text(11.0, 400), p.ink3);
        return;
    }
    for (j, file) in downloads.files.iter().take(count).enumerate() {
        let row_r = Rect::new(inner.x, inner.y + j as f32 * 24.0, inner.w, 22.0);
        ui.with_id(&("dl", j), |ui| {
            let hit = style::hit(ui, "open", row_r, &file.name, Msg::HubOpenDownload(j));
            if hit.hovered || hit.pressed {
                ui.fill(row_r, 5.0, p.tint(if hit.pressed { 0.16 } else { 0.09 }));
            }
            style::focus_ring(ui, &hit, 5.0);
        });
        crate::shell::lucide::draw(
            ui,
            crate::shell::lucide::file_kind_icon(file.kind),
            Rect::new(row_r.x + 2.0, row_r.y + 4.0, 14.0, 14.0),
            13.0,
            p.ink3,
        );
        let size_str = format_size(file.size);
        let size_w = (ui.canvas().measure_text(&size_str, &text(10.5, 400)).x.ceil() + 4.0).min(56.0);
        right(
            ui,
            &size_str,
            Rect::new(row_r.right() - size_w - 2.0, row_r.y, size_w, row_r.h),
            text(10.5, 400),
            p.ink3,
        );
        let name_x = row_r.x + 20.0;
        let name_w = (row_r.right() - size_w - 8.0 - name_x).max(20.0);
        let shown = fit_filename(&file.name, name_w, |s| ui.canvas().measure_text(s, &text(11.5, 500)).x);
        style::label(ui, &shown, Rect::new(name_x, row_r.y, name_w, row_r.h), text(11.5, 500), p.ink1);
    }
}
