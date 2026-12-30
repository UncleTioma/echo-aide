//! The weather and news tabs.

use super::drawer::Outcome;
use super::style::{self, hex, mono, text, Palette};
use super::tabs::{chip, heading, PanelMsg};
use super::view::{ChatView, Msg};
use echo_core::{
    i18n::tr,
    widgets::{Load, Widget},
};
use echo_ui::{Point, Rect, Ui};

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
        card.bottom()
    }

    pub(super) fn news_tab(&mut self, ui: &mut Ui<'_, Msg>, widget: Option<&Widget>, body: Rect, out: &mut Outcome) {
        let area = Rect::new(body.x + 16.0, body.y + 11.0, body.w - 32.0, (body.h - 27.0).max(0.0));
        let (topic, state) = match widget {
            Some(Widget::News { topic, state }) => (topic.as_str(), Some(state)),
            _ => ("it", None),
        };
        out.again |= super::news::paint_drawer(
            ui,
            topic,
            state,
            &mut self.panel.news_query,
            &mut self.panel.scroll,
            area,
        );
    }
}
