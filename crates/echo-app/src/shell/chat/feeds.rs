//! The weather and news tabs.

use super::drawer::Outcome;
use super::style::{self, hex, mono, text, Palette};
use super::tabs::{chip, heading, PanelMsg};
use super::view::{ChatView, Msg};
use echo_core::{
    i18n::tr,
    widgets::{Load, Widget},
};
use echo_ui::{Point, Rect, ThemeKind, Ui};

impl ChatView {
    pub(super) fn weather_tab(
        &mut self,
        ui: &mut Ui<'_, Msg>,
        widget: Option<&Widget>,
        area: Rect,
        out: &mut Outcome,
    ) -> f32 {
        let p = Palette::of(ui.theme());
        let yellow = hex(0xfde047);
        let (city, state) = match widget {
            Some(Widget::Weather { city, state }) => (city.clone(), Some(state)),
            _ => (None, None),
        };
        let default = self.panel.default_city.clone();
        let city = city.unwrap_or_else(|| default.clone());
        let is_default = city.to_lowercase() == default.to_lowercase();
        let sub = tr("Forecast & temperature");
        heading(ui, Rect::new(area.x, area.y, area.w - 40.0, 37.0), ('\u{E706}', 0xfacc15), tr("Weather"), sub);
        let refresh = Rect::new(area.right() - 27.0, area.y + 5.0, 26.0, 26.0);
        let name = tr("Refresh");
        style::icon(ui, "weather-refresh", refresh, '\u{E72C}', 14.0, name, Msg::Panel(PanelMsg::WeatherRefresh));

        let y = area.y + 50.0;
        let name_w = style::width_of(ui, &city, text(11.5, 400));
        style::label(ui, &city, Rect::new(area.x, y, name_w, 18.0), text(11.5, 400), p.ink3);
        let label = if is_default { tr("Default city") } else { tr("Set as default city") };
        let w = style::width_of(ui, label, text(11.5, 400)) + 20.0;
        let rect = Rect::new(area.x + name_w + 8.0, y, w, 18.0);
        let color = hex(0xfbbf24).with_alpha(if is_default { 0.5 } else { 1.0 });
        if !is_default {
            chip(ui, "default-city", rect, label, PanelMsg::DefaultCity);
        }
        style::glyph(ui, '\u{E734}', Point::new(rect.x + 7.0, rect.center().y), 11.0, color);
        style::label(ui, label, Rect::new(rect.x + 18.0, y, w - 18.0, 18.0), text(11.5, 400), color);

        let field = Rect::new(area.x, area.y + 81.0, area.w, 33.0);
        ui.fill(field, 12.0, p.surface0.with_alpha(0.7));
        ui.stroke(field, 12.0, 1.0, p.tint(0.1));
        style::glyph(ui, '\u{E721}', Point::new(field.x + 19.0, field.center().y), 15.0, p.ink4);
        let input = Rect::new(field.x + 28.0, field.y, field.w - 90.0, field.h);
        let r = ui.text_field_at(input, tr("Search city"), &mut self.panel.city, "");
        if self.panel.city.text().is_empty() {
            let at = Rect::new(input.x + 8.0, input.y, input.w - 16.0, input.h);
            style::label(ui, tr("Search city (e.g., London, Warsaw)..."), at, text(11.5, 400), p.ink4);
        }
        let typed = !self.panel.city.text().trim().is_empty();
        let find = Rect::new(field.right() - 51.0, field.y + 5.0, 45.0, 23.0);
        chip(ui, "find-city", find, tr("Find"), PanelMsg::FindCity);
        ui.fill(find, 8.0, hex(0xeab308).with_alpha(if typed { 0.2 } else { 0.07 }));
        style::centered(ui, tr("Find"), find, text(11.5, 700), yellow.with_alpha(if typed { 1.0 } else { 0.3 }));
        if r.submitted && typed {
            out.todo.push(PanelMsg::FindCity);
        }

        let mut x = area.x;
        let mut cities = vec![default.clone()];
        cities.extend(self.panel.recent.iter().filter(|c| c.to_lowercase() != default.to_lowercase()).take(4).cloned());
        for (i, name) in cities.iter().enumerate() {
            let shown = if i == 0 { format!("\u{2605} {name}") } else { name.clone() };
            let w = style::width_of(ui, &shown, text(11.5, 600)) + 20.0;
            let rect = Rect::new(x, area.y + 128.0, w, 25.0);
            x += w + 6.0;
            let active = name.to_lowercase() == city.to_lowercase();
            let r = chip(ui, name, rect, name, PanelMsg::City(name.clone()));
            if active {
                ui.fill(rect, 8.0, hex(0xeab308).with_alpha(0.2));
                ui.stroke(rect, 8.0, 1.0, hex(0xeab308).with_alpha(0.4));
            } else {
                ui.fill(rect, 8.0, p.tint(if r.hovered { 0.1 } else { 0.05 }));
            }
            let weight = if active { 700 } else { 400 };
            style::centered(ui, &shown, rect, text(11.5, weight), if active { yellow } else { p.ink4 });
        }

        let y = area.y + 168.0;
        let card = Rect::new(area.x, y, area.w, 145.0);
        ui.fill(card, 16.0, p.tint(0.07));
        ui.stroke(card, 16.0, 1.0, p.tint(0.1));
        let weather = match state {
            Some(Load::Ready(w)) => w,
            other => {
                let (message, color) = match other {
                    Some(Load::Failed(e)) => (e.as_str(), ui.theme().danger),
                    _ => (tr("Loading…"), p.ink4),
                };
                style::centered(ui, message, card, text(12.0, 400), color);
                return card.bottom();
            }
        };
        let (cx, cw) = (card.x + 16.0, card.w - 32.0);
        style::label(ui, &weather.city, Rect::new(cx, y + 18.0, cw - 190.0, 27.0), text(19.0, 700), p.ink1);
        style::label(ui, &weather.condition, Rect::new(cx, y + 50.0, cw - 190.0, 18.0), text(11.5, 400), p.ink4);
        let temp = format!("{:.1}\u{b0}C", weather.temp);
        style::right(ui, &temp, Rect::new(cx, y + 18.0, cw, 50.0), mono(34.0, 700), yellow);
        ui.fill(Rect::new(cx, y + 80.0, cw, 1.0), 0.0, p.tint(0.1));
        let cells = [
            format!("{} {:.0}\u{b0} ... {:.0}\u{b0}C", tr("Min/Max:"), weather.min, weather.max),
            format!("{} {:.1} {}", tr("Wind:"), weather.wind, tr("km/h")),
            format!("{} {}%", tr("Humidity:"), weather.humidity),
            format!("{} {}", tr("Date:"), self.panel.today),
        ];
        for (i, cell) in cells.iter().enumerate() {
            let x = cx + (i % 2) as f32 * (cw / 2.0 + 4.0);
            let rect = Rect::new(x, y + 89.0 + (i / 2) as f32 * 24.0, cw / 2.0, 18.0);
            style::label(ui, cell, rect, text(11.5, 400), p.ink3);
        }
        let days: Vec<_> = weather.sky.daily.iter().take(7).collect();
        if days.is_empty() {
            return card.bottom();
        }
        let row_h = 32.0;
        let fy = card.bottom() + 12.0;
        let forecast = Rect::new(area.x, fy, area.w, 57.0 + days.len() as f32 * row_h);
        ui.fill(forecast, 16.0, p.tint(0.07));
        ui.stroke(forecast, 16.0, 1.0, p.tint(0.1));
        style::label(ui, tr("Next days"), Rect::new(cx, fy + 14.0, cw, 18.0), text(11.5, 600), p.ink3);
        ui.fill(Rect::new(cx, fy + 38.0, cw, 1.0), 0.0, p.tint(0.1));
        let icon_x = cx + (cw * 0.35).max(90.0);
        let light_bg = ui.theme().kind == ThemeKind::Light;
        for (i, day) in days.iter().enumerate() {
            let ry = fy + 45.0 + i as f32 * row_h;
            let name = echo_core::weather::forecast_day_label(i, &day.date);
            let (color, weight) = if i == 0 { (p.ink1, 600) } else { (p.ink3, 400) };
            style::label(ui, name, Rect::new(cx, ry, (icon_x - cx - 8.0).max(20.0), row_h), text(11.5, weight), color);
            super::hub::art::weather_icon(ui, day.code, true, light_bg, Rect::new(icon_x, ry + 4.0, 22.0, 22.0));
            let range = echo_core::weather::temp_range(day.min, day.max);
            let rx = icon_x + 30.0;
            style::right(ui, &range, Rect::new(rx, ry, (cx + cw - rx).max(20.0), row_h), mono(11.5, 600), p.ink1);
        }
        forecast.bottom()
    }

    pub(super) fn news_tab(&mut self, ui: &mut Ui<'_, Msg>, widget: Option<&Widget>, body: Rect, out: &mut Outcome) {
        let area = Rect::new(body.x + 16.0, body.y + 11.0, body.w - 32.0, (body.h - 27.0).max(0.0));
        let (topic, state) = match widget {
            Some(Widget::News { topic, state }) => (topic.as_str(), Some(state)),
            _ => ("it", None),
        };
        out.again |=
            super::news::paint_drawer(ui, topic, state, &mut self.panel.news_query, &mut self.panel.scroll, area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::chat::drawer::PanelTab;
    use crate::shell::chat::view::ChatData;
    use crate::shell::widgets::SideTab;
    use echo_core::hub::{Day, SkyData};
    use echo_core::i18n::tr_in;
    use echo_core::widgets::Weather;
    use echo_ui::{DrawOp, Input, RecordingCanvas, Session, Theme};
    use std::collections::HashMap;

    fn sample_weather(days: usize) -> Widget {
        let daily = (0..days)
            .map(|i| Day {
                date: format!("2026-12-{:02}", 21 + i),
                min: i as f64,
                max: (i + 5) as f64,
                code: if i % 2 == 0 { 0 } else { 61 },
            })
            .collect();
        Widget::Weather {
            city: Some("Kyiv".into()),
            state: Load::Ready(Weather {
                sky: SkyData { daily, ..SkyData::default() },
                city: "Kyiv".into(),
                temp: 2.0,
                min: 0.0,
                max: 5.0,
                condition: "Clear sky".into(),
                wind: 8.5,
                humidity: 70,
                ..Weather::default()
            }),
        }
    }

    #[test]
    fn weather_tab_shows_forecast_up_to_seven_days_and_hides_when_empty() {
        let area = Rect::new(16.0, 16.0, 420.0, 600.0);
        let bounds = Rect::new(0.0, 0.0, 460.0, 720.0);
        for theme in [Theme::dark(), Theme::light()] {
            let mut view = ChatView::default();
            view.panel.today = "2026-12-21".into();
            let empty_widget = sample_weather(0);
            let mut empty_canvas = RecordingCanvas::new();
            let mut empty_bottom = 0.0;
            Session::<Msg>::new().run(&mut empty_canvas, &theme, 1.0, &Input::default(), bounds, |ui| {
                let mut out = Outcome::default();
                empty_bottom = view.weather_tab(ui, Some(&empty_widget), area, &mut out);
            });
            assert_eq!(empty_bottom, area.y + 313.0);
            assert!(!empty_canvas
                .ops
                .iter()
                .any(|op| matches!(op, DrawOp::Text { text, .. } if text == tr("Next days") || text == tr("Today"))));

            let full_widget = sample_weather(8);
            let mut full_canvas = RecordingCanvas::new();
            let mut full_bottom = 0.0;
            Session::<Msg>::new().run(&mut full_canvas, &theme, 1.0, &Input::default(), bounds, |ui| {
                let mut out = Outcome::default();
                full_bottom = view.weather_tab(ui, Some(&full_widget), area, &mut out);
            });
            assert!(full_bottom > empty_bottom);
            let texts: Vec<_> = full_canvas
                .ops
                .iter()
                .filter_map(|op| match op {
                    DrawOp::Text { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .collect();
            assert!(texts.contains(&tr("Next days")));
            assert!(texts.contains(&tr("Today")));
            for day in ["Tue", "Wed", "Thu", "Fri", "Sat", "Sun"] {
                assert!(texts.contains(&tr_in("weekday", day)), "missing {day}");
            }
            assert!(texts.contains(&"0° / 5°"));
            assert!(texts.contains(&"6° / 11°"));
            assert!(!texts.contains(&"7° / 12°"));
            assert!(full_canvas.ops.iter().any(|op| matches!(op, DrawOp::Path { .. })));
        }
    }

    #[test]
    fn weather_tab_scrolls_when_window_is_low() {
        let mut widgets = HashMap::new();
        widgets.insert(SideTab::Weather.id().to_owned(), sample_weather(7));
        let data = ChatData {
            messages: Vec::new(),
            headers: &[],
            current: "s0",
            revision: 0,
            streaming: false,
            can_continue: false,
            provider: "",
            model: String::new(),
            attachments: &[],
            now: 0,
            zone_secs: 0,
            widgets: &widgets,
        };
        let mut view = ChatView::default();
        view.side = Some(PanelTab::Widget(SideTab::Weather));
        view.panel.today = "2026-12-21".into();
        let bounds = Rect::new(0.0, 0.0, 520.0, 420.0);
        let mut session = Session::<Msg>::new();
        for _ in 0..2 {
            let mut canvas = RecordingCanvas::new();
            session.run(&mut canvas, &Theme::dark(), 1.0, &Input::default(), bounds, |ui| {
                view.view(ui, &data);
            });
        }
        assert!(view.panel.content_h > bounds.h);
        assert!(view.panel.scroll.max() > 0.0);

        let at = Point::new(260.0, 260.0);
        assert!(!view.wheel(at, 1.0, (bounds.w, bounds.h)));
        let mut canvas = RecordingCanvas::new();
        session.run(&mut canvas, &Theme::dark(), 1.0, &Input::at(at).with_wheel(0.0, 1.0), bounds, |ui| {
            view.view(ui, &data);
        });
        assert!(view.panel.scroll.is_moving());
        let mut step = Input::at(at);
        step.time_ms = 50;
        let mut next = RecordingCanvas::new();
        session.run(&mut next, &Theme::dark(), 1.0, &step, bounds, |ui| {
            view.view(ui, &data);
        });
        assert!(view.panel.scroll.offset() > 0.0);
    }

    #[test]
    fn weather_tab_light_icons_are_readable_while_dark_keeps_palette() {
        let area = Rect::new(16.0, 16.0, 420.0, 600.0);
        let bounds = Rect::new(0.0, 0.0, 460.0, 720.0);
        let widget = Widget::Weather {
            city: Some("Kyiv".into()),
            state: Load::Ready(Weather {
                sky: SkyData {
                    daily: vec![
                        Day { date: "2026-12-21".into(), min: 0.0, max: 5.0, code: 0 },
                        Day { date: "2026-12-22".into(), min: 1.0, max: 6.0, code: 61 },
                        Day { date: "2026-12-23".into(), min: -2.0, max: 2.0, code: 71 },
                    ],
                    ..SkyData::default()
                },
                city: "Kyiv".into(),
                ..Weather::default()
            }),
        };
        let forecast_ops = |theme: &Theme| {
            let mut view = ChatView::default();
            let mut canvas = RecordingCanvas::new();
            Session::<Msg>::new().run(&mut canvas, theme, 1.0, &Input::default(), bounds, |ui| {
                let mut out = Outcome::default();
                view.weather_tab(ui, Some(&widget), area, &mut out);
            });
            let split = canvas
                .ops
                .iter()
                .position(|op| matches!(op, DrawOp::Text { text, .. } if text == tr("Next days")))
                .unwrap();
            canvas.ops.split_off(split)
        };

        let dark_ops = forecast_ops(&Theme::dark());
        assert!(dark_ops.iter().any(|op| matches!(op, DrawOp::FillRRect { color, .. } if *color == hex(0xffd589))));
        assert!(dark_ops.iter().any(|op| matches!(op, DrawOp::Line { color, .. } if *color == hex(0xdde1f2))));
        assert!(dark_ops.iter().any(|op| matches!(op, DrawOp::FillRRect { color, .. } if *color == hex(0xdde1f2))));

        let light_ops = forecast_ops(&Theme::light());
        let light_card = style::mix(Theme::light().card, hex(0x18181b), 0.07);
        assert!(!light_ops.iter().any(|op| matches!(op, DrawOp::FillRRect { color, .. } if *color == hex(0xffd589))));
        assert!(!light_ops.iter().any(|op| matches!(op, DrawOp::Line { color, .. } if *color == hex(0xdde1f2))));
        assert!(!light_ops.iter().any(|op| matches!(op, DrawOp::FillRRect { color, .. } if *color == hex(0xdde1f2))));
        assert!(light_ops.iter().any(|op| match op {
            DrawOp::Line { color, .. } => echo_ui::contrast(*color, light_card) >= 3.0,
            _ => false,
        }));
    }
}
