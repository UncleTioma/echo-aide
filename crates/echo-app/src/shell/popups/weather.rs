//! The weather card of the bar, as the old WeatherPopup.tsx: city with a pencil, the current
//! reading, humidity and wind.

use echo_core::weather::{self, Forecast};
use std::sync::mpsc;

use echo_core::{
    i18n::tr,
    textbox::{Changed, TextBox},
};
use echo_platform::uiloop::{post, Event};
use echo_ui::{Color, Rect, Role, Spec, TextAlign, TextOpts, TextStyle, ThemeKind, Ui};

use super::{field, ghost, lucide, text, BarData, Icon, Msg};

pub const WIDTH: i32 = 280;
/// The old card: 18 px of padding inside a 1 px border.
const INSET: f32 = 19.0;

/// What the card shows of the last forecast.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub city: String,
    pub condition: String,
    pub temp: f64,
    pub temp_min: f64,
    pub temp_max: f64,
    pub code: i32,
    pub is_day: bool,
    pub humidity: i32,
    pub wind: f64,
    pub stale: bool,
    pub hourly: Vec<echo_brain::feeds::weather::HourlyWeather>,
    pub daily: Vec<echo_brain::feeds::weather::DailyWeather>,
    pub utc_offset_seconds: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Card {
    /// `None` until the first forecast, or when the city cannot be loaded.
    pub now: Option<Now>,
    pub forecast: Forecast,
    /// The city field, while the city is being changed.
    pub edit: Option<TextBox>,
    pub busy: bool,
    pub error: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeatherMsg {
    Forecast(Forecast),
    Edit,
    Save,
}

/// The old bar's picture for a WMO code; the sun gives way to the moon at night.
pub fn emoji(code: i32, is_day: bool) -> &'static str {
    match code {
        0 if is_day => "☀️",
        0 => "🌙",
        ..=3 if is_day => "⛅",
        ..=3 => "☁️",
        4..=48 => "🌫️",
        95.. => "⛈️",
        71..=77 | 85 | 86 => "🌨️",
        _ => "🌧️",
    }
}

/// Checks a new city off the UI thread; a city that cannot be found is never saved.
#[derive(Default)]
pub struct CityCheck {
    reply: Option<mpsc::Receiver<(String, bool)>>,
}

impl CityCheck {
    pub fn start(&mut self, city: String, wake: fn(), find: impl FnOnce(&str) -> bool + Send + 'static) -> bool {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new().name("echo-city".into()).spawn(move || {
            let found = find(&city);
            let _ = tx.send((city, found));
            wake();
        });
        self.reply = Some(rx);
        spawned.is_ok()
    }

    /// The city to save, once it is known to exist.
    pub fn receive(&mut self, card: &mut Card) -> Option<String> {
        let (city, found) = match self.reply.as_ref()?.try_recv() {
            Ok(reply) => reply,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => (String::new(), false),
        };
        self.reply = None;
        card.busy = false;
        if found {
            card.edit = None;
            return Some(city);
        }
        card.error = Some("City not found");
        None
    }
}

/// Geocoding as the forecast does it: the built-in list first, then the service.
fn find_city(city: &str, language: &str) -> bool {
    use echo_brain::{
        feeds::weather,
        http::{HttpClient, HttpConfig},
    };
    use std::time::Duration;
    if weather::builtin_city(city).is_some() {
        return true;
    }
    let client = HttpClient::new(&HttpConfig {
        connect_timeout: Duration::from_secs(3),
        idle_timeout: Duration::from_secs(5),
        total_timeout: Some(Duration::from_secs(8)),
        ..HttpConfig::default()
    });
    weather::resolve_coordinates(&client, weather::GEOCODING_URL, &mut Default::default(), city, language).is_ok()
}

/// A click in the card.
pub(super) fn apply(msg: WeatherMsg, card: &mut Card, check: &mut CityCheck) {
    match msg {
        WeatherMsg::Forecast(forecast) => {
            card.forecast = forecast;
            card.edit = None;
            card.error = None;
        }
        WeatherMsg::Edit => {
            let city = card.now.as_ref().map_or("", |n| n.city.as_str());
            card.edit = Some(TextBox::from_text(city));
            card.error = None;
        }
        WeatherMsg::Save => {
            let Some(city) = card.edit.as_ref().map(|t| t.text().trim().to_owned()) else { return };
            if city.is_empty() || card.busy {
                return;
            }
            if card.now.as_ref().is_some_and(|n| n.city == city) {
                card.edit = None;
                return;
            }
            card.error = None;
            let language = if echo_core::i18n::language() == echo_core::i18n::Language::Uk { "uk" } else { "en" };
            card.busy = check.start(city, || post(Event::WorkerReady), move |c| find_city(c, language));
        }
    }
}

/// Escape leaves the city field first; false means it should close the card.
pub(super) fn escape(card: &mut Card) -> bool {
    card.edit.take().is_some()
}

pub(super) fn typed(card: &mut Card, text: &str) -> bool {
    card.edit.as_mut().is_some_and(|t| t.insert(text) == Changed::Text)
}

pub fn size(card: &Card) -> (i32, i32) {
    let head = match card.edit {
        Some(_) if card.error.is_some() => 54,
        Some(_) => 31,
        None => 24,
    };
    let body = match &card.now {
        Some(n) => 62 + 38 + 41 + if n.stale { 27 } else { 0 },
        None => 38,
    };
    if card.forecast != Forecast::Now {
        let count = card.now.as_ref().map_or(0, |n| forecast_cells(n, card.forecast).len());
        let rows = if card.forecast == Forecast::Day { count.div_ceil(4) } else { count };
        let body = if rows == 0 { 60 } else { rows as i32 * if card.forecast == Forecast::Day { 66 } else { 44 } + 32 };
        let stale = if card.now.as_ref().is_some_and(|n| n.stale) { 27 } else { 0 };
        return (400, 2 * INSET as i32 + head + body + stale);
    }
    (WIDTH, 2 * INSET as i32 + head + body)
}

pub fn weather_panel(ui: &mut Ui<Msg>, data: &BarData, r: Rect) {
    let mut edit = data.weather_card.edit.clone();
    paint_weather(
        ui,
        data.weather_card.now.as_ref(),
        data.weather_card.busy,
        data.weather_card.error,
        edit.as_mut(),
        data.weather_card.forecast,
        r,
    );
}

pub fn weather_panel_mut(ui: &mut Ui<Msg>, data: &mut BarData, r: Rect) {
    let card = &mut data.weather_card;
    paint_weather(ui, card.now.as_ref(), card.busy, card.error, card.edit.as_mut(), card.forecast, r);
}

fn paint_weather(
    ui: &mut Ui<Msg>,
    now: Option<&Now>,
    busy: bool,
    error: Option<&'static str>,
    edit: Option<&mut TextBox>,
    forecast: Forecast,
    r: Rect,
) {
    let t = ui.theme();
    let inner = Rect::new(r.x + INSET, r.y + INSET, r.w - 2.0 * INSET, r.h - 2.0 * INSET);
    let mut y = match edit {
        Some(value) => city_form(ui, busy, error, value, inner),
        None => city_row(ui, now, inner),
    };
    let line = |y: f32, h: f32| Rect::new(inner.x, y, inner.w, h);
    let Some(now) = now else {
        text(ui, tr("No weather data"), line(y + 6.0, 20.0), 13.0, 400, t.text, TextAlign::Start);
        return;
    };
    if forecast != Forecast::Now {
        paint_forecast(ui, now, forecast, Rect::new(inner.x, y, inner.w, inner.bottom() - y));
        return;
    }
    let icon = emoji(now.code, now.is_day);
    let opts = TextOpts { align: TextAlign::Start, ellipsis: false };
    y += 8.0;
    let icon_style = TextStyle::new(36.0, 400);
    let icon_w = ui.measure(icon, &icon_style).x;
    ui.draw_text(icon, Rect::new(inner.x, y, icon_w + 1.0, 54.0), &icon_style, t.text, opts);
    // Never "-0".
    let degrees = format!("{:.0}°", now.temp.round() + 0.0);
    let temp = Rect::new(inner.x + icon_w + 14.0, y, inner.w - icon_w - 14.0, 54.0);
    text(ui, &degrees, temp, 36.0, 500, t.text, TextAlign::Start);
    y += 54.0 + 6.0;
    let condition = if now.condition.is_empty() { tr("Condition unavailable") } else { &now.condition };
    text(ui, condition, line(y, 20.0), 13.0, 400, t.text, TextAlign::Start);
    y += 20.0 + 12.0;
    let rows = [(tr("Humidity"), format!("{}%", now.humidity)), (tr("Wind"), format!("{} {}", now.wind, tr("km/h")))];
    // The values start in one column, as wide as the longest of them.
    let bold = TextStyle::new(11.0, 700);
    let column = rows.iter().map(|(_, v)| ui.measure(v, &bold).x).fold(0.0, f32::max).ceil() + 1.0;
    for (name, value) in rows {
        text(ui, name, line(y, 16.0), 11.0, 400, t.text_dim, TextAlign::Start);
        let at = Rect::new(inner.right() - column, y, column, 16.0);
        text(ui, &value, at, 11.0, 700, t.text, TextAlign::Start);
        y += 24.0;
    }
    if now.stale {
        text(ui, tr("Last saved data"), line(y + 2.0, 16.0), 11.0, 400, t.text_dim, TextAlign::Start);
    }
}

/// Fictional readings for gallery and windowless previews; never load user data.
pub(crate) fn sample_now() -> Now {
    use echo_brain::feeds::weather::{DailyWeather, HourlyWeather};
    let utc = utc_now();
    let local = weather::local_time(utc, 7200);
    let lang = if echo_core::i18n::language() == echo_core::i18n::Language::Uk { "uk" } else { "en" };
    let mut now = Now {
        city: if lang == "uk" { "Київ" } else { "Kyiv" }.into(),
        temp: -1.0,
        code: 3,
        condition: echo_brain::feeds::weather::condition(3, lang).into(),
        humidity: 92,
        wind: 6.3,
        utc_offset_seconds: 7200,
        ..Now::default()
    };
    now.hourly = (1..=24)
        .map(|h| {
            let time = weather::local_time((utc / 3600 + h) * 3600, 7200);
            let hour = time[11..13].parse::<u32>().unwrap_or(0);
            HourlyWeather {
                time,
                temp: -3.0 + (h % 8) as f64,
                code: [3, 0, 61, 71][h as usize % 4],
                is_day: (8..17).contains(&hour),
            }
        })
        .collect();
    now.daily = (0..7)
        .map(|d| DailyWeather {
            time: weather::local_time(utc + d * 86400, 7200)[..10].into(),
            min: -6.0 + d as f64,
            max: 1.0 + d as f64,
            code: [3, 0, 61, 71][d as usize % 4],
        })
        .collect();
    debug_assert_eq!(now.daily[0].time, local[..10]);
    now
}

pub(crate) struct ForecastCell {
    pub label: String,
    pub picture: &'static str,
    pub degrees: String,
    pub condition: String,
}

pub(crate) fn utc_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn forecast_cells(now: &Now, forecast: Forecast) -> Vec<ForecastCell> {
    let utc = utc_now();
    let local = weather::local_time(utc, now.utc_offset_seconds);
    let end = weather::local_time(utc + 86400, now.utc_offset_seconds);
    let lang = if echo_core::i18n::language() == echo_core::i18n::Language::Uk { "uk" } else { "en" };
    match forecast {
        Forecast::Day => now
            .hourly
            .iter()
            .filter(|h| weather::in_window(&h.time, &local, &end))
            .take(24)
            .map(|h| ForecastCell {
                label: h.time[11..].into(),
                picture: emoji(h.code, h.is_day),
                degrees: weather::degrees(h.temp),
                condition: echo_brain::feeds::weather::condition(h.code, lang).into(),
            })
            .collect(),
        Forecast::Week => {
            let end = weather::local_time(utc + 7 * 86400, now.utc_offset_seconds);
            now.daily
                .iter()
                .filter(|d| weather::day_in_window(&d.time, &local[..10], &end[..10]))
                .take(7)
                .map(|d| ForecastCell {
                    label: weather::weekday(&d.time).unwrap_or_default().into(),
                    picture: emoji(d.code, true),
                    degrees: format!("{} / {}", weather::degrees(d.max), weather::degrees(d.min)),
                    condition: echo_brain::feeds::weather::condition(d.code, lang).into(),
                })
                .collect()
        }
        Forecast::Now => Vec::new(),
    }
}

fn paint_forecast(ui: &mut Ui<Msg>, now: &Now, forecast: Forecast, r: Rect) {
    let t = ui.theme();
    let cells = forecast_cells(now, forecast);
    text(ui, forecast.label(), Rect::new(r.x, r.y + 4.0, r.w, 24.0), 13.0, 600, t.text, TextAlign::Start);
    if forecast == Forecast::Week {
        text(
            ui,
            tr("Max / Min"),
            Rect::new(r.right() - 104.0, r.y + 4.0, 104.0, 24.0),
            11.0,
            400,
            t.text_dim,
            TextAlign::End,
        );
    }
    if cells.is_empty() {
        text(ui, tr("No weather data"), Rect::new(r.x, r.y + 30.0, r.w, 20.0), 13.0, 400, t.text_dim, TextAlign::Start);
    }
    for (i, cell) in cells.iter().enumerate() {
        if forecast == Forecast::Day {
            let w = r.w / 4.0;
            let x = r.x + (i % 4) as f32 * w;
            let y = r.y + 30.0 + (i / 4) as f32 * 66.0;
            text(ui, &cell.label, Rect::new(x, y, w, 17.0), 11.0, 400, t.text_dim, TextAlign::Center);
            text(ui, cell.picture, Rect::new(x, y + 17.0, w, 25.0), 20.0, 400, t.text, TextAlign::Center);
            text(ui, &cell.degrees, Rect::new(x, y + 42.0, w, 20.0), 13.0, 600, t.text, TextAlign::Center);
        } else {
            let y = r.y + 30.0 + i as f32 * 44.0;
            text(ui, &cell.label, Rect::new(r.x, y, 36.0, 40.0), 12.0, 600, t.text, TextAlign::Start);
            text(ui, cell.picture, Rect::new(r.x + 36.0, y, 34.0, 40.0), 22.0, 400, t.text, TextAlign::Center);
            text(
                ui,
                &cell.condition,
                Rect::new(r.x + 76.0, y, r.w - 184.0, 40.0),
                12.0,
                400,
                t.text_dim,
                TextAlign::Start,
            );
            text(ui, &cell.degrees, Rect::new(r.right() - 104.0, y, 104.0, 40.0), 12.0, 600, t.text, TextAlign::End);
        }
    }
    if now.stale {
        let rows = if forecast == Forecast::Day { cells.len().div_ceil(4) } else { cells.len() };
        let y = r.y
            + if rows == 0 { 60.0 } else { 32.0 + rows as f32 * if forecast == Forecast::Day { 66.0 } else { 44.0 } };
        text(ui, tr("Last saved data"), Rect::new(r.x, y, r.w, 20.0), 11.0, 400, t.text_dim, TextAlign::Start);
    }
}

/// The city and its pencil. Returns where the next block starts.
fn city_row(ui: &mut Ui<Msg>, now: Option<&Now>, inner: Rect) -> f32 {
    let t = ui.theme();
    let city = now.map(|n| n.city.as_str()).filter(|c| !c.is_empty());
    let name = Rect::new(inner.x, inner.y, inner.w - 32.0, 24.0);
    text(ui, city.unwrap_or(tr("City not specified")), name, 15.0, 600, t.text, TextAlign::Start);
    let pencil = Rect::new(inner.right() - 24.0, inner.y, 24.0, 24.0);
    let hovered = ghost(ui, "city", pencil, tr("Change city"), Msg::Weather(WeatherMsg::Edit));
    lucide::draw(ui, Icon::Pencil, pencil, 13.0, if hovered { t.text } else { t.text_dim });
    inner.y + 24.0
}

/// The city field with Save, and why it was refused.
fn city_form(ui: &mut Ui<Msg>, busy: bool, error: Option<&'static str>, value: &mut TextBox, inner: Rect) -> f32 {
    let t = ui.theme();
    let width = (ui.measure(tr("Save"), &TextStyle::new(12.0, 400)).x + 22.0).max(44.0);
    let input = Rect::new(inner.x, inner.y, inner.w - width - 6.0, 31.0);
    let shade = if t.kind == ThemeKind::Light { 0.0 } else { 0.25 };
    ui.fill(input, 8.0, Color::rgba(0.0, 0.0, 0.0, shade));
    ui.stroke(input, 8.0, 1.0, t.accent);
    let text_r = Rect::new(input.x + 10.0, input.y, input.w - 20.0, input.h);
    field(ui, text_r, tr("City"), value, tr("City"), TextStyle::new(13.0, 400));
    let save = Rect::new(input.right() + 6.0, inner.y, width, 31.0);
    let off = busy || value.text().trim().is_empty();
    ui.disabled(off, |ui| {
        let id = ui.make_id("save");
        // Busy keeps the name: the dots are only the picture.
        let spec = Spec::clickable(Role::Button, tr("Save"), Msg::Weather(WeatherMsg::Save));
        let resp = ui.widget(id, save, spec);
        if resp.focus_visible {
            ui.stroke(save, 8.0, 2.0, t.accent);
        }
        ui.fill(save, 8.0, if off { t.fill } else { t.accent_bg });
        let label = if busy { "…" } else { tr("Save") };
        text(ui, label, save, 12.0, 400, if off { t.text_faint } else { t.text }, TextAlign::Center);
    });
    let Some(error) = error else { return inner.y + 31.0 };
    let at = Rect::new(inner.x, inner.y + 37.0, inner.w, 17.0);
    text(ui, tr(error), at, 11.0, 400, t.danger, TextAlign::Start);
    inner.y + 54.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn now() -> Now {
        Now { city: "Kyiv".into(), temp: -1.0, code: 3, humidity: 90, wind: 9.4, ..Now::default() }
    }

    fn wait(check: &mut CityCheck, card: &mut Card) -> Option<String> {
        let until = Instant::now() + Duration::from_secs(5);
        while card.busy && Instant::now() < until {
            if let Some(city) = check.receive(card) {
                return Some(city);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn a_found_city_is_saved_and_an_unknown_one_is_refused() {
        for found in [true, false] {
            let mut card = Card { now: Some(now()), busy: true, ..Card::default() };
            card.edit = Some(TextBox::from_text("Lviv"));
            let mut check = CityCheck::default();
            assert!(check.start("Lviv".into(), || {}, move |_| found));
            assert_eq!(wait(&mut check, &mut card), found.then(|| "Lviv".to_owned()));
            assert_eq!(card.edit.is_none(), found);
            assert_eq!(card.error, (!found).then_some("City not found"));
        }
    }

    #[test]
    fn the_field_starts_with_the_city_and_escape_leaves_it_first() {
        let mut card = Card { now: Some(now()), ..Card::default() };
        let mut check = CityCheck::default();
        let closed = size(&card);
        apply(WeatherMsg::Edit, &mut card, &mut check);
        assert_eq!(card.edit.as_ref().map(TextBox::text), Some("Kyiv"));
        // The same city asks nobody.
        apply(WeatherMsg::Save, &mut card, &mut check);
        assert!(card.edit.is_none() && !card.busy);
        apply(WeatherMsg::Edit, &mut card, &mut check);
        assert!(escape(&mut card));
        assert!(!escape(&mut card));
        assert_eq!(size(&card), closed);
    }

    #[test]
    fn forecast_cards_keep_selection_city_and_cached_current_reading() {
        let now = sample_now();
        assert_eq!(forecast_cells(&now, Forecast::Day).len(), 24);
        assert_eq!(forecast_cells(&now, Forecast::Week).len(), 7);
        let mut card = Card { now: Some(now), ..Card::default() };
        let mut check = CityCheck::default();
        for forecast in [Forecast::Day, Forecast::Week, Forecast::Now] {
            apply(WeatherMsg::Forecast(forecast), &mut card, &mut check);
            apply(WeatherMsg::Edit, &mut card, &mut check);
            assert!(!card.edit.as_ref().unwrap().text().is_empty());
            assert!(escape(&mut card));
            assert_eq!(card.forecast, forecast);
            assert!(size(&card).1 > 100);
        }
        card.now.as_mut().unwrap().hourly.clear();
        assert!(forecast_cells(card.now.as_ref().unwrap(), Forecast::Day).is_empty());
        assert_eq!(card.now.as_ref().unwrap().temp, -1.0);
    }

    #[test]
    fn pictures_follow_the_old_table() {
        assert_eq!(emoji(0, false), "🌙");
        assert_eq!(emoji(3, true), "⛅");
        assert_eq!(emoji(3, false), "☁️");
        assert_eq!(emoji(45, true), "🌫️");
        assert_eq!(emoji(73, true), "🌨️");
        assert_eq!(emoji(61, true), "🌧️");
        assert_eq!(emoji(95, true), "⛈️");
    }
}
